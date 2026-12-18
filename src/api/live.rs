//! Opt-in contract suite. This starts its own disposable child, never a configured endpoint.
mod documents;
#[cfg(unix)]
mod operations;
mod ranking;
mod replication;
mod transaction;
mod transfer;
use super::*;
use crate::process;
use serde_json::json;
use std::{collections::HashSet, net::TcpListener};
use tokio::{
    sync::{mpsc, oneshot},
    time,
};

#[tokio::test]
#[ignore = "requires LAZYDEFRA_TEST_BINARY; run scripts/compat.sh"]
async fn defradb_contract() -> Result<()> {
    let binary = std::env::var("LAZYDEFRA_TEST_BINARY")?;
    let dir = tempfile::tempdir()?;
    let address = TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let node = Node {
        name: "disposable".into(),
        url: format!("http://{address}"),
        rootdir: Some(dir.path().to_owned()),
        start_args: [
            "--no-p2p",
            "--no-keyring",
            "--development",
            "--store=memory",
            "--log-level=error",
        ]
        .map(String::from)
        .into(),
        readonly: false,
    };
    let client = client()?;
    let (tx, mut events) = mpsc::channel(64);
    let (stop, stopped) = oneshot::channel();
    let server = node.clone();
    let exe = binary.clone();
    let child = tokio::spawn(async move { process::manage(&exe, &server, tx, stopped).await });
    let logs = tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            eprintln!("{event:?}");
        }
    });
    let result = async {
        time::timeout(Duration::from_secs(15), async {
            while !child.is_finished() {
                if health(&client, &node).await.is_ok() {
                    return Ok(());
                }
                time::sleep(Duration::from_millis(100)).await;
            }
            bail!("DefraDB exited during startup")
        })
        .await
        .context("DefraDB did not become healthy within 15s")??;
        exercise(&client, &node, &binary).await
    }
    .await;
    let _ = stop.send(());
    child.await?;
    logs.await?;
    result?;
    replication::exercise(&binary, &client, dir.path()).await?;
    #[cfg(unix)]
    operations::exercise(&client, dir.path()).await?;
    Ok(())
}

