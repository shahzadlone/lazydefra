use super::*;
use crate::process::{
    backup, encryption,
    operations::{self, Inspect},
    policy::{Change, Kind},
    signed::{self, Matrix},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

// Keep keyring configuration local to the child processes, never the test runner.
pub(super) async fn exercise(client: &Client, root: &Path) -> Result<()> {
    let wrapper = root.join("isolated-client");
    fs::write(
        &wrapper,
        r##"#!/bin/sh
export DEFRA_KEYRING_BACKEND=file DEFRA_KEYRING_SECRET="$0"
unset DEFRA_KEYRING_PATH DEFRA_NO_KEYRING
exec "$LAZYDEFRA_TEST_BINARY" "$@"
"##,
    )?;
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700))?;
    let binary = wrapper.to_str().context("invalid CLI path")?;
    let path = root.join("books.backup");
    let mut car = false;
    for name in ["source", "fresh"] {
        let address = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let node = Node {
            name: name.into(),
            url: format!("http://{address}"),
            rootdir: Some(root.join(name)),
            readonly: false,
            start_args: [
                "--no-p2p",
                "--store=memory",
                "--development",
                "--document-acp-type=local",
                "--log-level=error",
            ]
            .map(String::from)
            .into(),
        };
        let (tx, mut rx) = mpsc::channel(64);
        let (stop, stopped) = oneshot::channel();
        let run = process::manage(binary, &node, tx, stopped);
        let check = async {
            let result = async {
                time::timeout(Duration::from_secs(12), async {
                    while health(client, &node).await.is_err() {
                        time::sleep(Duration::from_millis(100)).await;
                    }
                })
                .await?;
                let cli = |text| process::command_args(&node, None, text);
                if !car {
                    process::checked(
                        binary,
                        &cli("collection add 'type Book { title: String }'")?,
                    )
                    .await?;
                }
                if name == "source" {
                    process::checked(
                        binary,
                        &cli(r#"query 'mutation { add_Book(input:{title:"Dune"}) { title } }'"#)?,
                    )
                    .await?;
                    let summary = backup::export(binary, &node, None, &path).await?;
                    car = summary.contains("CAR + zstd");
                    ensure!(
                        fs::metadata(&path)?.permissions().mode() & 0o077 == 0,
                        "public export"
                    );
                    if car {
                        ensure!(summary.contains("Book: 1 documents"), "Missing CAR count");
                        let damaged = root.join("truncated");
                        fs::copy(&path, &damaged)?;
                        fs::OpenOptions::new()
                            .write(true)
                            .open(&damaged)?
                            .set_len(32)?;
                        ensure!(
                            backup::prepare(binary, &damaged).await.is_err(),
                            "Accepted truncated CAR"
                        );
                    }
                    eprintln!(
                        "Backup: {}",
                        if car { "verified CAR + zstd" } else { "JSON" }
                    );
                    ensure!(
                        backup::export(binary, &node, None, &path).await.is_err(),
                        "export overwrote a backup"
                    );
                    access(binary, &node).await?;
                    if car {
                        super::transaction::signed(client, &node, binary).await?;
                    }
                } else {
                    let reviewed = backup::prepare(binary, &path).await?;
                    if car {
                        ensure!(
                            reviewed.summary.contains("Book: 1 documents")
                                && reviewed.summary.contains("Seal: ")
                                && !reviewed.summary.contains("did:key:"),
                            "Unexpected CAR restore review"
                        );
                    }
                    fs::write(&path, "{}")?;
                    backup::restore(binary, &node, None, reviewed).await?;
                    let rows = explore::page(client, &node, "Book", 0, "").await?;
                    ensure!(
                        rows.rows.len() == 1 && rows.rows[0]["title"] == "Dune",
                        "reviewed backup was not restored"
                    );
                }
                Ok::<_, anyhow::Error>(())
            }
            .await;
            let _ = stop.send(());
            result
        };
        let (_, result, _) = tokio::join!(run, check, async {
            while let Some(event) = rx.recv().await {
                if let process::Event::Exited(reason) = event {
                    eprintln!("{name}: {reason}");
                }
            }
        });
        result.with_context(|| format!("{name} operations"))?;
    }
    Ok(())
}

