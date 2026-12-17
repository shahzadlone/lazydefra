use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use super::studio::{Catalog, Kind};
use super::*;

#[derive(Debug)]
pub(super) enum Change {
    Patch {
        operations: Vec<Value>,
        versions: BTreeMap<String, String>,
    },
    Index {
        collection: String,
        id: String,
        name: String,
        create: bool,
        description: Value,
    },
}

// DefraDB accepts either the scalar name or the numeric kind in a patch,
// but always returns a numeric kind in the collection definition.
fn addition(op: &Value) -> Option<(&str, &str, u64, &'static str)> {
    let collection = op["path"]
        .as_str()?
        .strip_prefix('/')?
        .strip_suffix("/Fields/-")?;
    let value = &op["value"];
    let name = value["Name"].as_str()?;
    if op["op"] != "add"
        || op.as_object()?.len() != 3
        || !identifier(collection)
        || !identifier(name)
        || name.starts_with('_')
        || value
            .as_object()?
            .keys()
            .any(|k| !matches!(k.as_str(), "Name" | "Kind" | "Typ"))
        || value.get("Typ").is_some_and(|typ| typ != 1)
    {
        return None;
    }
    let (kind, label) = [
        (2, "Boolean"),
        (4, "Int"),
        (6, "Float"),
        (8, "Float32"),
        (10, "DateTime"),
        (11, "String"),
        (13, "Blob"),
        (14, "JSON"),
    ]
    .into_iter()
    .find(|&(code, label)| value["Kind"] == code || value["Kind"] == label)?;
    Some((collection, name, kind, label))
}

fn patch(catalog: &Catalog, input: &str) -> Result<(String, Option<Change>)> {
    let operations: Vec<Value> = serde_json::from_str(input).context("Enter a JSON Patch array")?;
    ensure!(!operations.is_empty(), "Empty schema patch");
    let mut preview = String::new();
    let mut versions = BTreeMap::new();
    let mut added = BTreeSet::new();
    let mut supported = true;
    for op in &operations {
        let action = op["op"].as_str().context("Missing patch operation")?;
        let path = op["path"].as_str().context("Missing patch path")?;
        writeln!(preview, "{op}")?;
        let Some((collection, name, _, label)) = addition(op) else {
            let risk = match action {
                "remove" | "replace" | "move" => "Destructive or incompatible",
                _ => "Unsupported or incompatible",
            };
            writeln!(preview, "{risk}: {action:?} at {path:?}")?;
            supported = false;
            continue;
        };
        let Some(definition) = catalog.definitions.get(collection) else {
            writeln!(preview, "Unknown collection: {collection}")?;
            supported = false;
            continue;
        };
        let fields = definition["Fields"]
            .as_array()
            .context("Missing collection fields")?;
        if !added.insert((collection, name)) || fields.iter().any(|f| f["Name"] == name) {
            writeln!(preview, "Incompatible: duplicate field {collection}.{name}")?;
            supported = false;
            continue;
        }
        if !versions.contains_key(collection) {
            let version = definition["VersionID"]
                .as_str()
                .context("Missing schema version")?;
            versions.insert(collection.to_owned(), version.to_owned());
        }
        writeln!(
            preview,
            "+ {collection}.{name}: {label} (nullable, last-write-wins)"
        )?;
    }
    if !supported {
        preview.insert_str(
            0,
            "Preview only: apply requires new nullable scalar fields at /Collection/Fields/-.\n",
        );
        return Ok((preview, None));
    }
    Ok((
        preview,
        Some(Change::Patch {
            operations,
            versions,
        }),
    ))
}

// The release omits CollectionName. Both servers identify the collection in
// Execution and return the local index ID in Description, including on rebuild.
async fn index(
    client: &Client,
    url: &str,
    collection: &str,
    id: &str,
    name: &str,
) -> Result<Option<Value>> {
    let Value::Array(entries) = json(client.get(url).send().await?).await? else {
        bail!("Expected a list of indexes");
    };
    let mut matched = None;
    for mut entry in entries {
        let description = &entry["Description"];
        ensure!(
            entry.get("CollectionName").is_none_or(|n| n == collection)
                && entry["Execution"]["CollectionID"] == id
                && description["Name"].as_str().is_some_and(|s| !s.is_empty()),
            "Unexpected index listing for {collection}"
        );
        if description["Name"] == name {
            ensure!(
                matched.is_none() && description["ID"].is_u64() && description["Fields"].is_array(),
                "Missing or ambiguous index definition for {name}"
            );
            ensure!(
                entry["Execution"]["Status"] == 3,
                "Index {name} is not complete: {}",
                entry["Execution"]
            );
            matched = Some(entry["Description"].take());
        }
    }
    Ok(matched)
}

