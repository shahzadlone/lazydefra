use super::{schema_change::Change, *};
use apollo_parser::{
    Parser,
    cst::{Definition, Type},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Add,
    Patch,
    Index,
    Drop,
    Lens,
}

#[derive(Debug, PartialEq)]
pub(super) struct Catalog {
    pub api: &'static str,
    pub definitions: BTreeMap<String, Value>,
}

const MAX_COLLECTIONS: usize = 128;

pub(super) async fn catalog(client: &Client, node: &Node) -> Result<Catalog> {
    tokio::time::timeout(Duration::from_secs(20), read_catalog(client, node))
        .await
        .context("Schema read timed out")?
}

async fn read_catalog(client: &Client, node: &Node) -> Result<Catalog> {
    let (api, mut list) = get(client, node, "collections").await?;
    let legacy = list.get("collections").is_some();
    if legacy {
        list = list["collections"].take();
    }
    let Value::Array(rows) = list else {
        bail!("Expected a collection list")
    };
    ensure!(
        rows.len() <= MAX_COLLECTIONS,
        "Schema Studio supports up to {MAX_COLLECTIONS} collections"
    );
    let mut definitions = BTreeMap::new();
    // The release lists names only. Bound the combined describe responses, not just each request.
    let mut remaining = MAX_BODY;
    for row in rows {
        let definition = if legacy {
            let name = row
                .as_str()
                .filter(|s| identifier(s))
                .context("Invalid collection name")?;
            let url = format!("{}/api/{api}/collections/{name}/describe", node.url);
            let item = json_budget(client.get(url).send().await?, &mut remaining).await?;
            ensure!(item["Name"] == name, "Wrong definition for {name}");
            item
        } else {
            row
        };
        let name = definition["Name"]
            .as_str()
            .filter(|s| identifier(s))
            .context("Invalid collection definition")?;
        ensure!(
            definition["Fields"].is_array()
                && ["CollectionID", "VersionID"]
                    .iter()
                    .all(|key| definition[key]
                        .as_str()
                        .is_some_and(|s| !s.is_empty() && !s.contains(char::is_control))),
            "Incomplete definition for {name}"
        );
        ensure!(
            definitions.insert(name.to_owned(), definition).is_none(),
            "Ambiguous collection versions"
        );
    }
    Ok(Catalog { api, definitions })
}

pub async fn relationships(client: &Client, node: &Node) -> Result<String> {
    schema_view::graph(&catalog(client, node).await?)
}

pub async fn compare(client: &Client, left: &Node, right: &Node) -> Result<String> {
    let (a, b) = tokio::join!(catalog(client, left), catalog(client, right));
    let report = schema_view::compare(
        &a.with_context(|| format!("Cannot read {}", left.name))?,
        &b.with_context(|| format!("Cannot read {}", right.name))?,
    )?;
    Ok(format!(
        "- {}  {}\n+ {}  {}\n\n{report}",
        left.name, left.url, right.name, right.url
    ))
}

pub struct Review {
    pub text: String,
    pub plan: Option<Plan>,
}

pub struct Plan {
    url: String,
    before: Catalog,
    action: Action,
}

enum Action {
    Add(String, BTreeMap<String, BTreeSet<String>>),
    Change(Change),
}

fn base_type(ty: Type) -> Result<String> {
    let named = match ty {
        Type::NamedType(ty) => ty,
        Type::ListType(list) => return base_type(list.ty().context("Missing element type")?),
        Type::NonNullType(ty) => {
            if let Some(list) = ty.list_type() {
                return base_type(Type::ListType(list));
            }
            ty.named_type().context("Missing field type")?
        }
    };
    Ok(named
        .name()
        .context("Missing type name")?
        .text()
        .to_string())
}

fn additions(input: &str, before: &Catalog) -> Result<BTreeMap<String, BTreeSet<String>>> {
    let tree = Parser::new(input).recursion_limit(64).parse();
    if let Some(e) = tree.errors().next() {
        bail!("SDL at byte {}: {}", e.index(), e.message())
    }
    let mut added = BTreeMap::new();
    let mut links = BTreeSet::new();
    for def in tree.document().definitions() {
        let Definition::ObjectTypeDefinition(object) = def else {
            bail!("Use type definitions for new collections only")
        };
        let name = object
            .name()
            .context("Missing collection name")?
            .text()
            .to_string();
        ensure!(
            !before.definitions.contains_key(&name),
            "{name} exists; use a migration instead"
        );
        let mut fields = BTreeSet::new();
        for field in object
            .fields_definition()
            .context("Collection needs fields")?
            .field_definitions()
        {
            let key = field
                .name()
                .context("Missing field name")?
                .text()
                .to_string();
            ensure!(
                key != "_docID" && field.arguments_definition().is_none(),
                "Unsupported field {name}.{key}"
            );
            ensure!(fields.insert(key), "Duplicate field in {name}");
            let ty = base_type(field.ty().context("Missing field type")?)?;
            if !matches!(
                ty.as_str(),
                "ID" | "String"
                    | "Int"
                    | "Boolean"
                    | "Float"
                    | "Float32"
                    | "Float64"
                    | "Blob"
                    | "DateTime"
                    | "JSON"
                    | "Self"
            ) {
                links.insert(ty);
            }
        }
        ensure!(!fields.is_empty(), "Collection needs fields");
        ensure!(
            added.insert(name, fields).is_none(),
            "Duplicate collection in SDL"
        );
    }
    ensure!(!added.is_empty(), "Enter a collection definition");
    ensure!(
        before.definitions.len() + added.len() <= MAX_COLLECTIONS,
        "Too many collections for readback"
    );
    for ty in links {
        ensure!(
            added.contains_key(&ty) || before.definitions.contains_key(&ty),
            "Unknown field type: {ty}"
        )
    }
    Ok(added)
}

