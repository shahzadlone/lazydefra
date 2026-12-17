use std::path::Path;

use anyhow::{Context, ensure};
use tokio::sync::{mpsc, oneshot};

use super::{Event, spawn, supervise};

/// Only the standalone UDP ticket printed for our exact loopback bind is
/// suitable for passing to `start --pinc-hubs`.
pub fn address(line: &str, port: u16) -> Option<String> {
    let (id, number) = line.split_once("@127.0.0.1:")?;
    (crate::api::network::pinc_id(id)
        && matches!(number.as_bytes().first(), Some(b'1'..=b'9'))
        && number.parse::<u16>().ok() == Some(port))
    .then(|| line.to_owned())
}

pub async fn manage(
    binary: &str,
    root: &Path,
    port: u16,
    events: mpsc::Sender<Event>,
    stop: oneshot::Receiver<()>,
) {
    let launch = || {
        ensure!(root.is_absolute(), "Hub rootdir must be absolute");
        ensure!(port != 0, "Choose a fixed, non-zero hub port");
        // DefraDB owns the persistent identity in ROOT/hub.key. Only the
        // public ticket from stdout ever needs to enter LazyDefra.
        let root = root.to_str().context("Hub rootdir must be UTF-8")?;
        let bind = format!("127.0.0.1:{port}");
        spawn(
            binary,
            ["--rootdir", root, "hub", "--bind", &bind, "--open"],
        )
    };
    let message = match supervise(launch, Some(port), &events, stop).await {
        Ok(status) if status.success() => status.to_string(),
        Ok(status) if status.code() == Some(2) => format!(
            "{status}; check hub logs and use a DefraDB.rs binary whose `hub --help` lists --bind and --open (v0.20.0 has no hub)"
        ),
        Ok(status) => format!("{status}; see hub logs"),
        Err(error) => format!("{error:#}"),
    };
    let _ = events.send(Event::Exited(message)).await;
}

#[cfg(test)]
mod tests {
    use super::super::{Stream, log_lines};
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn accepts_only_the_bound_udp_ticket() {
        let ticket = format!("{ID}@127.0.0.1:9172");
        assert_eq!(address(&ticket, 9172).as_deref(), Some(ticket.as_str()));
        let tagged = format!("04.{ticket}");
        assert_eq!(address(&tagged, 9172).as_deref(), Some(tagged.as_str()));
        assert_eq!(address(&tagged, 9173), None);
        assert_eq!(address(&format!("04.{ticket},127.0.0.1:1"), 9172), None);
        assert_eq!(address(&ticket, 9173), None);
        assert_eq!(address(&format!("{ID}@127.0.0.1:0"), 0), None);
        for line in [
            format!("pinc hub running address={ticket}"),
            format!("{ticket},192.0.2.1:9172"),
            format!("{ticket} "),
            format!("{ID}@tcp://127.0.0.1:9172"),
            format!("{ID}@0.0.0.0:9172"),
            format!("{ID}@127.0.0.1:+9172"),
            format!("{ID}@127.0.0.1:09172"),
            ticket.to_ascii_uppercase(),
            ticket[1..].to_owned(),
            ticket.replace('f', "g"),
        ] {
            assert_eq!(address(&line, 9172), None, "{line}");
        }
    }

    #[tokio::test]
    async fn readiness_survives_a_full_event_queue() {
        let (tx, mut rx) = mpsc::channel(1);
        tx.try_send(Event::Started(None)).unwrap();
        let ticket = format!("{ID}@127.0.0.1:9172");
        let stdout = format!("{ticket}\n");
        let drain = async {
            let _ = rx.recv().await;
            rx.recv().await
        };
        let read = async move { log_lines(stdout.as_bytes(), &tx, Stream::HubStdout(9172)).await };
        let (result, event) = tokio::join!(biased; read, drain);
        result.unwrap();
        assert!(matches!(event, Some(Event::Log(line)) if line == ticket));
    }

    #[tokio::test]
    async fn stderr_and_control_stripping_cannot_create_readiness() {
        let (tx, mut rx) = mpsc::channel(2);
        let stderr = format!("{ID}@127.0.0.1:9172\n");
        let stdout = format!("{ID}\x1b@127.0.0.1:9172\n");
        log_lines(stderr.as_bytes(), &tx, Stream::HubLog)
            .await
            .unwrap();
        log_lines(stdout.as_bytes(), &tx, Stream::HubStdout(9172))
            .await
            .unwrap();
        for _ in 0..2 {
            let Event::Log(line) = rx.try_recv().unwrap() else {
                panic!("expected log");
            };
            assert_eq!(address(&line, 9172), None);
        }
    }
}
