use super::*;
use reqwest::header::ACCEPT;
use serde::{Deserialize, de::IgnoredAny};
use std::fmt::Write;
use tokio::{sync::mpsc, time};

/// A single read-only connection. The empty first message acknowledges the
/// stream, not a replication event or proof of delivery.
pub async fn follow(node: &Node, events: mpsc::Sender<String>) -> Result<()> {
    // Both supported builds expose v1, including the release advertising v0.
    let request = client_builder()
        .build()?
        .get(format!("{}/api/v1/events", node.url))
        .header(ACCEPT, query::SSE);
    let response = time::timeout(Duration::from_secs(10), request.send())
        .await
        .context("Timed out opening replication events")??;
    ensure!(
        response.status() == StatusCode::OK && query::is_sse(&response),
        "Replication event stream unavailable (HTTP {})",
        response.status()
    );
    query::stream(response, events, summary).await
}

// The wildcard feed includes local updates with entire encoded blocks. Skip
// those fields while deserializing and never copy raw payloads into the UI.
#[derive(Deserialize)]
struct Report<'a> {
    name: &'a str,
    #[serde(borrow)]
    data: Details<'a>,
}

#[derive(Deserialize)]
struct Details<'a> {
    collection_id: Option<&'a str>,
    doc_id: Option<&'a str>,
    event_type: Option<&'a str>,
    topic: Option<&'a str>,
    peer_id: Option<&'a str>,
    #[serde(borrow)]
    collections: Option<Vec<&'a str>>,
    skipped: Option<bool>,
    error: Option<IgnoredAny>,
}

fn id(value: &str) -> Result<&str> {
    ensure!(value.len() <= 128 && document_id(value), "Invalid event ID");
    Ok(value)
}

fn summary(event: &str, payload: &str) -> Result<Option<String>> {
    ensure!(event == "next", "Unexpected replication stream event");
    let Report { name, data } = serde_json::from_str(payload)
        .map_err(|_| anyhow::anyhow!("Invalid replication event payload"))?;
    let mut line = match name {
        "merge-complete" => {
            let collection = id(data.collection_id.context("Missing merge collection ID")?)?;
            // A collection-level merge can have an empty document ID.
            let doc = data.doc_id.context("Missing merge document ID")?;
            if doc.is_empty() {
                format!("{name} collection={collection}")
            } else {
                format!("{name} collection={collection} doc={}", id(doc)?)
            }
        }
        "topic-peer-event" => {
            let Some(change @ ("JOINED" | "LEFT")) = data.event_type else {
                bail!("Invalid topic peer change");
            };
            let topic = data.topic.context("Missing peer topic")?;
            ensure!(
                !topic.is_empty()
                    && topic.len() <= 128
                    && topic.bytes().all(|b| b.is_ascii_graphic()),
                "Invalid peer topic"
            );
            ensure!(data.peer_id.is_some(), "Missing topic peer ID");
            format!("{name} {change} topic={topic}")
        }
        "replicator-completed" => {
            // The release and restricted readers get only an empty object.
            let mut line = name.to_owned();
            if data.error.is_some() {
                line.push_str(" error");
            }
            if data.skipped == Some(true) {
                line.push_str(" skipped");
            }
            if let Some(names) = data.collections.filter(|names| !names.is_empty()) {
                line.push_str(" collections=");
                let start = line.len();
                for name in names {
                    if line.len() > start {
                        line.push(',');
                    }
                    if line.len() - start + name.len() > 128 {
                        line.push_str("...");
                        break;
                    }
                    ensure!(identifier(name), "Invalid event collection name");
                    line.push_str(name);
                }
            }
            line
        }
        "" => bail!("Missing replication event name"),
        _ => return Ok(None), // Updates alone do not imply replication.
    };
    if let Some(peer) = data.peer_id {
        ensure!(
            network::peer_id(peer) == Some(peer),
            "Invalid event peer ID"
        );
        write!(line, " peer={peer}")?;
    }
    Ok(Some(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_updates_do_not_count_as_merges_or_expose_document_fields() {
        let update = r#"{"name":"update","data":{"block":"payload","doc_id":"a"}}"#;
        assert!(summary("next", update).unwrap().is_none());
        let merge = r#"{"name":"merge-complete","data":{"collection_id":"c","doc_id":"a","block":"payload"}}"#;
        assert_eq!(
            summary("next", merge).unwrap().as_deref(),
            Some("merge-complete collection=c doc=a")
        );
        let invalid = r#"{"name":"merge-complete","data":{"collection_id":"c","doc_id":"a\nb"}}"#;
        assert!(summary("next", invalid).is_err());
    }

    #[test]
    fn replicator_completion_does_not_imply_success_or_echo_errors() {
        let release = r#"{"name":"replicator-completed","data":{}}"#;
        assert_eq!(
            summary("next", release).unwrap().as_deref(),
            Some("replicator-completed")
        );
        let failed = r#"{"name":"replicator-completed","data":{"error":"private","collections":["Note"],"skipped":true}}"#;
        assert_eq!(
            summary("next", failed).unwrap().as_deref(),
            Some("replicator-completed error skipped collections=Note")
        );
    }
}
