use super::{Limited, flat::Unique};
use crate::{
    api::{self, edit, schema_view, studio::Catalog},
    config::Node,
};
use anyhow::{Context, Result, anyhow, ensure};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    io::{self, BufReader, Read, Write},
};

const VERSION: u8 = 1;
const MAX_ROWS: usize = 100;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Bundle {
    version: u8,
    collection: String,
    ids: Vec<String>,
    schemas: BTreeMap<String, Value>,
    rows: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Row {
    pub(super) collection: String,
    pub(super) id: String,
    pub(super) values: Value,
    // Never trust the file to say which values may be rewritten as references.
    #[serde(skip)]
    pub(super) links: BTreeMap<String, String>,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 256 && api::document_id(id)
}

fn selection(collection: &str, ids: &[String]) -> Result<()> {
    super::collection(collection)?;
    ensure!((1..=10).contains(&ids.len()), "Select 1–10 documents");
    let mut seen = BTreeSet::new();
    for id in ids {
        ensure!(
            valid_id(id) && seen.insert(id),
            "Invalid or duplicate selected ID"
        );
    }
    Ok(())
}

struct Projection<'a> {
    target: edit::Target<'a>,
    foreign: BTreeMap<String, &'a str>,
    signature: Value,
}

impl<'a> Projection<'a> {
    fn new(catalog: &'a Catalog, name: &'a str) -> Result<Self> {
        super::collection(name)?;
        let definition = catalog
            .definitions
            .get(name)
            .context("Missing collection")?;
        let mut target = edit::Target::from_schema(catalog.api, name, definition)?;
        let relations = schema_view::relations(catalog, name)?;
        let fields = definition["Fields"].as_array().unwrap();
        ensure!(
            fields
                .iter()
                .any(|f| f["Name"] == "_docID" && f["Kind"] == 1 && f["Typ"] == 0),
            "Missing document ID metadata"
        );
        let mut foreign = BTreeMap::new();
        let mut resolved = BTreeMap::new();
        for relation in relations {
            let field = fields.iter().find(|f| f["Name"] == relation.field).unwrap();
            let primary = field["IsPrimary"]
                .as_bool()
                .context("Unknown relation direction")?;
            let label = field["RelationName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("Missing relation name")?;
            super::collection(relation.target)?;
            ensure!(
                !(relation.field.starts_with('_') || primary && relation.many),
                "Unsupported relation"
            );
            resolved.insert(relation.field, json!({"target": relation.target, "name": label, "many": relation.many, "primary": primary}));
            if relation.many {
                continue;
            }
            let key = format!("_{}ID", relation.field);
            let fk = target
                .fields
                .get(key.as_str())
                .context("Missing generated relation ID")?;
            ensure!(
                fk["Kind"] == 1
                    && fk["Typ"] == 1
                    && fk["IsPrimary"] == primary
                    && fk["RelationName"] == label,
                "Inconsistent relation ID metadata"
            );
            if primary {
                foreign.insert(key, relation.target);
            } else {
                // One-to-one inverse IDs are computed, even though they look like stored scalars.
                target.fields.remove(key.as_str());
            }
        }
        let mut stored = BTreeMap::new();
        for (&key, field) in &target.fields {
            ensure!(
                field["Typ"] == 1 && (field["Size"].is_null() || field["Size"].is_u64()),
                "Unsupported stored field"
            );
            if !foreign.contains_key(key) {
                ensure!(
                    !key.starts_with('_')
                        && field["Kind"] != 1
                        && field["RelationName"].is_null()
                        && (field["IsPrimary"].is_null() || field["IsPrimary"] == false),
                    "Unknown generated or relation field"
                );
            }
            stored.insert(key, json!({"kind":field["Kind"], "size":field["Size"]}));
        }
        // Local collection/version IDs are not portable. Compare stored types and
        // resolved relationship semantics, not the node's identifiers.
        let signature = json!({"stored":stored, "relations":resolved});
        Ok(Self {
            target,
            foreign,
            signature,
        })
    }

    fn validate(&self, row: &mut Row) -> Result<()> {
        ensure!(valid_id(&row.id), "Invalid document ID");
        super::check_size(&row.values)?;
        let values = row
            .values
            .as_object_mut()
            .context("Expected a document object")?;
        for (key, &target) in &self.foreign {
            match values.get(key) {
                None => continue,
                Some(Value::Null) => {
                    values.remove(key);
                }
                Some(value) => {
                    ensure!(value.as_str().is_some_and(valid_id), "Invalid relation ID");
                    row.links.insert(key.clone(), target.to_owned());
                }
            }
        }
        ensure!(
            values.len() == self.target.fields.len() - self.foreign.len() + row.links.len(),
            "Missing or extra document fields"
        );
        ensure!(!values.is_empty(), "No stored values");
        for (name, value) in values {
            let field = self
                .target
                .fields
                .get(name.as_str())
                .context("Unknown document field")?;
            ensure!(
                row.links.contains_key(name)
                    || edit::compatible(field["Kind"].as_u64().unwrap(), value),
                "Incompatible document value"
            );
        }
        Ok(())
    }
}

impl Row {
    fn dependencies(&self) -> impl DoubleEndedIterator<Item = (&str, &str)> {
        self.links
            .iter()
            .map(|(key, collection)| (collection.as_str(), self.values[key].as_str().unwrap()))
    }
}

pub(super) async fn collect(
    client: &Client,
    node: &Node,
    catalog: &Catalog,
    collection: &str,
    ids: &[String],
) -> Result<Bundle> {
    selection(collection, ids)?;
    enum Visit {
        Read(String, String),
        Emit(Row),
    }
    let mut stack: Vec<_> = ids
        .iter()
        .rev()
        .map(|id| Visit::Read(collection.to_owned(), id.clone()))
        .collect();
    let mut projections = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut budget = Limited(io::sink(), api::MAX_BODY);
    while let Some(visit) = stack.pop() {
        let (name, id) = match visit {
            Visit::Read(name, id) => (name, id),
            Visit::Emit(row) => {
                rows.push(row);
                continue;
            }
        };
        if !seen.insert((name.clone(), id.clone())) {
            ensure!(
                rows.iter().any(|r| r.collection == name && r.id == id),
                "Cyclic selection dependency"
            );
            continue;
        }
        ensure!(
            seen.len() <= MAX_ROWS,
            "Selection exceeds {MAX_ROWS} documents including dependencies"
        );
        let (key, _) = catalog
            .definitions
            .get_key_value(&name)
            .context("Missing collection")?;
        let projection = match projections.entry(key.as_str()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let projection = Projection::new(catalog, key)
                    .map_err(|_| anyhow!("Unsupported or unresolved selection schema"))?;
                serde_json::to_writer(&mut budget, &projection.signature)?;
                entry.insert(projection)
            }
        };
        let mut values = projection
            .target
            .read(client, node, &id)
            .await
            .map_err(|_| anyhow!("Cannot read selected document or dependency {}", seen.len()))?;
        values.as_object_mut().unwrap().remove("_docID");
        let mut row = Row {
            collection: name,
            id,
            values,
            links: BTreeMap::new(),
        };
        projection
            .validate(&mut row)
            .with_context(|| format!("Invalid source document {}", seen.len()))?;
        serde_json::to_writer(&mut budget, &row)?;
        let index = stack.len();
        stack.extend(
            row.dependencies()
                .rev()
                .map(|(name, id)| Visit::Read(name.to_owned(), id.to_owned())),
        );
        stack.insert(index, Visit::Emit(row));
    }
    let schemas = projections
        .into_iter()
        .map(|(name, p)| (name.to_owned(), p.signature))
        .collect();
    Ok(Bundle {
        version: VERSION,
        collection: collection.to_owned(),
        ids: ids.to_vec(),
        schemas,
        rows,
    })
}

