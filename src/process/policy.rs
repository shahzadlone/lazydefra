use std::collections::HashSet;
use std::fmt;

use anyhow::anyhow;
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor, value::MapAccessDeserializer};

use super::*;
use crate::api::{document_id, identifier};

const UNKNOWN: &str =
    "ACP write outcome unknown. Check the node and permissions before repeating it.";

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Policy,
    Grant,
    Revoke,
}

pub struct Change(Draft);

enum Draft {
    Policy(String),
    Relationship {
        grant: bool,
        collection: String,
        doc: String,
        relation: String,
        actor: String,
    },
}

impl Change {
    pub fn parse(kind: Kind, input: &str) -> Result<Self> {
        ensure!(input.len() <= 16 * 1024, "ACP input exceeds 16 KiB");
        let draft = match kind {
            Kind::Policy => {
                validate_policy(input)?;
                Draft::Policy(input.trim().into())
            }
            Kind::Grant | Kind::Revoke => {
                let mut words = input.split_whitespace();
                let [
                    Some(collection),
                    Some(doc),
                    Some(relation),
                    Some(actor),
                    None,
                ] = std::array::from_fn(|_| words.next())
                else {
                    bail!("Enter: Collection DOC_ID relation public_actor_DID");
                };
                ensure!(
                    name(collection) && name(relation),
                    "Invalid collection or relation name"
                );
                ensure!(
                    document_id(doc)
                        && doc.len() <= 256
                        && operations::validate_identity(doc).is_ok(),
                    "Invalid document ID"
                );
                ensure!(
                    public_actor(actor),
                    "Enter the recipient's public DID, not an alias or private key"
                );
                Draft::Relationship {
                    grant: kind == Kind::Grant,
                    collection: collection.into(),
                    doc: doc.into(),
                    relation: relation.into(),
                    actor: actor.into(),
                }
            }
        };
        Ok(Self(draft))
    }

    pub fn preview(&self) -> String {
        match &self.0 {
            Draft::Policy(json) => format!(
                "Add document policy · creates a new policy, does not replace or rebind\n\n{json}"
            ),
            Draft::Relationship {
                grant,
                collection,
                doc,
                relation,
                actor,
            } => {
                let action = if *grant { "Add" } else { "Delete" };
                format!(
                    "{action} document relationship\nCollection: {collection}\nDocument: {doc}\nRelation: {relation}\nTarget actor: {actor}"
                )
            }
        }
    }

    pub async fn apply(self, binary: &str, node: &Node, alias: &str) -> Result<String> {
        let mut args = scoped_args(node, Some(alias), &[])?;
        args.extend(["acp", "document"].map(String::from));
        let kind = match self.0 {
            Draft::Policy(json) => {
                args.extend(["policy".into(), "add".into(), json]);
                Kind::Policy
            }
            Draft::Relationship {
                grant,
                collection,
                doc,
                relation,
                actor,
            } => {
                let (action, kind) = if grant {
                    ("add", Kind::Grant)
                } else {
                    ("delete", Kind::Revoke)
                };
                args.extend([
                    "relationship".into(),
                    action.into(),
                    "--collection".into(),
                    collection,
                    "--docID".into(),
                    doc,
                    "--relation".into(),
                    relation,
                    "--actor".into(),
                    actor,
                ]);
                kind
            }
        };
        let (status, out, err) = output(binary, &args).await.map_err(|_| anyhow!(UNKNOWN))?;
        ensure!(
            out.len() <= OUTPUT_LIMIT && err.len() <= OUTPUT_LIMIT,
            UNKNOWN
        );
        if !status.success() {
            for line in std::str::from_utf8(&err).unwrap_or_default().lines() {
                if line.starts_with("Error: keyring error:") {
                    bail!("Cannot use the selected keyring alias");
                }
                if let Some(reason) = line.strip_prefix("Error: server returned error: ")
                    && (reason.starts_with("HTTP 401 ")
                        || reason.starts_with("HTTP 403 ")
                        || reason.contains("UNAUTHORIZED: not document owner,"))
                {
                    bail!("ACP write denied. Check the acting identity and permissions.");
                }
            }
            bail!(UNKNOWN);
        }
        receipt(kind, &out)
    }
}

