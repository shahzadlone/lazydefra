use super::*;
use futures_util::{StreamExt, stream};
use std::{collections::HashMap, fmt::Write};

// Map an observed connection only when its transport ID has one owner.
// A profile can be an alias, and an unknown peer need not be in the workspace.
pub async fn snapshot(client: &Client, nodes: &[Node]) -> Result<String> {
    let rows = stream::iter(0..nodes.len())
        .map(|index| async move {
            let node = &nodes[index];
            tokio::join!(network::addresses(client, node), peers(client, node))
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    let mut owners = HashMap::new();
    for (node, (addresses, _)) in nodes.iter().zip(&rows) {
        if let Ok(addresses) = addresses {
            for id in addresses.iter().filter_map(|s| network::peer_id(s)) {
                let name = node.name.as_str();
                let owner = owners.entry(id).or_insert(name);
                if *owner != name {
                    *owner = "multiple profiles";
                }
            }
        }
    }
    let mut text = String::from("Active links · observed per node, not proof of sync\n");
    for (node, (addresses, links)) in nodes.iter().zip(&rows) {
        writeln!(text, "\n● {} · {}", node.name, node.url)?;
        match links {
            Err(error) => writeln!(text, "  └─ Unavailable: {error:#}")?,
            Ok(links) if links.is_empty() => writeln!(text, "  └─ No active peers")?,
            Ok(links) => {
                for link in links {
                    let id = network::peer_id(&link.name).unwrap_or(&link.name);
                    let name = owners.get(id).copied().unwrap_or("unmapped");
                    writeln!(text, "  ├─→ {name} · {id}")?;
                }
            }
        }
        match addresses {
            Ok(values) if values.is_empty() => writeln!(text, "  Address unavailable")?,
            Ok(values) => {
                for address in values {
                    writeln!(text, "  {address}")?;
                }
            }
            Err(error) => writeln!(text, "  Address unavailable: {error:#}")?,
        }
    }
    Ok(text)
}