async fn access(binary: &str, node: &Node) -> Result<()> {
    let root = node.rootdir.as_ref().unwrap().to_str().unwrap();
    let new_identity =
        |alias: &str| ["--rootdir", root, "identity", "new", "--name", alias].map(String::from);
    process::checked(binary, &new_identity("alice")).await?;
    let bob: Value = serde_json::from_str(&process::checked(binary, &new_identity("bob")).await?)?;
    let did = bob["did"].as_str().context("missing public actor DID")?;
    let names = operations::identities(binary, node).await?;
    ensure!(
        ["alice", "bob"]
            .iter()
            .all(|name| names.iter().any(|n| n == name)),
        "missing named identities"
    );
    let alice = |input: &str| process::command_args(node, Some("alice"), input);
    let policy = r#"{"name":"doc","resources":[{"name":"users","relations":[{"name":"reader","types":["actor"]}],"permissions":[{"name":"read","expr":"reader"},{"name":"update"},{"name":"delete"}]}]}"#;
    let change = Change::parse(Kind::Policy, policy)?;
    let result = change.apply(binary, node, "alice").await?;
    let id = result
        .lines()
        .find_map(|line| line.strip_prefix("PolicyID: "))
        .context("missing policy ID")?;
    let add = format!(
        r#"collection add 'type Users @policy(id: "{id}", resource: "users") {{ name: String }}'"#
    );
    process::checked(binary, &alice(&add)?).await?;
    let result = signed::query(
        binary,
        node,
        "alice",
        r#"mutation { add_Users(input:{name:"sample"}) { _docID } }"#,
        &json!({}),
    )
    .await?;
    let created = query_data(serde_json::from_str(&result)?)?;
    let doc = created["add_Users"][0]["_docID"]
        .as_str()
        .context("missing protected document ID")?;
    let query = "query Read($n:Int!) { Users(limit:$n) { name } }";
    for (name, expected) in [("alice", json!([{"name":"sample"}])), ("bob", json!([]))] {
        operations::inspect(binary, node, Some(name), Inspect::Node, "").await?;
        let result = signed::query(binary, node, name, query, &json!({"n":1})).await?;
        ensure!(
            query_data(serde_json::from_str(&result)?)?["Users"] == expected,
            "unexpected visible rows for {name}"
        );
    }
    ensure!(
        signed::query(binary, node, "missing", query, &json!({"n":1}))
            .await
            .is_err(),
        "unknown signer succeeded"
    );
    let report = Matrix::parse(&format!("alice,bob\nUsers {doc}\nBook"))?
        .run(binary, node)
        .await?;
    ensure!(
        report.contains("alice: visible")
            && report.contains("bob: hidden/empty")
            && report.contains("bob: visible"),
        "unexpected initial access"
    );
    let relation = format!("Users {doc} reader {did}");
    for (kind, receipt, status) in [
        (Kind::Grant, "Relationship added", "visible"),
        (Kind::Revoke, "Relationship removed", "hidden/empty"),
    ] {
        let change = Change::parse(kind, &relation)?;
        ensure!(
            change.apply(binary, node, "alice").await?.contains(receipt),
            "missing relationship receipt"
        );
        let report = Matrix::parse(&format!("alice,bob\nUsers {doc}"))?
            .run(binary, node)
            .await?;
        ensure!(
            report.contains("alice: visible") && report.contains(&format!("bob: {status}")),
            "relationship did not change access as expected"
        );
    }
    process::checked(
        binary,
        &alice("encrypted-index new --collection Book --field title")?,
    )
    .await?;
    let report = encryption::inspect(binary, node, "alice", "Book").await?;
    ensure!(
        report.contains("title · equality") && report.contains("Document sample: visible"),
        "missing encrypted index or access evidence"
    );
    eprintln!(
        "Security Studio: signed variables, hidden → visible → hidden, encrypted equality index"
    );
    let (_, version) = get(&client()?, node, "version").await?;
    if version["httpAPI"] == "v1" {
        ensure!(
            operations::inspect(binary, node, Some("alice"), Inspect::Policy, "Users")
                .await?
                .contains(id),
            "missing binding"
        );
        ensure!(
            !operations::inspect(binary, node, Some("alice"), Inspect::Storage, "")
                .await?
                .is_empty(),
            "missing storage statistics"
        );
    }
    Ok(())
}
