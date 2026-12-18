use super::*;
use crate::config::Node;
use clap::Parser;
use serde_json::Value;
use std::fs;

pub(crate) async fn exercise(node: &Node, binary: &str) -> Result<()> {
    // Reserve an unused loopback address without ever listening on it.
    let offline = tokio::net::TcpSocket::new_v4()?;
    offline.bind("127.0.0.1:0".parse()?)?;
    let dir = tempfile::tempdir()?;
    let workspace = dir.path().join("test.toml");
    fs::write(
        &workspace,
        format!(
            r#"binary = {}
[[nodes]]
name = "writer"
url = "{}"
rootdir = {}
[[nodes]]
name = "offline"
url = "http://{}"
[[nodes]]
name = "observer"
url = "{}"
readonly = true
"#,
            toml::Value::String(binary.to_owned()),
            node.url,
            toml::Value::String(node.rootdir.as_ref().unwrap().display().to_string()),
            offline.local_addr()?,
            node.url
        ),
    )?;
    let workflow = dir.path().join("workflow.toml");
    fs::write(
        &workflow,
        r#"version = 1
[[steps]]
action = "graphql"
query = 'query Find($p: Int!) { Book(filter: {pages: {_eq: $p}}) { title } }'
variables = '{"p":12}'
[[steps]]
action = "client"
command = "collection list"
"#,
    )?;
    for (target, expected) in [
        ("--all", ExitCode::FAILURE),
        ("--target=writer", ExitCode::SUCCESS),
    ] {
        let mut cli = Cli::try_parse_from([
            "lazydefra",
            "-c",
            workspace.to_str().unwrap(),
            "run",
            target,
            "--approve-writes",
            "--show-data",
            "workflow",
            workflow.to_str().unwrap(),
        ])?;
        let Some(crate::Command::Run(options)) = cli.command.take() else {
            unreachable!()
        };
        let mut jsonl = vec![];
        let code = options.execute(cli, &mut jsonl).await?;
        let rows = serde_json::Deserializer::from_slice(&jsonl)
            .into_iter::<Value>()
            .collect::<serde_json::Result<Vec<_>>>()?;
        ensure!(
            code == expected
                && rows[0]["status"] == "ok"
                && rows[0]["data"]["data"]["Book"] == json!([{"title":"Volume 12"}]),
            "Unexpected automation query result"
        );
        if expected == ExitCode::FAILURE {
            ensure!(
                rows.len() == 6
                    && rows[1]["status"] == "failed"
                    && rows[1]["reason"] == "unreachable"
                    && rows[2]["reason"] == "read-only"
                    && rows[3]["status"] == "not_run"
                    && rows[4]["status"] == "not_run"
                    && rows[5]["status"] == "skipped",
                "Incorrect partial failure or later step executed"
            );
        } else {
            ensure!(
                rows.len() == 2
                    && rows[1]["status"] == "ok"
                    && rows[1]["data"].as_str().is_some_and(|s| s.contains("Book")),
                "Missing CLI result"
            );
        }
    }
    eprintln!(
        "Automation: variable-bound read, CLI, offline failure, read-only exclusion and stop verified"
    );
    Ok(())
}