fn receipt(kind: Kind, out: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    enum Receipt {
        #[serde(rename = "PolicyID")]
        PolicyId(String),
        ExistedAlready(bool),
        RecordFound(bool),
    }
    use Receipt::*;
    match (kind, serde_json::from_slice(out).ok()) {
        (Kind::Policy, Some(PolicyId(id)))
            if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Ok(format!("PolicyID: {id}"))
        }
        (Kind::Grant, Some(ExistedAlready(true))) => Ok("Relationship already present".into()),
        (Kind::Grant, Some(ExistedAlready(false))) => Ok("Relationship added".into()),
        // v0.20.0 reports whether the requested *absence* already held.
        (Kind::Revoke, Some(ExistedAlready(false) | RecordFound(true))) => {
            Ok("Relationship removed".into())
        }
        (Kind::Revoke, Some(ExistedAlready(true) | RecordFound(false))) => {
            Ok("Relationship already absent".into())
        }
        _ => bail!(UNKNOWN),
    }
}

fn public_actor(actor: &str) -> bool {
    // Newer servers also recognize the lowercase public provider digest.
    if let Some(hash) = actor.strip_prefix("did:opk:") {
        return hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    }
    actor.strip_prefix("did:key:z").is_some_and(|key| {
        (40..=4096).contains(&key.len())
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() && !matches!(b, b'0' | b'O' | b'I' | b'l'))
            && operations::validate_identity(key).is_ok()
    })
}

fn name(s: &str) -> bool {
    s.len() <= 128 && identifier(s) && operations::validate_identity(s).is_ok()
}

// A struct's derived Deserialize also accepts positional arrays. Require maps
// throughout; derive then rejects duplicate and unknown fields, even nested.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Map<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Map<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Map(std::marker::PhantomData))
    }
}