async fn exercise(client: &Client, node: &Node, binary: &str) -> Result<()> {
    let (_, version) = get(client, node, "version").await?;
    eprintln!("DefraDB: {version}");
    if let Ok(commit) = std::env::var("LAZYDEFRA_TEST_COMMIT") {
        ensure!(
            version["commit"] == commit,
            "binary does not match requested upstream commit {commit}"
        );
    }
    let checks = capabilities::inspect(client, node, binary).await;
    let expected = if version["httpAPI"] == "v0" {
        "Not listed"
    } else {
        "Listed"
    };
    for pair in [
        ("HTTP version", "v1"),
        ("HTTP collections", "v1"),
        ("HTTP active peers", "Unavailable"),
        ("GraphQL alias + @skip", "Available"),
        ("GraphQL introspection", "Available"),
        ("GraphQL _commits", "Listed"),
        ("CLI client", "Listed"),
        ("CLI storage stats", expected),
        ("CLI hub", expected),
    ] {
        ensure!(
            checks.contains(&pair),
            "Capability mismatch: expected {pair:?}, observed {checks:?}"
        );
    }
    let command = |text| process::command_args(node, None, text);
    process::run(
        binary,
        &command("collection add 'type Book { title: String @index pages: Int }'")?,
    )
    .await?;
    ensure!(
        process::run(binary, &command("collection list")?)
            .await?
            .contains("Book"),
        "CLI did not list Book"
    );
    ensure!(
        collections(client, node)
            .await?
            .iter()
            .any(|c| c.name == "Book"),
        "HTTP did not list Book"
    );
    ensure!(
        inspect_collection(client, node, "Book")
            .await?
            .contains("title"),
        "missing schema field"
    );
    ensure!(
        explore::indexes(client, node, "Book")
            .await?
            .contains("title"),
        "missing title index"
    );
    ensure!(
        super::completions(client, node)
            .await?
            .get("Book")
            .is_some_and(|fields| fields.iter().any(|s| s == "title")),
        "missing schema completion"
    );

    let books = (0..21)
        .map(|i| format!(r#"{{title:"Volume {i:02}",pages:{i}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let mutation = format!("mutation {{ add_Book(input: [{books}]) {{ _docID }} }}");
    let response = query::run(client, node, &mutation, &json!({})).await?;
    let added = query_data(serde_json::from_str(&response)?)?;
    ensure!(
        added["add_Book"]
            .as_array()
            .is_some_and(|values| values.len() == 21),
        "unexpected batch creation response"
    );
    let lookup = "query One($pages: Int!) { Book(filter: {pages: {_eq: $pages}}) { title } }";
    let variables = json!({"pages": 12});
    let result = query::run(client, node, lookup, &variables).await?;
    ensure!(
        query_data(serde_json::from_str(&result)?)?["Book"] == json!([{"title": "Volume 12"}]),
        "query variables did not select the requested document"
    );
    crate::automation::live::exercise(node, binary).await?;
    let (_, explain) = query::prepare(lookup, true)?;
    let plan = query::run(client, node, &explain, &variables).await?;
    ensure!(
        query_data(serde_json::from_str(&plan)?)?["explain"]["operationNode"][0].is_object(),
        "missing explain plan"
    );

    let mut ids = HashSet::new();
    for (offset, count, more) in [(0, 10, true), (10, 10, true), (20, 1, false)] {
        let page = explore::page(client, node, "Book", offset, "").await?;
        ensure!(
            page.rows.len() == count && page.more == more,
            "incorrect page at offset {offset}"
        );
        for row in page.rows {
            ensure!(
                ids.insert(row["_docID"].to_string()),
                "document repeated between pages"
            );
        }
    }
    let readonly = Node {
        readonly: true,
        ..node.clone()
    };
    ensure!(
        query::run(client, &readonly, lookup, &variables)
            .await
            .is_err(),
        "free-form query accepted on a read-only node"
    );
    let filtered = explore::page(client, &readonly, "Book", 0, "lUmE 12").await?;
    ensure!(
        filtered.rows.len() == 1 && filtered.rows[0]["title"] == "Volume 12",
        "unexpected search results"
    );
    let id = filtered.rows[0]["_docID"]
        .as_str()
        .context("missing document ID")?;
    let before = edit::document(client, &readonly, "Book", id).await?;
    let patch = json!({"title":"Revised"});
    let preview = edit::preview(&before, &patch)?;
    ensure!(
        preview.contains("Volume 12") && preview.contains("Revised"),
        "missing proposed diff"
    );
    ensure!(
        edit::apply(client, &readonly, "Book", id, &before, &patch)
            .await
            .is_err(),
        "read-only write accepted"
    );
    let diff = edit::apply(client, node, "Book", id, &before, &patch).await?;
    ensure!(
        diff.contains("Volume 12") && diff.contains("Revised"),
        "missing committed diff"
    );
    ensure!(
        edit::apply(client, node, "Book", id, &before, &json!({"title":"stale"}))
            .await
            .is_err(),
        "stale write accepted"
    );
    let after = edit::document(client, node, "Book", id).await?;
    ensure!(
        after["title"] == "Revised" && after["pages"] == 12,
        "patch changed unrelated fields or did not commit"
    );
    let commits = explore::history(client, &readonly, "Book", id).await?;
    ensure!(
        commits.contains(id) && commits.contains("cid"),
        "commit history did not identify the changed document"
    );
    time::timeout(Duration::from_secs(10), subscription(client, node))
        .await
        .context("timed out waiting for a subscription update")??;
    schema_studio(client, node, &readonly).await?;
    documents::exercise(client, node, &readonly).await?;
    transaction::exercise(client, node, binary).await?;
    ranking::exercise(client, node, binary).await
}

async fn schema_studio(client: &Client, node: &Node, readonly: &Node) -> Result<()> {
    use studio::Kind::*;
    let draft = |kind, input: &str| studio::prepare(client, node, kind, input.to_owned());
    let sdl = "type Category { parent: Category children: [Category] name: String }";
    ensure!(
        studio::prepare(client, readonly, Add, sdl.into())
            .await
            .is_err(),
        "Read-only SDL accepted"
    );
    let stale = draft(Add, sdl).await?.plan.context("No SDL review")?;
    draft(Add, sdl)
        .await?
        .plan
        .unwrap()
        .apply(client, node)
        .await?;
    ensure!(
        stale
            .apply(client, node)
            .await
            .unwrap_err()
            .to_string()
            .contains("changed since review"),
        "Stale review not refused"
    );
    ensure!(
        studio::relationships(client, readonly)
            .await?
            .contains("Category.children -> Category (many)"),
        "Missing self relation"
    );
    let remove = r#"[{"op":"remove","path":"/Category/Fields/0"}]"#;
    ensure!(
        draft(Patch, remove).await?.plan.is_none(),
        "Destructive migration enabled"
    );
    let migration =
        r#"[{"op":"add","path":"/Category/Fields/-","value":{"Name":"subtitle","Kind":11}}]"#;
    for (kind, input) in [
        (Patch, migration),
        (Index, "Category bySubtitle subtitle"),
        (Drop, "Category bySubtitle"),
    ] {
        draft(kind, input)
            .await?
            .plan
            .context("No schema plan")?
            .apply(client, node)
            .await?;
        ensure!(
            inspect_collection(client, node, "Category")
                .await?
                .contains("subtitle"),
            "Missing migrated field"
        );
        ensure!(
            explore::indexes(client, node, "Category")
                .await?
                .contains("bySubtitle")
                == (kind == Index),
            "Unexpected index readback"
        );
    }
    Ok(())
}

async fn subscription(client: &Client, node: &Node) -> Result<()> {
    let watch =
        "subscription Watch($pages: Int!) { Book(filter: {pages: {_eq: $pages}}) { title } }";
    let variables = json!({"pages": 42});
    let (tx, mut rx) = mpsc::channel(1);
    // The HTTP response headers mean the server is listening. Don't race the
    // mutation against registration, or spawn a task that outlives cancellation.
    let event = tokio::select! {
        result = query::subscribe(client, node, watch, &variables, tx) => {
            result?;
            bail!("subscription ended before the update")
        }
        result = async {
            ensure!(
                rx.recv().await.context("stream did not open")?.is_empty(),
                "missing readiness signal"
            );
            let mutation = r#"mutation { add_Book(input: {title: "Stream", pages: 42}) { title } }"#;
            let result = query::run(client, node, mutation, &json!({})).await?;
            query_data(serde_json::from_str(&result)?)?;
            rx.recv().await.context("missing subscription event")
        } => result?,
    };
    ensure!(
        rx.is_closed(),
        "subscription still running after cancellation"
    );
    ensure!(
        query_data(serde_json::from_str(&event)?)?["Book"] == json!([{"title": "Stream"}]),
        "unexpected subscription event"
    );
    Ok(())
}
