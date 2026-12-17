use std::{collections::BTreeSet, fmt::Write as _};

use futures_util::{StreamExt, stream};

use super::*;

const MAX_HEADS: usize = 64;

struct Reading {
    collection_id: String,
    heads: BTreeSet<String>,
    did: Result<String, String>,
}

type Observation<'a> = (&'a Node, Result<Reading, String>);

// Do not retain a whole failed response for every profile in the workspace.
fn reason(error: anyhow::Error) -> String {
    format!("{error:#}")
        .chars()
        .take(240)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

// DefraDB blocks use CIDv1, DAG-CBOR and SHA2-256. The header occupies
// six base32 digits and two bits; the last digit has two zero padding bits.
fn take_cid(value: &mut Value) -> Option<String> {
    let Value::String(cid) = value.take() else {
        return None;
    };
    let bytes = cid.as_bytes();
    (bytes.len() == 59
        && cid.starts_with("bafyrei")
        && matches!(bytes[7], b'a'..=b'h')
        && bytes[8..58]
            .iter()
            .all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
        && b"aeimquy4".contains(&bytes[58]))
    .then_some(cid)
}

fn heads(
    response: Value,
    collection: &str,
    id: &str,
    collection_id: &str,
) -> Result<BTreeSet<String>> {
    let warnings = &response["extensions"]["warnings"];
    ensure!(
        warnings.is_null() || warnings.as_array().is_some_and(Vec::is_empty),
        "GraphQL warnings: {warnings}"
    );
    let mut data = query_data(response)?;
    // A deleted document can still have a composite commit.
    let docs = data[collection]
        .as_array()
        .context("Missing document result")?;
    ensure!(!docs.is_empty(), "Document missing or not visible");
    ensure!(
        docs.len() == 1 && docs[0]["_docID"] == id,
        "Expected exactly the selected document"
    );
    let rows = data["_commits"].as_array_mut().context("Missing commits")?;
    ensure!(!rows.is_empty(), "No document heads returned");
    ensure!(
        rows.len() <= MAX_HEADS,
        "More than {MAX_HEADS} heads; incomplete result"
    );
    let mut cids = BTreeSet::new();
    for row in rows {
        ensure!(
            row["docID"] == id && row["collectionID"] == collection_id && row["fieldName"] == "_C",
            "Head does not match the selected document and collection"
        );
        let cid = take_cid(&mut row["cid"]).context("Missing or invalid head CID")?;
        ensure!(cids.insert(cid), "Duplicate head CID");
    }
    Ok(cids)
}

async fn identity(client: &Client, node: &Node) -> Result<String> {
    let (_, mut value) = get(client, node, "node/identity").await?;
    let Some(Value::String(did)) = value.get_mut("DID").map(Value::take) else {
        bail!("Missing node DID");
    };
    ensure!(
        did.len() <= 4096
            && did.bytes().all(|b| b.is_ascii_graphic())
            && did
                .strip_prefix("did:")
                .and_then(|s| s.split_once(':'))
                .is_some_and(|(method, key)| !method.is_empty() && !key.is_empty()),
        "Invalid node DID"
    );
    Ok(did)
}

async fn observe(
    client: &Client,
    node: &Node,
    collection: &str,
    id: &str,
    query: &str,
) -> Result<Reading> {
    let (api, mut definition) = schema(client, node, collection).await?;
    ensure!(definition["Name"] == collection, "Collection name mismatch");
    let collection_id =
        take_cid(&mut definition["CollectionID"]).context("Missing or invalid collection ID")?;
    let response = execute(client, node, api, query).await?;
    let heads = heads(response, collection, id, &collection_id)?;
    Ok(Reading {
        collection_id,
        heads,
        did: identity(client, node)
            .await
            .context("Node identity unavailable")
            .map_err(reason),
    })
}

fn conclusion(rows: &[Observation<'_>]) -> Option<&'static str> {
    let ((node, first), rest) = rows.split_first()?;
    let first = first.as_ref().ok()?;
    let did = first.did.as_ref().ok()?;
    let mut distinct = false;
    let mut same = true;
    for (other, reading) in rest {
        let reading = reading.as_ref().ok()?;
        let other_did = reading.did.as_ref().ok()?;
        if reading.collection_id != first.collection_id {
            return Some("Inconclusive: different collection IDs");
        }
        distinct |= node.url != other.url && did != other_did;
        same &= first.heads == reading.heads;
    }
    Some(if !distinct {
        "Inconclusive: need two distinct endpoints and node DIDs"
    } else if same {
        "Converged: all observed document heads match"
    } else {
        "Diverged: document head sets differ"
    })
}

fn report(rows: &[Observation<'_>], collection: &str, id: &str) -> Result<String> {
    let status = conclusion(rows).unwrap_or("Inconclusive: evidence unavailable");
    let mut text = format!("{status}\n{collection} / {id}\n");
    for (node, result) in rows {
        writeln!(text, "\n{} ({})", node.name, node.url)?;
        let error = match result {
            Ok(reading) => {
                writeln!(text, "  CollectionID: {}", reading.collection_id)?;
                for cid in &reading.heads {
                    writeln!(text, "  Head: {cid}")?;
                }
                match &reading.did {
                    Ok(did) => {
                        writeln!(text, "  DID: {did}")?;
                        continue;
                    }
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        writeln!(text, "  Unavailable: {error}")?;
    }
    Ok(text)
}

pub async fn compare(
    client: &Client,
    nodes: &[Node],
    collection: &str,
    id: &str,
) -> Result<String> {
    ensure!(identifier(collection), "Invalid GraphQL collection name");
    ensure!(document_id(id), "Invalid document ID");
    // Depth one starts at every live tip without walking parents. _C is
    // the document composite, not a field tip. Never compare a cropped set.
    let query = format!(
        "query {{ {collection}(docID: \"{id}\", limit: 2) {{ _docID }} \
         _commits(docID: \"{id}\", depth: 1, filter: {{fieldName: {{_eq: \"_C\"}}}}, limit: {}) \
         {{ cid docID collectionID fieldName }} }}",
        MAX_HEADS + 1
    );
    let query = query.as_str();
    let rows = stream::iter(0..nodes.len())
        .map(|index| async move {
            let node = &nodes[index];
            let result = observe(client, node, collection, id, query).await;
            (node, result.map_err(reason))
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    report(&rows, collection, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const COLLECTION: &str = "bafyreictudcgnnw7yqrjq4ghdzt5imrem4tzo25fvgvn5pqkicso4xaj5q";
    const A: &str = "bafyreifnxt2besp6bnpc7id72gyroxgpejsogwsaj23yl254uqntwecjoa";
    const B: &str = "bafyreibo43ubzsgo32uhverxsmemmarnsbs3a3fzpnca3twjewmmbaw5vu";

    fn response(cids: &[&str]) -> Value {
        let commits: Vec<_> = cids
            .iter()
            .map(
                |cid| json!({"docID":"id", "fieldName":"_C", "collectionID":COLLECTION, "cid":cid}),
            )
            .collect();
        json!({"data":{"Book":[{"_docID":"id"}], "_commits":commits}})
    }

    #[test]
    fn partial_or_misdirected_evidence_is_not_a_head_set() {
        let parse = |value| heads(value, "Book", "id", COLLECTION);
        for bad in [&[][..], &[A, A], &[A, "not-a-cid"]] {
            assert!(parse(response(bad)).is_err());
        }
        let overflow = parse(response(&[A; MAX_HEADS + 1])).unwrap_err();
        assert!(overflow.to_string().contains("incomplete"));
        for (path, value) in [
            ("/data/Book", json!([])),
            ("/data/Book/0/_docID", json!("other")),
            ("/data/_commits/1/collectionID", json!(A)),
            ("/data/_commits/1/docID", json!("other")),
            ("/data/_commits/1/fieldName", json!("title")),
            ("/data/_commits/1/cid", Value::Null),
        ] {
            let mut partial = response(&[A, B]);
            *partial.pointer_mut(path).unwrap() = value;
            assert!(parse(partial).is_err(), "{path}");
        }
        let mut partial = response(&[A]);
        partial["errors"] = json!([{"message":"denied"}]);
        assert!(parse(partial).is_err());
    }

    #[test]
    fn compares_sets_only_across_distinct_fully_observed_nodes() {
        let node = |name: &str, port| Node {
            name: name.into(),
            url: format!("http://127.0.0.1:{port}"),
            readonly: true,
            rootdir: None,
            start_args: vec![],
        };
        let alpha = node("alpha", 9181);
        let beta = node("beta", 9182);
        let read = |did: &str, cids: &[&str]| Reading {
            collection_id: COLLECTION.into(),
            heads: heads(response(cids), "Book", "id", COLLECTION).unwrap(),
            did: Ok(did.into()),
        };
        let compare = |peer, result| {
            let rows = [(&alpha, Ok(read("did:key:a", &[B, A]))), (peer, result)];
            report(&rows, "Book", "id").unwrap()
        };
        let same = || read("did:key:b", &[A, B]);
        let text = compare(&beta, Ok(same()));
        assert!(text.starts_with("Converged:"));
        assert!(text.find("alpha (").unwrap() < text.find("beta (").unwrap());
        for cid in [A, B] {
            assert_eq!(text.matches(&format!("Head: {cid}")).count(), 2);
        }
        assert!(compare(&beta, Ok(read("did:key:b", &[A]))).starts_with("Diverged:"));
        assert!(compare(&alpha, Ok(same())).starts_with("Inconclusive:"));
        assert!(compare(&beta, Ok(read("did:key:a", &[A, B]))).starts_with("Inconclusive:"));
        let mut other = same();
        other.collection_id = A.into();
        assert!(compare(&beta, Ok(other)).starts_with("Inconclusive:"));
        let mut anonymous = same();
        anonymous.did = Err("Missing node DID".into());
        let text = compare(&beta, Ok(anonymous));
        assert!(text.starts_with("Inconclusive:"));
        assert!(text.contains("Unavailable: Missing node DID"));
        let text = compare(&beta, Err("offline".into()));
        assert!(text.starts_with("Inconclusive:"));
        assert!(text.contains("Unavailable: offline"));
    }
}
