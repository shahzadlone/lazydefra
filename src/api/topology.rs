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
    pub observers: usize,
}

#[derive(Debug)]
pub struct Profile {
    pub addresses: Result<Vec<String>>,
    pub active_error: Option<String>,
    pub push_error: Option<String>,
    pub links: Vec<Link>,
}

async fn replicators(client: &Client, node: &Node) -> Result<Vec<String>> {
    let data = network::read(client, node, "replicators").await?;
    data.as_array()
        .context("Expected replicator list")?
        .iter()
        .map(|row| {
            let id = row["ID"].as_str().context("Missing replicator ID")?;
            ensure!(network::peer_id(id) == Some(id), "Invalid replicator ID");
            Ok(id.to_owned())
        })
        .collect()
}

// Keep every source independent. A failed list read isn't an empty list, and
// a configured push target isn't necessarily a connected peer.
fn profile(
    addresses: Result<Vec<String>>,
    active: Result<Vec<Item>>,
    push: Result<Vec<String>>,
) -> Profile {
    let mut edges = BTreeMap::<String, (bool, bool)>::new();
    let active_error = match active {
        Ok(items) => {
            for item in items {
                let id = match network::peer_id(&item.name) {
                    Some(id) if id != item.name => id.to_owned(),
                    _ => item.name,
                };
                edges.entry(id).or_default().0 = true;
            }
            None
        }
        Err(error) => Some(format!("{error:#}")),
    };
    let push_error = match push {
        Ok(ids) => {
            for id in ids {
                edges.entry(id).or_default().1 = true;
            }
            None
        }
        Err(error) => Some(format!("{error:#}")),
    };
    let links = edges
        .into_iter()
        .map(|(id, (active, push))| Link {
            id,
            active,
            push,
            owner: Owner::External,
            observers: 0,
        })
        .collect();
    Profile {
        addresses,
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
            let (addresses, active, push) = tokio::join!(
                network::addresses(client, node),
                peers(client, node),
                replicators(client, node)
            );
            profile(addresses, active, push)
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
                Ok(vec!["b".into(), "offline".into()]),
            ),
            profile(
                Ok(vec!["b".into(), "b@127.0.0.1:42".into()]),
                Ok(vec![peer("a")]),
                Err(anyhow::anyhow!("denied")),
            ),
            profile(Ok(vec!["b".into()]), Ok(vec![peer("a")]), Ok(vec![])),
            profile(
                Err(anyhow::anyhow!("offline")),
                Err(anyhow::anyhow!("timeout")),
                Ok(vec!["a".into()]),
            ),
        ];
        resolve(&mut rows);
        let [b, offline] = rows[0].links.as_slice() else {
            panic!("expected two distinct peers")
        };
        assert_eq!(b.owner, Owner::Ambiguous);
        assert!(b.active && b.push && b.observers == 1);
        assert!(offline.push && !offline.active && offline.owner == Owner::External);
        assert_eq!(rows[1].links[0].owner, Owner::Profile(0));
        assert_eq!(rows[1].links[0].observers, 2);
        assert!(rows[1].push_error.is_some() && rows[3].active_error.is_some());
    }
}
