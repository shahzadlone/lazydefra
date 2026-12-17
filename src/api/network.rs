use std::fmt::Write;
use std::net::SocketAddr;

use super::*;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Action {
    Connect,
    Disconnect,
    Subscribe,
    Unsubscribe,
    SubscribeDoc,
    UnsubscribeDoc,
    SyncDoc,
    AddReplicator,
    RemoveReplicator,
}

// Pinc advertises legacy keys as hex and newer identities as tag.hex.
// The algorithm tag is part of the identity, not a routing prefix.
pub(crate) fn pinc_id(id: &str) -> bool {
    let hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let key = match id.split_once('.') {
        Some((tag, key)) if tag.len() == 2 && hex(tag) => key,
        Some(_) => return false,
        None => id,
    };
    key.len() == 64 && hex(key)
}

fn raw_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && (id.bytes().all(|b| b.is_ascii_alphanumeric()) || pinc_id(id))
}

fn ticket(address: &str) -> bool {
    address.starts_with("endpoint")
        && (9..=4096).contains(&address.len())
        && address.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Release libp2p multiaddresses end in the destination ID, even via a relay.
/// Pinc and Iroh can also advertise a bare ID or ID@socket. An opaque Iroh
/// ticket is dialable but isn't itself an ID for comparison or removal.
pub fn peer_id(address: &str) -> Option<&str> {
    if address.len() > 4096 || ticket(address) || !address.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let address = address
        .strip_prefix("pinc://")
        .or_else(|| address.strip_prefix("iroh://"))
        .unwrap_or(address);
    let id = if let Some((route, id)) = address.rsplit_once("/p2p/") {
        if !route.starts_with('/') && route.parse::<SocketAddr>().is_err() {
            return None;
        }
        id
    } else if let Some((id, sockets)) = address.split_once('@') {
        if !sockets.split(',').all(|s| s.parse::<SocketAddr>().is_ok()) {
            return None;
        }
        id
    } else {
        address
    };
    raw_id(id).then_some(id)
}

fn address_valid(address: &str) -> bool {
    if ticket(address) {
        return true;
    }
    peer_id(address).is_some_and(|id| {
        // Without a route or scheme, accept the base32 and hex endpoint forms.
        id != address
            || id.len() == 52
            || pinc_id(id)
            || (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    })
}

pub fn validate(action: Action, target: &str, collection: &str) -> Result<()> {
    use Action::*;
    if matches!(
        action,
        Subscribe | Unsubscribe | SyncDoc | AddReplicator | RemoveReplicator
    ) {
        ensure!(
            collection.len() <= MAX_QUERY && identifier(collection),
            "Enter a single collection name"
        );
    }
    match action {
        Connect | Disconnect | AddReplicator => {
            ensure!(address_valid(target), "Enter a P2P address from peer info");
        }
        RemoveReplicator => {
            ensure!(
                raw_id(target) && !ticket(target),
                "Enter the replicator ID, not its address"
            );
        }
        SubscribeDoc | UnsubscribeDoc | SyncDoc => {
            ensure!(
                target.len() <= MAX_QUERY && document_id(target),
                "Enter a single document ID"
            );
        }
        Subscribe | Unsubscribe => {}
    }
    Ok(())
}

// Both supported servers expose this route set, including DELETEs with JSON
// bodies. In particular a 404 can mean a missing collection, not a missing API.
fn url(node: &Node, path: &str) -> String {
    format!("{}/api/v1/p2p/{path}", node.url)
}

#[derive(Serialize)]
struct SyncRequest<'a> {
    #[serde(rename = "collectionName")]
    collection: &'a str,
    #[serde(rename = "docIDs")]
    ids: [&'a str; 1],
}

// Omitting Collections or spelling it incorrectly on DELETE removes the entire
// replicator on servers where this field defaults to an empty list.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ReplicatorRequest<'a> {
    collections: [&'a str; 1],
    #[serde(flatten)]
    peer: ReplicatorPeer<'a>,
}

#[derive(Serialize)]
enum ReplicatorPeer<'a> {
    Addresses([&'a str; 1]),
    #[serde(rename = "ID")]
    Id(&'a str),
}

fn request(
    client: &Client,
    node: &Node,
    action: Action,
    target: &str,
    collection: &str,
) -> Result<reqwest::RequestBuilder> {
    use Action::*;
    ensure!(!node.readonly, "Cannot change P2P on a read-only node");
    validate(action, target, collection)?;
    let post = |path| client.post(url(node, path));
    let delete = |path| client.delete(url(node, path));
    Ok(match action {
        Connect => post("connect").json(&[target]),
        Disconnect => post("disconnect").json(&[target]),
        Subscribe => post("collections").json(&[collection]),
        Unsubscribe => delete("collections").json(&[collection]),
        SubscribeDoc => post("documents").json(&[target]),
        UnsubscribeDoc => delete("documents").json(&[target]),
        SyncDoc => post("documents/sync").json(&SyncRequest {
            collection,
            ids: [target],
        }),
        AddReplicator => post("replicators").json(&ReplicatorRequest {
            collections: [collection],
            peer: ReplicatorPeer::Addresses([target]),
        }),
        RemoveReplicator => delete("replicators").json(&ReplicatorRequest {
            collections: [collection],
            peer: ReplicatorPeer::Id(target),
        }),
    })
}

pub async fn apply(
    client: &Client,
    node: &Node,
    action: Action,
    target: &str,
    collection: &str,
) -> Result<String> {
    let response = request(client, node, action, target, collection)?
        .send()
        .await
        .context("P2P outcome unknown. Inspect the node before retrying.")?;
    let status = response.status();
    // DefraDB acknowledges with an empty body or JSON null. Never treat a
    // redirect or a proxy returning an HTML page as an acknowledgement.
    if !status.is_success() {
        json(response).await?;
    } else if status != StatusCode::NO_CONTENT && response.content_length() != Some(0) {
        let result = json(response)
            .await
            .context("Invalid acknowledgement. Inspect the node before retrying.")?;
        ensure!(
            result.is_null(),
            "Unexpected P2P response: {result}. Inspect the node before retrying."
        );
    }
    Ok(format!(
        "{action:?} accepted (HTTP {status}).\nRefresh replication details and compare document heads to verify the result."
    ))
}

pub(super) async fn read(client: &Client, node: &Node, path: &str) -> Result<Value> {
    json(client.get(url(node, path)).send().await?).await
}

pub async fn addresses(client: &Client, node: &Node) -> Result<Vec<String>> {
    let addresses: Vec<String> = serde_json::from_value(read(client, node, "info").await?)
        .context("Expected an array of P2P addresses")?;
    ensure!(
        addresses.iter().all(|address| address_valid(address)),
        "Invalid address in P2P info"
    );
    Ok(addresses)
}

fn record(text: &mut String, data: &Value) -> Result<()> {
    // Compact nested lists, but keep even large sets of counters scannable.
    for (key, value) in data.as_object().context("Expected a record")? {
        if let Some(fields) = value.as_object() {
            writeln!(text, "  {key:?}:")?;
            for (name, field) in fields {
                writeln!(text, "    {name:?}: {field}")?;
            }
        } else {
            writeln!(text, "  {key:?}: {value}")?;
        }
    }
    Ok(())
}

fn section(text: &mut String, path: &str, data: Value) -> Result<()> {
    if path == "sync/status" {
        return record(text, &data);
    }
    let entries = data.as_array().context("Expected a list")?;
    if entries.is_empty() {
        writeln!(text, "  (none)")?;
    }
    for entry in entries {
        if path == "replicators" {
            record(text, entry)?;
            text.push('\n');
        } else {
            let item = entry
                .as_str()
                .filter(|s| !s.is_empty() && !s.contains(char::is_control))
                .context("Invalid list entry")?;
            writeln!(text, "  {item}")?;
        }
    }
    Ok(())
}

pub async fn report(client: &Client, node: &Node) -> Result<String> {
    const SECTIONS: [(&str, &str); 6] = [
        ("Peer addresses", "info"),
        ("Connections", "active-peers"),
        ("Collection subscriptions", "collections"),
        ("Document subscriptions", "documents"),
        ("Replicators", "replicators"),
        ("Sync diagnostics", "sync/status"),
    ];
    let results =
        futures_util::future::join_all(SECTIONS.map(|(_, path)| read(client, node, path)));
    let mut text = String::new();
    for ((title, path), result) in SECTIONS.into_iter().zip(results.await) {
        writeln!(text, "{title}")?;
        let start = text.len();
        if let Err(error) = result.and_then(|data| section(&mut text, path, data)) {
            text.truncate(start);
            writeln!(text, "  Unavailable (p2p/{path}): {error:#}")?;
        }
        text.push('\n');
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    #[test]
    fn peer_identity_is_independent_of_route() {
        let direct = format!("{ID}@127.0.0.1:9000");
        let ipv6 = format!("pinc://{ID}@[::1]:9001");
        assert_eq!(peer_id(&direct), Some(ID));
        assert_eq!(peer_id(&ipv6), Some(ID));
        assert_eq!(
            peer_id("/ip4/127.0.0.1/tcp/9000/p2p/relay/p2p-circuit/p2p/destination"),
            Some("destination")
        );
        assert!(validate(Action::Connect, &direct, "").is_ok());
        assert!(validate(Action::RemoveReplicator, &direct, "Book").is_err());
        assert!(validate(Action::Connect, &format!("{ID}@127.0.0.1:70000"), "").is_err());
        assert!(validate(Action::Disconnect, "/ip4/127.0.0.1/tcp/9/p2p/id\n", "").is_err());
    }

    #[test]
    fn tagged_pinc_ids_survive_resolution_and_replicator_removal() {
        let id = format!("04.{ID}");
        let address = format!("pinc://{id}@127.0.0.1:9000,[::1]:9001");
        assert_eq!(peer_id(&address), Some(id.as_str()));
        assert!(validate(Action::Connect, &id, "").is_ok());
        assert!(validate(Action::AddReplicator, &address, "Book").is_ok());
        assert!(validate(Action::RemoveReplicator, &id, "Book").is_ok());
        assert!(validate(Action::RemoveReplicator, &address, "Book").is_err());
        for bad in [
            format!("4.{ID}"),
            format!("zz.{ID}"),
            format!("04.{ID}0"),
            format!("04.04.{ID}"),
        ] {
            assert!(peer_id(&bad).is_none());
        }
    }

    #[test]
    fn scoped_actions_require_one_collection() {
        for action in [
            Action::Subscribe,
            Action::Unsubscribe,
            Action::SyncDoc,
            Action::AddReplicator,
            Action::RemoveReplicator,
        ] {
            for invalid in ["", " ", "*", "Book,Author", "Book\n"] {
                assert!(validate(action, ID, invalid).is_err());
            }
        }
    }

    #[test]
    fn removal_never_defaults_to_every_collection() {
        let client = client().unwrap();
        let mut node: Node = toml::from_str("name = 'n'\nurl = 'http://127.0.0.1:9181'").unwrap();
        let remove = |node: &Node| request(&client, node, Action::RemoveReplicator, ID, "Book");
        let request = remove(&node).unwrap().build().unwrap();
        let body = request.body().unwrap().as_bytes().unwrap();
        let data: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(data, serde_json::json!({"ID": ID, "Collections": ["Book"]}));
        node.readonly = true;
        assert!(remove(&node).unwrap_err().to_string().contains("read-only"));
    }
}