// An omitted section uses the server default. Explicit null isn't a section.
fn optional_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Object<T>>, D::Error> {
    Object::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    spec: String,
    #[serde(default, deserialize_with = "optional_object")]
    actor: Option<Object<Actor>>,
    resources: Vec<Object<Resource>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    relations: Vec<Object<Relation>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    relations: Vec<Object<Relation>>,
    #[serde(default)]
    permissions: Vec<Object<Permission>>,
    #[serde(default, deserialize_with = "optional_object")]
    collection: Option<Object<Collection>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Collection {
    create: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Relation {
    name: String,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    manages: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Permission {
    name: String,
    #[serde(default)]
    doc: String,
    #[serde(default)]
    expr: String,
}

fn public_text(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" _.,-()".contains(&b))
        && !s.starts_with('-')
        && !s.contains("--")
        && !s.contains("..")
        && s.split_ascii_whitespace().all(|word| {
            word.len() < 64
                && !["bearer", "password", "secret", "token", "private"]
                    .iter()
                    .any(|w| word.eq_ignore_ascii_case(w))
        })
}

fn expression(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" _()+&->".contains(&b))
        && !s.contains("--")
        && s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .all(name)
}

fn rules(relations: &[Object<Relation>], permissions: &[Object<Permission>]) -> Result<()> {
    let mut names = HashSet::new();
    for Object(r) in relations {
        ensure!(
            name(&r.name)
                && names.insert(&r.name)
                && public_text(&r.doc)
                && r.manages.iter().all(|n| name(n))
                && r.types.iter().all(|t| {
                    t == "actor:individual"
                        || t.split_once("->")
                            .map_or_else(|| name(t), |(a, b)| name(a) && name(b))
                }),
            "Invalid or duplicate policy relation"
        );
    }
    for Object(p) in permissions {
        ensure!(
            name(&p.name) && names.insert(&p.name) && public_text(&p.doc) && expression(&p.expr),
            "Invalid or duplicate policy permission"
        );
    }
    Ok(())
}

fn validate_policy(input: &str) -> Result<()> {
    let Object(policy): Object<Policy> = serde_json::from_str(input).map_err(|e| {
        anyhow!(
            "Invalid policy JSON at line {}, column {}. Use unique document ACP fields only.",
            e.line(),
            e.column()
        )
    })?;
    ensure!(
        !policy.name.trim().is_empty()
            && policy.name.len() <= 256
            && public_text(&policy.name)
            && public_text(&policy.description)
            && (policy.spec.is_empty()
                || policy.spec.eq_ignore_ascii_case("none")
                || policy.spec.eq_ignore_ascii_case("defra")),
        "Invalid policy name, description or specification"
    );
    if let Some(Object(actor)) = policy.actor {
        rules(&actor.relations, &[])?;
    }
    ensure!(
        !policy.resources.is_empty(),
        "Include at least one document resource"
    );
    let mut names = HashSet::new();
    for Object(r) in &policy.resources {
        ensure!(
            name(&r.name)
                && r.name != "actor"
                && names.insert(&r.name)
                && public_text(&r.description),
            "Invalid or duplicate policy resource"
        );
        if let Some(Object(collection)) = &r.collection {
            ensure!(
                collection.create == "*"
                    || !collection.create.trim().is_empty() && expression(&collection.create),
                "Invalid collection create expression"
            );
        }
        rules(&r.relations, &r.permissions)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ambiguous_or_sensitive_policy_drafts_without_echoing() {
        for input in [
            "--file p.json",
            r#"{"name":"a","resources":[]}"#,
            r#"{"name":"a","name":"b","resources":[{"name":"c"}]}"#,
            r#"{"name":"a","resources":[{"name":"c","\u006eame":"d"}]}"#,
            r#"{"name":"a","resources":[{"name":"c"},{"name":"c"}]}"#,
            r#"{"name":"a","resources":[{"name":"c","relations":[{"name":"reader"}],"permissions":[{"name":"reader"}]}]}"#,
            r#"{"name":"a","resources":[["c","",[],[]]]}"#,
            r#"{"name":"a","resources":[{"name":"c","collection":null}]}"#,
            r#"{"name":"a","resources":[{"name":"c","token":"do-not-display"}]}"#,
            r#"{"name":"a","resources":[{"name":"c","description":"Bearer do-not-display"}]}"#,
        ] {
            let error = Change::parse(Kind::Policy, input).err().unwrap();
            assert!(!format!("{error:#}").contains("do-not-display"));
        }
    }

    #[test]
    fn relationship_review_requires_one_public_recipient() {
        let did = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
        let row = format!("Users bae-1 reader {did}");
        let preview = Change::parse(Kind::Revoke, &row).unwrap().preview();
        assert!(preview.contains("Delete") && preview.contains(did));
        for bad in [
            row.replace("Users", "--url"),
            row.replace("bae-1", "../a"),
            row.replace("bae-1", "--identity"),
            row.replace("reader", "--actor"),
            row.replace(did, "*"),
            row.replace(did, "recipient"),
            row.replace(did, &"b".repeat(64)),
            row.replace("reader", &"b".repeat(64)),
            format!("{row} --file"),
        ] {
            assert!(Change::parse(Kind::Grant, &bad).is_err());
        }
    }

    #[test]
    fn delete_receipts_do_not_reverse_release_semantics() {
        for (old, new, result) in [
            (
                br#"{"ExistedAlready":false}"#.as_slice(),
                br#"{"RecordFound":true}"#.as_slice(),
                "Relationship removed",
            ),
            (
                br#"{"ExistedAlready":true}"#.as_slice(),
                br#"{"RecordFound":false}"#.as_slice(),
                "Relationship already absent",
            ),
        ] {
            assert_eq!(receipt(Kind::Revoke, old).unwrap(), result);
            assert_eq!(receipt(Kind::Revoke, new).unwrap(), result);
            assert!(receipt(Kind::Grant, new).is_err());
        }
    }

    #[test]
    fn never_claims_success_from_ambiguous_or_sensitive_output() {
        for out in [
            r#"{"ExistedAlready":false,"error":"do-not-display"}"#,
            r#"{"ExistedAlready":true,"ExistedAlready":false}"#,
            r#"{"PolicyID":"do-not-display"}"#,
            "null",
        ] {
            for kind in [Kind::Policy, Kind::Grant, Kind::Revoke] {
                let error = receipt(kind, out.as_bytes()).unwrap_err();
                assert!(error.to_string().contains("unknown"));
                assert!(!format!("{error:#}").contains("do-not-display"));
            }
        }
    }
}