pub(super) async fn prepare(
    client: &Client,
    node: &Node,
    catalog: &Catalog,
    kind: Kind,
    input: &str,
) -> Result<(String, Option<Change>)> {
    let create = match kind {
        Kind::Patch => return patch(catalog, input),
        Kind::Index => true,
        Kind::Drop => false,
        _ => unreachable!(),
    };
    let mut parts = input.split_whitespace();
    let collection = parts.next().context("Enter a collection name")?;
    let name = parts.next().context("Enter an index name")?;
    let field = if create {
        Some(parts.next().context("Enter a field to index")?)
    } else {
        None
    };
    ensure!(
        parts.next().is_none() && identifier(collection) && identifier(name),
        "Invalid collection or index name, or extra arguments"
    );
    let definition = catalog
        .definitions
        .get(collection)
        .context("Unknown collection")?;
    let id = definition["CollectionID"]
        .as_str()
        .context("Missing collection ID")?;
    if let Some(field) = field {
        let fields = definition["Fields"]
            .as_array()
            .context("Missing collection fields")?;
        ensure!(
            identifier(field)
                && !field.starts_with('_')
                && fields
                    .iter()
                    .any(|f| f["Name"] == field && f["Kind"].is_u64()),
            "Unknown, reserved or unsupported field: {field:?}"
        );
    }
    let url = format!(
        "{}/api/{}/collections/{collection}/indexes",
        node.url, catalog.api
    );
    let current = index(client, &url, collection, id, name).await?;
    let (summary, description) = if let Some(field) = field {
        ensure!(current.is_none(), "Index {name} already exists");
        (
            format!("Create non-unique index {name} on {collection}.{field} (ascending)"),
            serde_json::json!({"Name":name,"Fields":[{"Name":field,"Descending":false}],"Unique":false}),
        )
    } else {
        (
            format!("Destructive: drop index {name} on {collection}"),
            current.context("Index not found")?,
        )
    };
    let preview = format!("{summary}\n{}", serde_json::to_string_pretty(&description)?);
    Ok((
        preview,
        Some(Change::Index {
            collection: collection.into(),
            id: id.into(),
            name: name.into(),
            create,
            description,
        }),
    ))
}

pub(super) async fn submit(request: reqwest::RequestBuilder) -> Result<()> {
    let response = request
        .send()
        .await
        .context("Write outcome unknown. Reload before retrying.")?;
    if !response.status().is_success() {
        json(response)
            .await
            .context("Write failed. Check the schema before retrying.")?;
    }
    // PATCH and DELETE return empty success bodies. Verify via independent GETs.
    Ok(())
}

const READBACK: &str = "Write accepted but readback failed. Reload before retrying.";

impl Change {
    pub(super) async fn apply(self, client: &Client, node: &Node, api: &str) -> Result<String> {
        let url = format!("{}/api/{api}/collections", node.url);
        match self {
            Self::Patch {
                operations,
                versions,
            } => {
                #[derive(Serialize)]
                struct Body<'a> {
                    #[serde(rename = "Patch")]
                    patch: &'a [Value],
                }
                submit(client.patch(url).json(&Body { patch: &operations })).await?;
                let after = studio::catalog(client, node).await.context(READBACK)?;
                let mut text = String::from("Schema readback:\n");
                for op in &operations {
                    let (collection, name, kind, _) = addition(op).context(READBACK)?;
                    let def = after.definitions.get(collection).context(READBACK)?;
                    ensure!(
                        after.api == api
                            && def["PreviousVersion"]["SourceCollectionID"] == versions[collection],
                        "Patch accepted but {collection} version differs on readback. Reload before retrying."
                    );
                    let field = def["Fields"]
                        .as_array()
                        .and_then(|fields| fields.iter().find(|f| f["Name"] == name))
                        .context(READBACK)?;
                    ensure!(
                        field["Kind"] == kind && field["Typ"] == 1,
                        "Patch accepted but {collection}.{name} differs on readback: {field}"
                    );
                    writeln!(text, "{collection}.{name}: {field}")?;
                }
                Ok(text)
            }
            Self::Index {
                collection,
                id,
                name,
                create,
                description,
            } => {
                let url = format!("{url}/{collection}/indexes");
                let current = index(client, &url, &collection, &id, &name).await?;
                ensure!(
                    current.as_ref() == (!create).then_some(&description),
                    "Index changed since review. Reload before editing."
                );
                let request = if create {
                    client.post(&url).json(&description)
                } else {
                    client.delete(format!("{url}/{name}"))
                };
                submit(request).await?;
                let actual = index(client, &url, &collection, &id, &name)
                    .await
                    .context(READBACK)?;
                match actual {
                    Some(index)
                        if create
                            && index["Kind"] == 0
                            && index["Unique"] == false
                            && index["Fields"] == description["Fields"] =>
                    {
                        Ok(format!(
                            "Index readback for {collection}:\n{}",
                            serde_json::to_string_pretty(&index)?
                        ))
                    }
                    None if !create => Ok(format!(
                        "Index readback: {name} is absent from {collection}."
                    )),
                    _ => bail!(
                        "Write accepted but index {name} differs on readback. Reload before retrying."
                    ),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn one_unsafe_operation_blocks_the_entire_migration() {
        let book = json!({"VersionID":"v", "Fields":[{"Name":"title","Kind":11}]});
        let catalog = Catalog {
            api: "v1",
            definitions: BTreeMap::from([("Book".into(), book)]),
        };
        let add = |value: Value| json!({"op":"add","path":"/Book/Fields/-","value":value});
        let safe = add(json!({"Name":"subtitle","Kind":"String"}));
        for other in [
            safe.clone(),
            add(json!({"Name":"title","Kind":11})),
            add(json!({"Name":"required","Kind":26})),
            add(json!({"Name":"counter","Kind":4,"Typ":2})),
            add(json!({"Name":"extra","Kind":11,"DefaultValue":"hidden"})),
            json!({"op":"remove","path":"/Book/Fields/1"}),
            json!({"op":"replace","path":"/Book/Fields/1/Kind","value":4}),
        ] {
            let input = format!("[{safe},{other}]");
            let (preview, plan) = patch(&catalog, &input).unwrap();
            assert!(
                plan.is_none() && preview.contains("Preview only"),
                "{input}"
            );
        }
    }
}