// Inspect the manifest locally. Never open a path, load a module or expose arguments in a report.
fn lens(input: &str) -> Result<String> {
    let config: Value = serde_json::from_str(input)?;
    let mut text = String::from(
        "Preview only · Lens/WASM execution unsupported\nData may be rewritten. Adjacency and ABI not verified.\n",
    );
    for side in ["Source", "Destination"] {
        let id = config[format!("{side}CollectionVersionID")]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Expected source and destination collection version IDs")?;
        writeln!(text, "{side}: {id:?}")?;
    }
    ensure!(
        config["SourceCollectionVersionID"] != config["DestinationCollectionVersionID"],
        "Source and destination must differ"
    );
    let modules = config["Lenses"]
        .as_array()
        .filter(|a| !a.is_empty())
        .context("Expected non-empty Lenses array")?;
    for (i, module) in modules.iter().enumerate() {
        let path = module["Path"].as_str().filter(|s| !s.is_empty());
        let embedded = module["Module"].as_str().filter(|s| !s.is_empty());
        let source = match (path, embedded) {
            (Some(path), None) => format!("Path {path:?}"),
            (None, Some(data)) => format!("embedded Module ({} encoded bytes)", data.len()),
            _ => bail!("Provide exactly one Path or Module per Lens"),
        };
        let direction = match module.get("Inverse") {
            None | Some(Value::Bool(false)) => "forward",
            Some(Value::Bool(true)) => "inverse",
            _ => bail!("Inverse must be boolean"),
        };
        let args = if module["Arguments"].is_null() {
            ""
        } else {
            " · arguments hidden"
        };
        writeln!(text, "{}. {direction}{args} · {source}", i + 1)?;
    }
    Ok(text)
}

pub async fn prepare(client: &Client, node: &Node, kind: Kind, input: String) -> Result<Review> {
    crate::editor::validate(&input)?;
    if kind == Kind::Lens {
        return Ok(Review {
            text: lens(&input)?,
            plan: None,
        });
    }
    ensure!(
        !node.readonly,
        "Read-only profile · schema changes disabled"
    );
    let before = catalog(client, node).await?;
    let (text, action) = if kind == Kind::Add {
        let added = additions(&input, &before)?;
        let text = format!(
            "Create {} collection(s) · SDL\nDefraDB validates directives and relationships on submit.\n\n{input}",
            added.len()
        );
        (text, Some(Action::Add(input, added)))
    } else {
        let (text, change) = schema_change::prepare(client, node, &before, kind, &input).await?;
        (text, change.map(Action::Change))
    };
    ensure!(
        text.len() <= MAX_BODY && text.lines().all(|line| line.len() < u16::MAX as usize),
        "Preview too large to review. Split long lines or reduce the change."
    );
    let plan = action.map(|action| Plan {
        url: node.url.clone(),
        before,
        action,
    });
    Ok(Review {
        text: format!("{} · {} · unsigned HTTP\n{text}", node.name, node.url),
        plan,
    })
}

impl Plan {
    pub async fn apply(self, client: &Client, node: &Node) -> Result<String> {
        ensure!(
            !node.readonly && node.url == self.url,
            "Read-only or different target"
        );
        ensure!(
            catalog(client, node).await? == self.before,
            "Schema changed since review. Review again."
        );
        let api = self.before.api;
        match self.action {
            Action::Change(change) => change.apply(client, node, api).await,
            Action::Add(input, added) => {
                let request = client
                    .post(format!("{}/api/{api}/collections", node.url))
                    .header(reqwest::header::CONTENT_TYPE, "text/plain")
                    .body(input);
                schema_change::submit(request).await?;
                let after = catalog(client, node)
                    .await
                    .context("Creation accepted; readback failed. Inspect before retrying.")?;
                let mut result = String::from("Created · schema readback\n");
                for (name, fields) in added {
                    let item = after
                        .definitions
                        .get(&name)
                        .context("Creation accepted but collection missing on readback")?;
                    let actual: BTreeSet<_> = item["Fields"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|f| f["Name"].as_str())
                        .collect();
                    ensure!(
                        fields.iter().all(|f| actual.contains(f.as_str())),
                        "Creation accepted but {name} fields differ. Inspect before retrying."
                    );
                    writeln!(
                        result,
                        "{name}: {}\nVersion: {}",
                        actual.into_iter().collect::<Vec<_>>().join(", "),
                        item["VersionID"]
                    )?;
                }
                Ok(result)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sdl_refuses_ambiguous_or_unknown_fields_and_operations() {
        let catalog = Catalog {
            api: "v1",
            definitions: BTreeMap::new(),
        };
        for invalid in [
            "type T { name: String name: Int }",
            "type T { a: [Missing!]! }",
            "type T { a: String } type T { b: Int }",
            "mutation { add_T { id } }",
            "type T { a: }",
        ] {
            assert!(additions(invalid, &catalog).is_err(), "{invalid}");
        }
        let added = additions(
            "type Author { books: [Book!]! } type Book { title: String }",
            &catalog,
        )
        .unwrap();
        assert!(added["Author"].contains("books"));
    }
    #[test]
    fn lens_keeps_execution_order_without_echoing_code_or_arguments() {
        let preview=lens(r#"{"SourceCollectionVersionID":"old","DestinationCollectionVersionID":"new","Lenses":[{"Path":"first.wasm"},{"Module":"private","Inverse":true,"Arguments":{"private":true}}]}"#).unwrap();
        assert!(preview.find("first.wasm").unwrap() < preview.find("2. inverse").unwrap());
        assert!(!preview.contains("private"));
    }
}