impl Bundle {
    pub(super) fn write(&self, output: impl Write) -> Result<()> {
        serde_json::to_writer(Limited(output, api::MAX_BODY), self)?;
        Ok(())
    }

    pub(super) fn read(input: impl Read, catalog: &Catalog) -> Result<Self> {
        let mut limited = input.take(api::MAX_BODY as u64 + 1);
        let decoded = serde_json::from_reader::<_, Unique>(BufReader::new(&mut limited));
        ensure!(limited.limit() != 0, "Selection bundle exceeds 2 MiB");
        let Unique(value) = decoded.map_err(|error| {
            anyhow!(
                "Malformed selection JSON at line {}, column {}",
                error.line(),
                error.column()
            )
        })?;
        // Serde also accepts positional arrays for structs. Only named records are portable.
        ensure!(
            value["rows"]
                .as_array()
                .is_some_and(|rows| (1..=MAX_ROWS).contains(&rows.len())
                    && rows.iter().all(Value::is_object)),
            "Expected 1–{MAX_ROWS} selection rows"
        );
        let mut bundle: Self = serde_json::from_value(value)
            .map_err(|_| anyhow!("Invalid selection bundle structure"))?;
        ensure!(
            bundle.version == VERSION,
            "Unsupported selection bundle version"
        );
        selection(&bundle.collection, &bundle.ids)?;
        let mut projections = BTreeMap::new();
        for (i, row) in bundle.rows.iter_mut().enumerate() {
            super::collection(&row.collection)?;
            let (name, _) = catalog
                .definitions
                .get_key_value(&row.collection)
                .with_context(|| {
                    format!(
                        "Missing destination collection {} at row {}",
                        row.collection,
                        i + 1
                    )
                })?;
            let projection = match projections.entry(name.as_str()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let projection = Projection::new(catalog, name)
                        .map_err(|_| anyhow!("Unsupported destination schema at row {}", i + 1))?;
                    ensure!(
                        bundle.schemas.get(&row.collection) == Some(&projection.signature),
                        "Selection schema mismatch for {name} at row {}",
                        i + 1
                    );
                    entry.insert(projection)
                }
            };
            projection
                .validate(row)
                .with_context(|| format!("Invalid selection row {}", i + 1))?;
        }
        ensure!(
            bundle.schemas.len() == projections.len(),
            "Unused selection schema"
        );
        // Walk backwards from the selected IDs. Every row must be needed by a
        // root or a later row, and every dependency must be satisfied exactly once.
        let mut needed: BTreeSet<_> = bundle
            .ids
            .iter()
            .map(|id| (bundle.collection.as_str(), id.as_str()))
            .collect();
        let mut seen = BTreeSet::new();
        for (i, row) in bundle.rows.iter().enumerate().rev() {
            let key = (row.collection.as_str(), row.id.as_str());
            ensure!(
                seen.insert(key) && needed.remove(&key),
                "Duplicate, unreachable or out-of-order selection row {}",
                i + 1
            );
            needed.extend(row.dependencies());
        }
        ensure!(
            needed.is_empty(),
            "Missing selection root, missing dependency or cyclic link"
        );
        Ok(bundle)
    }

    pub(super) fn rows(&self) -> &[Row] {
        &self.rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        Catalog {
            api: "v1",
            definitions: BTreeMap::from([(
                "Chapter".into(),
                json!({"Fields":[
                    {"Name":"_docID","Kind":1,"Typ":0},
                    {"Name":"title","Kind":11,"Typ":1},
                    {"Name":"_parentID","Kind":1,"Typ":1,"RelationName":"tree","IsPrimary":true},
                    {"Name":"parent","Kind":{"RelativeID":"","Array":false},"IsPrimary":true,"RelationName":"tree"},
                    {"Name":"children","Kind":{"RelativeID":"","Array":true},"IsPrimary":false,"RelationName":"tree"}
                ]}),
            )]),
        }
    }

    fn selection_file(catalog: &Catalog) -> Value {
        let schema = Projection::new(catalog, "Chapter").unwrap().signature;
        json!({
            "version": 1, "collection": "Chapter", "ids": ["a", "b"],
            "schemas": {"Chapter": schema},
            "rows": [
                {"collection":"Chapter","id":"root","values":{"title":null,"_parentID":null}},
                {"collection":"Chapter","id":"a","values":{"title":"\"hello\"\n","_parentID":"root"}},
                {"collection":"Chapter","id":"b","values":{"title":"two","_parentID":"root"}}
            ]
        })
    }

    fn decode(value: &Value, catalog: &Catalog) -> Result<Bundle> {
        Bundle::read(serde_json::to_vec(value)?.as_slice(), catalog)
    }

    #[test]
    fn shared_dependencies_round_trip_without_null_or_inverse_links() {
        let catalog = catalog();
        let bundle = decode(&selection_file(&catalog), &catalog).unwrap();
        let mut written = Vec::new();
        bundle.write(&mut written).unwrap();
        let restored = Bundle::read(written.as_slice(), &catalog).unwrap();
        let rows = restored.rows();
        assert_eq!(rows[0].values, json!({"title": null}));
        assert!(rows[0].links.is_empty());
        assert_eq!(rows[1].values["title"], "\"hello\"\n");
        for child in &rows[1..] {
            assert_eq!(child.links["_parentID"], "Chapter");
            assert_eq!(child.values["_parentID"], "root");
        }
    }

    #[test]
    fn inverse_one_to_one_ids_are_not_dependencies_or_writable_fields() {
        let mut catalog = catalog();
        let fields = catalog.definitions.get_mut("Chapter").unwrap()["Fields"]
            .as_array_mut()
            .unwrap();
        fields[4]["Kind"]["Array"] = json!(false);
        fields.push(
            json!({"Name":"_childrenID","Kind":1,"Typ":1,"RelationName":"tree","IsPrimary":false}),
        );
        let mut file = selection_file(&catalog);
        assert!(decode(&file, &catalog).is_ok());
        file["rows"][0]["values"]["_childrenID"] = json!("a");
        assert!(decode(&file, &catalog).is_err());
    }
    #[test]
    fn refuses_cycles_dangling_links_extra_rows_and_duplicate_ids() {
        let catalog = catalog();
        let original = selection_file(&catalog);
        let mut file = original.clone();
        file["rows"][0]["values"]["_parentID"] = json!("a");
        assert!(decode(&file, &catalog).is_err());
        let mut file = original.clone();
        file["rows"][1]["values"]["_parentID"] = json!("absent");
        assert!(decode(&file, &catalog).is_err());
        let mut file = original.clone();
        file["ids"] = json!(["a"]);
        assert!(decode(&file, &catalog).is_err());
        let mut file = original.clone();
        file["rows"].as_array_mut().unwrap().swap(0, 1);
        assert!(decode(&file, &catalog).is_err());
        let mut file = original.clone();
        file["ids"] = json!(["a", "a", "b"]);
        assert!(decode(&file, &catalog).is_err());
        let mut file = original.clone();
        file["rows"]
            .as_array_mut()
            .unwrap()
            .push(original["rows"][1].clone());
        assert!(decode(&file, &catalog).is_err());
    }

    #[test]
    fn rejects_schema_drift_and_untrusted_fields_even_when_values_fit() {
        let mut catalog = catalog();
        let file = selection_file(&catalog);
        for field in ["children", "_docID", "_otherID", "title } mutation {"] {
            let mut bad = file.clone();
            bad["rows"][0]["values"][field] = json!("private");
            let error = decode(&bad, &catalog).err().unwrap();
            assert!(!format!("{error:#}").contains("private"));
        }
        let mut bad = file.clone();
        bad["rows"][1]["links"] = json!({"_parentID":"Other"});
        assert!(decode(&bad, &catalog).is_err());
        let mut bad = file.clone();
        bad["rows"][1]["values"]["title"] = json!(42);
        assert!(decode(&bad, &catalog).is_err());
        catalog.definitions.get_mut("Chapter").unwrap()["Fields"][1]["Kind"] = json!(10);
        assert!(decode(&file, &catalog).is_err());
        let fields = &mut catalog.definitions.get_mut("Chapter").unwrap()["Fields"];
        fields[1]["Kind"] = json!(11);
        fields[3]["Kind"] = json!({"Name":"Missing", "Array":false});
        assert!(decode(&file, &catalog).is_err());
    }

    #[test]
    fn rejects_duplicate_keys_and_oversize_trailing_whitespace() {
        let catalog = catalog();
        let text = selection_file(&catalog).to_string();
        let duplicate = text.replacen("\"title\":null", "\"title\":\"hidden\",\"title\":null", 1);
        assert!(Bundle::read(duplicate.as_bytes(), &catalog).is_err());
        let mut bytes = text.into_bytes();
        bytes.resize(api::MAX_BODY, b' ');
        assert!(Bundle::read(bytes.as_slice(), &catalog).is_ok());
        bytes.push(b' ');
        assert!(Bundle::read(bytes.as_slice(), &catalog).is_err());
    }
}
