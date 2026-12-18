use std::{collections::BTreeSet, fmt::Write as _};

use futures_util::{StreamExt, stream};

use super::*;

const MAX_HEADS: usize = 64;
const MAX_SAMPLE: usize = 10;

pub fn sample<'a>(collection: &str, input: &'a str) -> Result<Vec<&'a str>> {
    ensure!(identifier(collection), "Invalid GraphQL collection name");
    let mut ids = Vec::new();
    for id in input.split(',').map(str::trim) {
        ensure!(
            ids.len() < MAX_SAMPLE,
            "Choose at most {MAX_SAMPLE} document IDs"
        );
        ensure!(document_id(id), "Enter document IDs separated by commas");
        ensure!(!ids.contains(&id), "Duplicate document ID");
        ids.push(id);
    }
    Ok(ids)
}

struct Reading {
    collection_id: String,
    documents: Vec<Result<BTreeSet<String>, String>>,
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
pub(super) fn take_cid(value: &mut Value) -> Option<String> {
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

pub(super) fn heads(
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

// Depth one starts at every live tip without walking parents. _C is
// the document composite, not a field tip. Never compare a cropped set.
pub(super) fn head_query(collection: &str, id: &str) -> String {
    format!(
        "query {{ {collection}(docID: \"{id}\", limit: 2) {{ _docID }} \
         _commits(docID: \"{id}\", depth: 1, filter: {{fieldName: {{_eq: \"_C\"}}}}, limit: {}) \
         {{ cid docID collectionID fieldName }} }}",
        MAX_HEADS + 1
    )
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
    queries: &[(&str, String)],
) -> Result<Reading> {
    let (api, mut definition) = schema(client, node, collection).await?;
    ensure!(definition["Name"] == collection, "Collection name mismatch");
    let collection_id =
        take_cid(&mut definition["CollectionID"]).context("Missing or invalid collection ID")?;
    let mut documents = Vec::with_capacity(queries.len());
    for (id, query) in queries {
        let result = execute(client, node, api, query)
            .await
            .and_then(|response| heads(response, collection, id, &collection_id));
        documents.push(result.map_err(reason));
    }
    Ok(Reading {
        collection_id,
        documents,
        did: identity(client, node)
            .await
            .context("Node identity unavailable")
            .map_err(reason),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Match,
    Different,
    Unknown(&'static str),
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Match => "Converged: all observed document heads match",
            Self::Different => "Diverged: document head sets differ",
            Self::Unknown(reason) => reason,
        }
    }
}

fn conclusion(rows: &[Observation<'_>], index: usize) -> Option<Outcome> {
    let ((node, first), rest) = rows.split_first()?;
    let first = first.as_ref().ok()?;
    let did = first.did.as_ref().ok()?;
    let first_heads = first.documents[index].as_ref().ok()?;
    let mut distinct = false;
    let mut same = true;
    for (other, reading) in rest {
        let reading = reading.as_ref().ok()?;
        let other_did = reading.did.as_ref().ok()?;
        if reading.collection_id != first.collection_id {
            return Some(Outcome::Unknown("Inconclusive: different collection IDs"));
        }
        distinct |= node.url != other.url && did != other_did;
        same &= first_heads == reading.documents[index].as_ref().ok()?;
    }
    Some(if !distinct {
        Outcome::Unknown("Inconclusive: need two distinct endpoints and node DIDs")
    } else if same {
        Outcome::Match
    } else {
        Outcome::Different
    })
}

fn report(rows: &[Observation<'_>], collection: &str, ids: &[&str]) -> Result<String> {
    let mut text = String::new();
    let mut matched = 0;
    let mut different = 0;
    for (index, id) in ids.iter().enumerate() {
        let outcome = conclusion(rows, index)
            .unwrap_or(Outcome::Unknown("Inconclusive: evidence unavailable"));
        matched += usize::from(outcome == Outcome::Match);
        different += usize::from(outcome == Outcome::Different);
        writeln!(text, "{}\n{collection} / {id}", outcome.label())?;
    }
    if ids.len() > 1 {
        let n = ids.len();
        let unknown = n - matched - different;
        text.insert_str(0, &format!(
            "{collection} · sample only · {} profiles\n{matched}/{n} matched · {different} diverged\n{unknown} inconclusive\n\n",
            rows.len()
        ));
    }
    for (node, result) in rows {
        writeln!(text, "\n{} ({})", node.name, node.url)?;
        let error = match result {
            Ok(reading) => {
                writeln!(text, "  CollectionID: {}", reading.collection_id)?;
                for (id, result) in ids.iter().zip(&reading.documents) {
                    if ids.len() > 1 {
                        writeln!(text, "  ID: {id}")?;
                    }
                    match result {
                        Ok(heads) => {
                            for cid in heads {
                                writeln!(text, "  Head: {cid}")?;
                            }
                        }
                        Err(error) => writeln!(text, "  Unavailable: {error}")?,
                    }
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

// A scenario checkpoint requires one complete head per fixture on every
// distinct process. Never infer agreement from the rendered comparison text.
pub(crate) async fn single_tips(
    client: &Client,
    nodes: &[Node],
    collection: &str,
    ids: &[String],
) -> Result<Vec<Vec<String>>> {
    ensure!(
        identifier(collection)
            && (1..=MAX_SAMPLE).contains(&ids.len())
            && ids.iter().all(|id| document_id(id)),
        "Invalid scenario sample"
    );
    let queries = ids
        .iter()
        .map(|id| (id.as_str(), head_query(collection, id)))
        .collect::<Vec<_>>();
    let mut rows = stream::iter(0..nodes.len())
        .map(|index| observe(client, &nodes[index], collection, &queries))
        .buffered(4);
    let mut identities = BTreeSet::new();
    let mut schema = None;
    let mut tips = Vec::with_capacity(nodes.len());
    while let Some(row) = rows.next().await {
        let row = row?;
        ensure!(
            identities.insert(row.did.map_err(anyhow::Error::msg)?),
            "Duplicate node identity"
        );
        if let Some(id) = &schema {
            ensure!(id == &row.collection_id, "Different collection IDs");
        } else {
            schema = Some(row.collection_id);
        }
        let mut found = Vec::with_capacity(ids.len());
        for heads in row.documents {
            let mut heads = heads.map_err(anyhow::Error::msg)?;
            ensure!(heads.len() == 1, "Expected a single fixture head");
            found.push(heads.pop_first().unwrap());
        }
        tips.push(found);
    }
    Ok(tips)
}

pub async fn compare(
    client: &Client,
    nodes: &[Node],
    collection: &str,
    input: &str,
) -> Result<String> {
    let ids = sample(collection, input)?;
    let queries = ids
        .iter()
        .map(|&id| (id, head_query(collection, id)))
        .collect::<Vec<_>>();
    let queries = queries.as_slice();
    let rows = stream::iter(0..nodes.len())
        .map(|index| async move {
            let node = &nodes[index];
            let result = observe(client, node, collection, queries).await;
            (node, result.map_err(reason))
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await;
    report(&rows, collection, &ids)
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
            documents: vec![Ok(heads(response(cids), "Book", "id", COLLECTION).unwrap())],
            did: Ok(did.into()),
        };
        let compare = |peer, result| {
            let rows = [(&alpha, Ok(read("did:key:a", &[B, A]))), (peer, result)];
            report(&rows, "Book", &["id"]).unwrap()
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

        let mut a = read("did:key:a", &[A]);
        let mut b = read("did:key:b", &[A]);
        a.documents
            .extend([Ok([A.into()].into()), Ok([B.into()].into())]);
        b.documents
            .extend([Ok([B.into()].into()), Err("missing".into())]);
        let ids = sample("Book", "id, edited, hidden").unwrap();
        let text = report(&[(&alpha, Ok(a)), (&beta, Ok(b))], "Book", &ids).unwrap();
        assert!(text.contains("1/3 matched · 1 diverged\n1 inconclusive"));
        assert!(text.contains("Inconclusive: evidence unavailable\nBook / hidden"));
        assert!(text.contains("ID: hidden\n  Unavailable: missing"));
    }

    #[test]
    fn rejects_ambiguous_or_oversized_samples_before_contacting_nodes() {
        for input in ["", "id, id", "id,", "a b", "1,2,3,4,5,6,7,8,9,10,11"] {
            assert!(sample("Book", input).is_err(), "{input}");
        }
        assert_eq!(
            sample("Book", "1,2,3,4,5,6,7,8,9,10").unwrap().last(),
            Some(&"10")
        );
    }
}
