mod history;
use super::*;
use crate::api::network::{self, Action::*};
use std::path::Path;

pub(super) async fn exercise(binary: &str, client: &Client, root: &Path) -> Result<()> {
    let pinc = tokio::process::Command::new(binary)
        .args(["hub", "--help"])
        .output()
        .await?
        .status
        .success();
    if pinc {
        hub_readiness(binary, &root.join("hub")).await?;
    }
    crate::playground::exercise(binary, pinc).await?;
    let mut children = Vec::new();
    let mut nodes = Vec::new();
    let result = async {
        for name in ["alpha", "beta", "gamma"] {
            let address = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
            let bind = if pinc {
                "--pinc-bind-port=0"
            } else {
                "--p2paddr=/ip4/127.0.0.1/tcp/0"
            };
            let node = Node {
                name: name.into(),
                url: format!("http://{address}"),
                rootdir: Some(root.join(name)),
                readonly: false,
                start_args: [
                    bind,
                    "--no-keyring",
                    "--store=memory",
                    "--development",
                    "--log-level=error",
                ]
                .map(String::from)
                .into(),
            };
            let (tx, mut events) = mpsc::channel(64);
            let (stop, stopped) = oneshot::channel();
            let server = node.clone();
            let exe = binary.to_owned();
            let task = tokio::spawn(async move {
                let logs = async {
                    while let Some(event) = events.recv().await {
                        if let process::Event::Exited(reason) = event {
                            eprintln!("{name}: {reason}");
                        }
                    }
                };
                tokio::join!(process::manage(&exe, &server, tx, stopped), logs);
            });
            children.push((stop, task));
            time::timeout(Duration::from_secs(12), async {
                loop {
                    if network::addresses(client, &node)
                        .await
                        .is_ok_and(|a| !a.is_empty())
                    {
                        break;
                    }
                    time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .with_context(|| format!("{name} did not announce a P2P address"))?;
            let args = process::command_args(
                &node,
                None,
                "collection add 'type Note { text: String revision: Int }'",
            )?;
            process::run(binary, &args).await?;
            nodes.push(node);
        }
        super::transfer::exercise(binary, client, &nodes, root).await?;
        crate::api::profile::exercise(client, &nodes).await?;
        changes(client, &nodes).await
    }
    .await;
    for (stop, task) in children {
        let _ = stop.send(());
        task.await?;
    }
    result
}

async fn hub_readiness(binary: &str, root: &Path) -> Result<()> {
    let port = std::net::UdpSocket::bind("127.0.0.1:0")?
        .local_addr()?
        .port();
    let (events, mut rx) = mpsc::channel(16);
    let (stop, stopped) = oneshot::channel();
    let check = async {
        let ready = time::timeout(Duration::from_secs(10), async {
            while let Some(event) = rx.recv().await {
                match event {
                    process::Event::Log(line) if process::hub::address(&line, port).is_some() => {
                        return Ok(());
                    }
                    process::Event::Exited(reason) => {
                        bail!("Hub exited before readiness: {reason}")
                    }
                    _ => (),
                }
            }
            bail!("Hub event stream closed before readiness")
        })
        .await;
        let _ = stop.send(());
        while rx.recv().await.is_some() {}
        ready.context("Hub did not announce a usable loopback ticket")?
    };
    let (_, result) = tokio::join!(
        process::hub::manage(binary, root, port, events, stopped),
        check
    );
    result
}

async fn changes(client: &Client, nodes: &[Node]) -> Result<()> {
    let source = &nodes[0];
    let status = metrics::counters(client, source).await;
    ensure!(
        status.pending_dags.is_some()
            && status.active_jobs.is_some()
            && status.queued_items.is_some()
            && status.failed_total.is_some(),
        "Missing sync counters"
    );
    let mut peers = Vec::new();
    for node in &nodes[1..] {
        let address = network::addresses(client, node)
            .await?
            .into_iter()
            .next()
            .context("no address")?;
        network::apply(client, source, Connect, &address, "")
            .await
            .context("connect")?;
        peers.push(address);
    }
    let mut readonly = source.clone();
    readonly.readonly = true;
    ensure!(
        network::apply(client, &readonly, Subscribe, "", "Note")
            .await
            .is_err(),
        "read-only subscription accepted"
    );
    let rows = topology::snapshot(client, nodes).await;
    for (i, node) in nodes.iter().enumerate().skip(1) {
        ensure!(
            rows[0]
                .links
                .iter()
                .any(|link| link.owner == topology::Owner::Profile(i) && link.active && !link.push),
            "missing initial link to {}: {:?}",
            node.name,
            rows[0]
        );
    }
    let added = query::run(
        client,
        source,
        r#"mutation { add_Note(input:{text:"one"}) { _docID } }"#,
        &json!({}),
    )
    .await?;
    let data = query_data(serde_json::from_str(&added)?)?;
    let id = data["add_Note"][0]["_docID"]
        .as_str()
        .context("missing note ID")?;
    // The release starts initial replay in the background. Seed before
    // enrollment so replay and the first live broadcast cannot race. Require
    // proof of delivery to each new peer before changing the topology.
    let (tx, mut rx) = mpsc::channel::<String>(8);
    let verify = async {
        ensure!(
            rx.recv().await.as_deref() == Some(""),
            "Missing stream readiness"
        );
        for (i, address) in peers.iter().enumerate() {
            network::apply(client, source, AddReplicator, address, "Note")
                .await
                .context("add replicator")?;
            wait_heads(client, &nodes[..i + 2], id, "Converged:").await?;
        }
        let expected = format!("doc={id}");
        while let Some(event) = rx.recv().await {
            if event.starts_with("merge-complete collection=") && event.ends_with(&expected) {
                eprintln!("Merge event on beta: {event}");
                return Ok(());
            }
        }
        bail!("No matching merge event")
    };
    tokio::select! {
        ended = events::follow(&nodes[1], tx) => bail!("Merge stream ended early: {ended:?}"),
        result = time::timeout(Duration::from_secs(30),verify) => result.context("Waiting for beta merge evidence")??,
    }
    let rows = topology::snapshot(client, nodes).await;
    for (i, node) in nodes.iter().enumerate().skip(1) {
        ensure!(
            rows[0]
                .links
                .iter()
                .any(|link| link.owner == topology::Owner::Profile(i)
                    && link.push
                    && link.collections.as_ref().is_some_and(|ids| ids.len() == 1)),
            "missing push target {}: {:?}",
            node.name,
            rows[0]
        );
    }
    let gamma = &peers[1];
    let peer = network::peer_id(gamma).context("invalid peer ticket")?;
    network::apply(client, source, RemoveReplicator, peer, "Note")
        .await
        .context("remove replicator")?;
    network::apply(client, source, Disconnect, gamma, "")
        .await
        .context("disconnect")?;
    let before = edit::document(client, source, "Note", id).await?;
    edit::apply(client, source, "Note", id, &before, &json!({"text":"two"})).await?;
    wait_heads(client, &nodes[..2], id, "Converged:").await?;
    wait_heads(client, nodes, id, "Diverged:").await?;
    network::apply(client, source, Connect, gamma, "")
        .await
        .context("reconnect")?;
    network::apply(client, source, AddReplicator, gamma, "Note")
        .await
        .context("resume replication")?;
    wait_heads(client, nodes, id, "Converged:").await?;
    let text = edit::document(client, &nodes[2], "Note", id).await?;
    ensure!(text["text"] == "two", "gamma did not receive the update");
    let sample = heads::compare(client, nodes, "Note", &format!("{id},{id}-missing")).await?;
    ensure!(
        sample.contains("1/2 matched · 0 diverged\n1 inconclusive"),
        "Mixed coverage: {sample}"
    );
    network::apply(client, source, Subscribe, "", "Note").await?;
    network::apply(client, source, SubscribeDoc, id, "").await?;
    let rows = topology::snapshot(client, &nodes[..1]).await;
    ensure!(
        rows[0]
            .collections
            .as_ref()
            .is_ok_and(|s| s.iter().any(|name| name == "Note"))
            && rows[0]
                .documents
                .as_ref()
                .is_ok_and(|s| s.iter().any(|doc| doc == id)),
        "Missing subscription overlay: {:?}",
        rows[0]
    );
    ensure!(
        heads::compare(client, &[readonly, source.clone()], "Note", id)
            .await?
            .starts_with("Inconclusive:"),
        "aliases counted as independent replicas"
    );
    history::fork(client, nodes, id, gamma).await
}

async fn wait_heads(client: &Client, nodes: &[Node], id: &str, expected: &str) -> Result<()> {
    let deadline = time::Instant::now() + Duration::from_secs(8);
    loop {
        let report = heads::compare(client, nodes, "Note", id).await?;
        if report.starts_with(expected) {
            eprintln!("{report}");
            return Ok(());
        }
        ensure!(
            time::Instant::now() < deadline,
            "expected {expected}\n{report}"
        );
        time::sleep(Duration::from_millis(150)).await;
    }
}
