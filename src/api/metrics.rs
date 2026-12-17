use super::*;

// Keep absent, rejected and malformed counters distinct from a measured zero.
// Never retain peer identifiers or per-peer queues from the status response.
#[derive(Default, Serialize)]
pub struct Counters {
    pub pending_dags: Option<u64>,
    pub active_jobs: Option<u64>,
    pub queued_items: Option<u64>,
    pub failed_total: Option<u64>,
}

impl Counters {
    fn parse(data: &Value) -> Self {
        let backlog = &data["push_backlog"];
        Self {
            pending_dags: data["pending_dags"].as_u64(),
            active_jobs: backlog["active_jobs"].as_u64(),
            queued_items: backlog["queued_items"].as_u64(),
            failed_total: backlog["failed_total"].as_u64(),
        }
    }
}

pub async fn counters(client: &Client, node: &Node) -> Counters {
    network::read(client, node, "sync/status")
        .await
        .map(|body| Counters::parse(&body))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_status_preserves_zero_without_exporting_peer_details() {
        let sample = Counters::parse(&serde_json::json!({
            "pending_dags": 0, "push_backlog": {"active_jobs": 3, "queued_items": -1,
            "per_peer": [{"id":"private"}]}
        }));
        assert_eq!(
            serde_json::to_value(sample).unwrap(),
            serde_json::json!({
                "pending_dags":0, "active_jobs":3, "queued_items":null, "failed_total":null
            })
        );
    }
}
