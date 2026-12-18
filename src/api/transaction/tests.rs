use super::*;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

// Drop the commit reply entirely. A second POST would be unsafe even if the
// outcome lookup races ahead of the original commit and reports open.
#[tokio::test]
async fn lost_commit_uses_only_get_and_never_unlocks_replay() -> Result<()> {
    for (receipt, closed, label) in [
        (r#"{"outcome":"committed"}"#, true, "Committed"),
        (r#"{"outcome":"aborted"}"#, true, "Aborted"),
        (r#"{"outcome":"open"}"#, false, "Open"),
        (r#"{"outcome":"committing"}"#, false, "Committing"),
        (r#"{"outcome":"indeterminate"}"#, false, "Indeterminate"),
        (r#"{"outcome":"unknown"}"#, false, "Unknown"),
        (
            r#"{"outcome":"committed","error":"missing"}"#,
            false,
            "Outcome unknown",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let node = Node {
            name: "fixture".into(),
            url: format!("http://{}", listener.local_addr()?),
            readonly: false,
            rootdir: None,
            start_args: vec![],
        };
        let server = tokio::spawn(async move {
            for (method, reply) in [("POST", None), ("GET", Some(receipt))] {
                let (socket, _) = listener.accept().await?;
                let mut stream = BufReader::new(socket);
                let mut line = String::new();
                stream.read_line(&mut line).await?;
                assert_eq!(line, format!("{method} /api/v1/tx/0 HTTP/1.1\r\n"));
                loop {
                    line.clear();
                    ensure!(stream.read_line(&mut line).await? > 0, "Missing headers");
                    if line == "\r\n" {
                        break;
                    }
                }
                if let Some(body) = reply {
                    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        let mut tx = Transaction {
            node,
            api: "v1",
            auth: None,
            actor: "Unsigned HTTP".into(),
            id: 0,
            journal: String::new(),
            uncertain_statement: false,
            finalizing: false,
        };
        let client = super::super::client_builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(2))
            .build()?;
        let (resolved, report) = tx.apply(&client, Action::Commit).await?;
        assert_eq!(resolved, closed);
        assert!(report.contains(label), "{report}");
        assert!(tx.apply(&client, Action::Commit).await.is_err());
        assert!(tx.apply(&client, Action::Discard).await.is_err());
        tokio::time::timeout(std::time::Duration::from_secs(2), server).await???;
    }
    Ok(())
}
