use super::*;
use futures_util::{StreamExt, stream};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum Owner {
    #[default]
    External,
    Profile(usize),
    Ambiguous,
}

#[derive(Debug)]
pub struct Link {
    pub id: String,
    pub owner: Owner,
    pub active: bool,
    pub push: bool,
    // Opaque CollectionIDs, not subscription names or evidence of delivery.
    pub collections: Option<Vec<String>>,
    pub observers: usize,
}

#[derive(Debug)]
pub struct Profile {
    pub addresses: Result<Vec<String>>,
    pub collections: Result<Vec<String>>,
    pub documents: Result<Vec<String>>,
    pub active_error: Option<String>,
    pub push_error: Option<String>,
    pub links: Vec<Link>,
}

fn identifiers(data: Value, valid: fn(&str) -> bool) -> Result<Vec<String>> {
    let ids: Vec<String> = serde_json::from_value(data).context("Expected an identifier list")?;
    ensure!(ids.iter().all(|id| valid(id)), "Invalid list entry");
    Ok(ids)
}

#[derive(Default)]
struct Edge {
    active: bool,
    push: bool,
    collections: Option<Vec<String>>,
}

fn replicators(data: Value) -> Result<BTreeMap<String, Edge>> {
    let Value::Array(rows) = data else {
        bail!("Expected replicator list");
    };
    let mut edges = BTreeMap::new();
    for row in rows {
        let Value::Object(mut row) = row else {
            bail!("Expected a replicator record");
        };
        let Some(Value::String(id)) = row.remove("ID") else {
            bail!("Missing replicator ID");
        };
        ensure!(
            network::peer_id(&id) == Some(id.as_str()),
            "Invalid replicator ID"
        );
        let collections = match row.remove("CollectionIDs") {
            None | Some(Value::Null) => None,
            Some(ids) => Some(identifiers(ids, |id| {
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic())
            })?),
        };
        edges.insert(
            id,
            Edge {
                push: true,
                collections,
                ..Edge::default()
            },
        );
    }
    Ok(edges)
}

// Keep every source independent. A failed list read isn't an empty list, and
// a configured push target isn't necessarily a connected peer.
fn profile(
    addresses: Result<Vec<String>>,
    active: Result<Vec<Item>>,
    push: Result<Value>,
    collections: Result<Value>,
    documents: Result<Value>,
) -> Profile {
    let (mut edges, push_error) = match push.and_then(replicators) {
        Ok(edges) => (edges, None),
        Err(error) => (BTreeMap::new(), Some(format!("{error:#}"))),
    };
    let active_error = match active {
        Ok(items) => {
            for item in items {
                let id = match network::peer_id(&item.name) {
                    Some(id) if id != item.name => id.to_owned(),
                    _ => item.name,
                };
                edges.entry(id).or_default().active = true;
            }
            None
        }
        Err(error) => Some(format!("{error:#}")),
    };
    let links = edges
        .into_iter()
        .map(|(id, edge)| Link {
            id,
            active: edge.active,
            push: edge.push,
            collections: edge.collections,
            owner: Owner::External,
            observers: 0,
        })
        .collect();
    Profile {
        addresses,
        collections: collections.and_then(|data| identifiers(data, identifier)),
        documents: documents.and_then(|data| identifiers(data, document_id)),
        active_error,
        push_error,
        links,
    }
}

fn resolve(rows: &mut [Profile]) {
    let mut owners = HashMap::new();
    let mut observers = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Ok(addresses) = &row.addresses {
            for id in addresses.iter().filter_map(|s| network::peer_id(s)) {
                let owner = owners.entry(id.to_owned()).or_insert(Owner::Profile(index));
                if *owner != Owner::Profile(index) {
                    *owner = Owner::Ambiguous;
                }
            }
        }
        for link in &row.links {
            if link.active {
                *observers.entry(link.id.clone()).or_insert(0) += 1;
            }
        }
    }
    for row in rows {
        for link in &mut row.links {
            link.owner = owners.get(&link.id).copied().unwrap_or_default();
            link.observers = observers.get(&link.id).copied().unwrap_or_default();
        }
        row.links.sort_by_key(|link| match link.owner {
            Owner::Profile(i) => i,
            _ => usize::MAX,
        });
    }
}

pub async fn snapshot(client: &Client, nodes: &[Node]) -> Vec<Profile> {
    let mut rows = stream::iter(0..nodes.len())
        .map(|index| async move {
            let node = &nodes[index];
            let (addresses, active, push, collections, documents) = tokio::join!(
                network::addresses(client, node),
                peers(client, node),
                network::read(client, node, "replicators"),
                network::read(client, node, "collections"),
                network::read(client, node, "documents")
            );
            profile(addresses, active, push, collections, documents)
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    resolve(&mut rows);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_subscriptions_do_not_erase_independent_observations() {
        let row = profile(
            Ok(vec![]),
            Ok(vec![]),
            Ok(json!([{"ID":"a", "CollectionIDs":[]}, {"ID":"b"}])),
            Ok(json!(["Note", "bad\nname"])),
            Ok(json!(["bae-123"])),
        );
        assert!(row.collections.is_err());
        assert_eq!(row.documents.unwrap(), ["bae-123"]);
        assert_eq!(row.links[0].collections, Some(vec![]));
        assert_eq!(row.links[1].collections, None);

        let row = profile(
            Ok(vec![]),
            Ok(vec![]),
            Ok(json!([{"ID":"a", "CollectionIDs":[null]}])),
            Ok(json!([])),
            Ok(json!(null)),
        );
        assert!(row.push_error.is_some());
        assert!(row.collections.unwrap().is_empty());
        assert!(row.documents.is_err());
    }

    #[test]
    fn aliases_and_duplicate_routes_cannot_invent_links_or_owners() {
        let peer = |name: &str| Item {
            name: name.into(),
            detail: String::new(),
        };
        let mut rows = [
            profile(
                Ok(vec!["a".into()]),
                Ok(vec![peer("b"), peer("b@127.0.0.1:42")]),
                Ok(json!([{"ID":"b", "CollectionIDs":["cid"]}, {"ID":"offline"}])),
                Ok(json!([])),
                Ok(json!([])),
            ),
            profile(
                Ok(vec!["b".into(), "b@127.0.0.1:42".into()]),
                Ok(vec![peer("a")]),
                Err(anyhow::anyhow!("denied")),
                Ok(json!([])),
                Ok(json!([])),
            ),
            profile(
                Ok(vec!["b".into()]),
                Ok(vec![peer("a")]),
                Ok(json!([])),
                Ok(json!([])),
                Ok(json!([])),
            ),
            profile(
                Err(anyhow::anyhow!("offline")),
                Err(anyhow::anyhow!("timeout")),
                Ok(json!([{"ID":"a"}])),
                Ok(json!([])),
                Ok(json!([])),
            ),
        ];
        resolve(&mut rows);
        let [b, offline] = rows[0].links.as_slice() else {
            panic!("expected two distinct peers")
        };
        assert_eq!(b.owner, Owner::Ambiguous);
        assert!(b.active && b.push && b.observers == 1);
        assert_eq!(b.collections.as_ref().unwrap(), &["cid"]);
        assert!(offline.push && !offline.active && offline.owner == Owner::External);
        assert_eq!(rows[1].links[0].owner, Owner::Profile(0));
        assert_eq!(rows[1].links[0].observers, 2);
        assert!(rows[1].push_error.is_some() && rows[3].active_error.is_some());
    }
}
