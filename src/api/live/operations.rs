use super::*;
use crate::process::{
    backup,
    operations::{self, Inspect},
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
                } else {
                    let reviewed = backup::prepare(binary, &path).await?;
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
    for alias in ["alice", "bob"] {
        let root = node.rootdir.as_ref().unwrap().to_str().unwrap();
        process::checked(
            binary,
            &["--rootdir", root, "identity", "new", "--name", alias].map(String::from),
        )
        .await?;
    }
    let names = operations::identities(binary, node).await?;
    ensure!(
        ["alice", "bob"]
            .iter()
            .all(|name| names.iter().any(|n| n == name)),
        "missing named identities"
    );
    let alice = |input: &str| process::command_args(node, Some("alice"), input);
    let policy = r#"acp document policy add '{"name":"doc","resources":[{"name":"users","relations":[{"name":"reader","types":["actor"]}],"permissions":[{"name":"read","expr":"reader"},{"name":"update"},{"name":"delete"}]}]}'"#;
    let result = process::checked(binary, &alice(policy)?).await?;
    let body: Value = serde_json::from_str(&result)?;
    let id = body["PolicyID"].as_str().context("missing policy ID")?;
    let add = format!(
        r#"collection add 'type Users @policy(id: "{id}", resource: "users") {{ name: String }}'"#
    );
    process::checked(binary, &alice(&add)?).await?;
    process::checked(
        binary,
        &alice(r#"query 'mutation { add_Users(input:{name:"sample"}) { name } }'"#)?,
    )
    .await?;
    for (name, expected) in [("alice", json!([{"name":"sample"}])), ("bob", json!([]))] {
        operations::inspect(binary, node, Some(name), Inspect::Node, "").await?;
        let args = process::command_args(node, Some(name), "query '{ Users { name } }'")?;
        let result = process::checked(binary, &args).await?;
        ensure!(
            query_data(serde_json::from_str(&result)?)?["Users"] == expected,
            "unexpected visible rows for {name}"
        );
    }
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
