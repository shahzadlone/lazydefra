use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ciborium::Value as Cbor;
use data_encoding::BASE32_NOPAD_NOCASE;
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use std::collections::HashSet;
use tokio::time::{Instant, timeout_at};

pub(super) struct Proof {
    pub(super) verified: bool,
    pub(super) text: String,
}

#[derive(Debug)]
enum Problem {
    Mismatch(&'static str),
    Unverified(&'static str),
    Http(StatusCode),
}
use Problem::{Mismatch, Unverified};

#[derive(Deserialize)]
struct Signed<'a> {
    cid: &'a str,
    block: &'a str,
    signature: &'a str,
}

#[derive(Deserialize)]
struct Block {
    delta: Delta,
    #[serde(default)]
    heads: Vec<Cbor>,
    #[serde(default)]
    links: Vec<NamedLink>,
    signature: Cbor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta {
    composite: Composite,
}

#[derive(Deserialize)]
struct Composite {
    #[serde(rename = "collectionVersionID")]
    version: String,
    priority: u64,
}

#[derive(Deserialize)]
struct NamedLink {
    name: String,
    link: Cbor,
}

#[derive(Deserialize)]
struct Signature {
    header: Header,
    value: Cbor,
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    algorithm: String,
    identity: Cbor,
}

fn decode_cbor<T: serde::de::DeserializeOwned>(mut bytes: &[u8]) -> Result<T, Problem> {
    let value = ciborium::de::from_reader_with_recursion_limit(&mut bytes, 8)
        .map_err(|_| Unverified("missing or unsupported DAG-CBOR data"))?;
    if !bytes.is_empty() {
        return Err(Unverified("trailing bytes after DAG-CBOR data"));
    }
    Ok(value)
}

// CIDv1, DAG-CBOR, SHA2-256, 32-byte digest. Hash the original bytes, not a
// round trip through a decoder or the unsigned payload used by a signer.
type Cid = [u8; 36];

fn content_id(bytes: &[u8]) -> Cid {
    let mut cid = [0; 36];
    cid[..4].copy_from_slice(&[1, 0x71, 0x12, 32]);
    cid[4..].copy_from_slice(digest(&SHA256, bytes).as_ref());
    cid
}

// History has already checked the multibase prefix, width and alphabet.
fn binary(cid: &str) -> Result<Cid, Problem> {
    let mut raw = [0; 36];
    BASE32_NOPAD_NOCASE
        .decode_mut(&cid.as_bytes()[1..], &mut raw)
        .map_err(|_| Unverified("unsupported CID encoding"))?;
    Ok(raw)
}

fn link(value: &Cbor) -> Result<Cid, Problem> {
    let Some((42, Cbor::Bytes(bytes))) = value.as_tag() else {
        return Err(Unverified("expected a tag 42 CID link"));
    };
    bytes
        .as_slice()
        .strip_prefix(&[0])
        .and_then(|raw| raw.try_into().ok())
        .ok_or(Unverified("unsupported binary CID link"))
}

fn verify(commit: &Commit, response: &[u8]) -> Result<(), Problem> {
    let signed: Signed<'_> = serde_json::from_slice(response)
        .map_err(|_| Unverified("missing or unsupported signed block response"))?;
    if signed.cid != commit.cid {
        return Err(Mismatch("response CID differs from requested CID"));
    }
    let bytes = STANDARD
        .decode(signed.block)
        .map_err(|_| Unverified("invalid block encoding"))?;
    if content_id(&bytes) != binary(&commit.cid)? {
        return Err(Mismatch("block SHA-256 does not match its CID"));
    }
    let block: Block = decode_cbor(&bytes)?;
    let delta = block.delta.composite;
    if delta.version != commit.version || delta.priority != commit.height {
        return Err(Mismatch(
            "collection version or height differs from history",
        ));
    }

    // Consume each expected link exactly once. Array order is not evidence,
    // and two copies of one valid link must not stand in for a missing one.
    let mut parents = commit
        .parents
        .iter()
        .map(|s| binary(s))
        .collect::<Result<HashSet<_>, _>>()?;
    for head in &block.heads {
        if !parents.remove(&link(head)?) {
            return Err(Mismatch("unexpected or repeated parent link"));
        }
    }
    if !parents.is_empty() {
        return Err(Mismatch("missing parent link"));
    }
    let mut fields = HashSet::with_capacity(commit.fields.len());
    for field in &commit.fields {
        fields.insert((field.name.as_str(), binary(&field.cid)?));
    }
    for field in &block.links {
        if !fields.remove(&(field.name.as_str(), link(&field.link)?)) {
            return Err(Mismatch("unexpected or repeated named field link"));
        }
    }
    if !fields.is_empty() {
        return Err(Mismatch("missing named field link"));
    }

    let signature = STANDARD
        .decode(signed.signature)
        .map_err(|_| Unverified("invalid signature encoding"))?;
    if link(&block.signature)? != content_id(&signature) {
        return Err(Mismatch(
            "detached signature SHA-256 does not match its link",
        ));
    }
    let signature: Signature = decode_cbor(&signature)?;
    if signature.header.algorithm.is_empty()
        || signature
            .header
            .identity
            .as_bytes()
            .is_none_or(Vec::is_empty)
        || signature.value.as_bytes().is_none_or(Vec::is_empty)
    {
        return Err(Unverified("incomplete detached signature"));
    }
    Ok(())
}

async fn check(
    client: &Client,
    node: &Node,
    commit: &Commit,
    remaining: &mut usize,
) -> Result<(), Problem> {
    let response = client
        .get(format!("{}/api/v1/block/signed", node.url))
        .query(&[("cid", &commit.cid)])
        .send()
        .await
        .map_err(|_| Unverified("signed block request failed"))?;
    if !response.status().is_success() {
        return Err(Problem::Http(response.status()));
    }
    let mut limit = (*remaining).min(128 * 1024);
    let bytes = body(response, &mut limit)
        .await
        .map_err(|_| Unverified("incomplete or oversized signed block response"))?;
    *remaining -= bytes.len();
    verify(commit, &bytes)
}

pub(super) async fn inspect(client: &Client, node: &Node, path: &[&Commit]) -> Result<Proof> {
    let selected = path.last().context("No path to the selected commit")?;
    let mut remaining = MAX_BODY;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut evidence = String::new();
    let mut verdict = Ok(());
    // The history window bounds the number of requests. Stop at the first
    // broken edge; an intact suffix alone cannot establish provenance.
    for (index, &commit) in path.iter().enumerate() {
        writeln!(evidence, "h{}  {}", commit.height, commit.cid)?;
        verdict = if index == 0 && !commit.head {
            Err(Unverified("path does not start at an observed head"))
        } else if index > 0 && !path[index - 1].parents.contains(&commit.cid) {
            Err(Mismatch("path skips a parent link"))
        } else {
            timeout_at(deadline, check(client, node, commit, &mut remaining))
                .await
                .unwrap_or(Err(Unverified("20-second inspection deadline reached")))
        };
        if verdict.is_err() {
            break;
        }
        writeln!(
            evidence,
            "  Matched {} parent and {} named field links",
            commit.parents.len(),
            commit.fields.len()
        )?;
    }
    let mut text = match verdict {
        Ok(()) => String::from("Verified Merkle path from observed head to selection\n"),
        Err(Mismatch(reason)) => format!("MISMATCH: {reason}\n"),
        Err(Unverified(reason)) => format!("Unverified: {reason}\n"),
        Err(Problem::Http(status)) => format!(
            "Unverified: signed block unavailable (HTTP {status}; may be unsigned or restricted)\n"
        ),
    };
    writeln!(text, "Selected CID: {}", selected.cid)?;
    text.push_str("Checks: SHA-256 block and signature CIDs, height, version and links.\n\
                   Not checked: signature validity, signer trust, field blocks or snapshot values.\n\n");
    text.push_str(&evidence);
    if verdict.is_ok() {
        writeln!(text, "\nSelected collection version: {}", selected.version)?;
        for parent in &selected.parents {
            writeln!(text, "  Parent  {parent}")?;
        }
        for field in &selected.fields {
            writeln!(text, "  {}  {}", field.name, field.cid)?;
        }
    }
    Ok(Proof {
        verified: verdict.is_ok(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ciborium::cbor;
    use serde_json::json;

    fn encoded(value: Cbor) -> Vec<u8> {
        let mut bytes = Vec::new();
        ciborium::into_writer(&value, &mut bytes).unwrap();
        bytes
    }

    fn cid(bytes: &[u8]) -> String {
        format!(
            "b{}",
            BASE32_NOPAD_NOCASE
                .encode(&content_id(bytes))
                .to_ascii_lowercase()
        )
    }

    fn tagged(bytes: &[u8]) -> Cbor {
        let mut raw = vec![0];
        raw.extend(content_id(bytes));
        Cbor::Tag(42, Box::new(Cbor::Bytes(raw)))
    }

    fn merge() -> (Commit, Value) {
        let signature = encoded(
            cbor!({
                "value" => Cbor::Bytes(vec![1]),
                "header" => { "type" => "EdDSA", "identity" => Cbor::Bytes(vec![2]) }
            })
            .unwrap(),
        );
        let version = cid(b"version");
        let block = encoded(
            cbor!({
                "delta" => { "composite" => {
                    "status" => 1, "priority" => 3, "collectionVersionID" => version
                }},
                "heads" => [tagged(b"right"), tagged(b"left")],
                "links" => [{ "link" => tagged(b"field"), "name" => "title" }],
                "signature" => tagged(&signature)
            })
            .unwrap(),
        );
        let commit = Commit {
            cid: cid(&block),
            version,
            height: 3,
            head: true,
            parents: vec![cid(b"left"), cid(b"right")],
            fields: vec![Field {
                name: "title".into(),
                cid: cid(b"field"),
                height: 2,
            }],
        };
        let reply = json!({"cid":commit.cid, "block":STANDARD.encode(block), "signature":STANDARD.encode(signature)});
        (commit, reply)
    }

    #[test]
    fn proof_binds_both_merge_parents_and_field_names_but_not_link_order() {
        let (mut commit, reply) = merge();
        let response = serde_json::to_vec(&reply).unwrap();
        verify(&commit, &response).unwrap();
        commit.parents.pop();
        assert!(matches!(verify(&commit, &response), Err(Mismatch(_))));
        commit.parents.push(cid(b"right"));
        commit.fields[0].name = "author".into();
        assert!(matches!(verify(&commit, &response), Err(Mismatch(_))));
    }

    #[test]
    fn matching_response_cid_does_not_cover_substituted_bytes() {
        let (commit, reply) = merge();
        for key in ["block", "signature"] {
            let mut changed = reply.clone();
            let mut bytes = STANDARD.decode(reply[key].as_str().unwrap()).unwrap();
            *bytes.last_mut().unwrap() ^= 1;
            changed[key] = STANDARD.encode(bytes).into();
            assert!(matches!(
                verify(&commit, &serde_json::to_vec(&changed).unwrap()),
                Err(Mismatch(_))
            ));
        }
        assert!(matches!(verify(&commit, b"{}"), Err(Unverified(_))));
    }
}
