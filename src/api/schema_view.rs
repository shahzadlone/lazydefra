use std::{borrow::Cow, collections::BTreeMap, fmt::Write as _};

use super::{studio::Catalog, *};

// A relative ID only identifies a collection within its own circular collection set.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Target<'a> {
    Id(&'a str),
    Member(&'a str, u64),
    Name(&'a str),
}

type Targets<'a> = BTreeMap<Target<'a>, Option<&'a str>>;

fn targets(catalog: &Catalog) -> Targets<'_> {
    let mut targets = Targets::new();
    for (name, definition) in &catalog.definitions {
        let mut add = |key| {
            // An ambiguous ID is not evidence of a link to either collection.
            targets
                .entry(key)
                .and_modify(|v| *v = None)
                .or_insert(Some(name));
        };
        add(Target::Name(name));
        if let Some(id) = definition["CollectionID"]
            .as_str()
            .filter(|id| !id.is_empty())
        {
            add(Target::Id(id));
        }
        let set = &definition["CollectionSet"];
        if let (Some(id), Some(relative)) =
            (set["CollectionSetID"].as_str(), set["RelativeID"].as_u64())
        {
            add(Target::Member(id, relative));
        }
    }
    targets
}

fn resolve<'a>(
    targets: &Targets<'a>,
    owner: &'a str,
    definition: &Value,
    kind: &Value,
) -> Option<&'a str> {
    let key = if let Some(id) = kind["CollectionID"].as_str() {
        Target::Id(id)
    } else if let Some(relative) = kind["RelativeID"].as_str() {
        if relative.is_empty() {
            return Some(owner);
        }
        Target::Member(
            definition["CollectionSet"]["CollectionSetID"].as_str()?,
            relative.parse().ok()?,
        )
    } else {
        Target::Name(kind["Name"].as_str()?)
    };
    targets.get(&key).copied().flatten()
}

fn fields(definition: &Value) -> Result<BTreeMap<&str, &Value>> {
    let mut fields = BTreeMap::new();
    for field in definition["Fields"]
        .as_array()
        .context("Missing collection fields")?
    {
        let name = field["Name"]
            .as_str()
            .filter(|n| identifier(n))
            .context("Invalid field name")?;
        let kind = &field["Kind"];
        ensure!(kind.is_u64() || kind.is_object(), "Invalid kind for {name}");
        ensure!(
            fields.insert(name, field).is_none(),
            "Duplicate field {name}"
        );
    }
    Ok(fields)
}

pub(super) struct Relation<'a> {
    pub field: &'a str,
    pub target: &'a str,
    pub many: bool,
}

pub(super) fn relations<'a>(
    catalog: &'a Catalog,
    collection: &'a str,
) -> Result<Vec<Relation<'a>>> {
    const MAX_FIELDS: usize = 16;
    let definition = catalog
        .definitions
        .get(collection)
        .context("Collection not found")?;
    let targets = targets(catalog);
    let mut relations = Vec::new();
    for (field, value) in fields(definition)? {
        let kind = &value["Kind"];
        if !kind.is_object() {
            continue;
        }
        ensure!(
            relations.len() < MAX_FIELDS,
            "Cannot browse more than {MAX_FIELDS} relation fields"
        );
        let target = resolve(&targets, collection, definition, kind)
            .with_context(|| format!("Unresolved relation {collection}.{field}"))?;
        let many = kind["Array"]
            .as_bool()
            .with_context(|| format!("Unknown multiplicity for {collection}.{field}"))?;
        relations.push(Relation {
            field,
            target,
            many,
        });
    }
    Ok(relations)
}

pub(super) fn graph(catalog: &Catalog) -> Result<String> {
    if catalog.definitions.is_empty() {
        return Ok("No visible collections".into());
    }
    let targets = targets(catalog);
    let mut out = String::new();
    for (name, definition) in &catalog.definitions {
        let start = out.len();
        for (field, value) in fields(definition)? {
            let kind = &value["Kind"];
            // A generated _<field>ID can carry RelationName too, but is a scalar.
            if !kind.is_object() {
                continue;
            }
            let count = match kind["Array"].as_bool() {
                Some(true) => "many",
                Some(false) => "one",
                None => "multiplicity unknown",
            };
            write!(out, "{name}.{field} -> ")?;
            if let Some(target) = resolve(&targets, name, definition, kind) {
                write!(out, "{target} ({count})")?;
            } else {
                write!(out, "unresolved ({count}) {kind}")?;
            }
            if let Some(relation) = value["RelationName"].as_str() {
                write!(out, " {relation:?}")?;
            }
            if value["IsPrimary"] == true {
                out.push_str(" primary");
            }
            out.push('\n');
            ensure!(out.len() <= MAX_BODY, "Relationship map exceeds 2 MiB");
        }
        if out.len() == start {
            writeln!(out, "{name}: no relationship fields")?;
        }
    }
    Ok(out)
}

fn field_type<'a>(
    targets: &Targets<'a>,
    name: &'a str,
    definition: &Value,
    kind: &Value,
) -> Cow<'a, str> {
    let Some(number) = kind.as_u64() else {
        return match (
            resolve(targets, name, definition, kind),
            kind["Array"].as_bool(),
        ) {
            (Some(target), Some(true)) => format!("[{target}]").into(),
            (Some(target), Some(false)) => target.into(),
            _ => format!("unresolved {kind}").into(),
        };
    };
    scalar_type(number)
}

// DefraDB ScalarKind and ScalarArrayKind share one numeric wire format.
pub(super) fn scalar_type(number: u64) -> Cow<'static, str> {
    match number {
        1 => "DocID",
        2 => "Boolean",
        3 => "[Boolean!]",
        4 => "Int",
        5 => "[Int!]",
        6 => "Float",
        7 => "[Float!]",
        8 => "Float32",
        9 => "[Float32!]",
        10 => "DateTime",
        11 => "String",
        12 => "[String!]",
        13 => "Blob",
        14 => "JSON",
        15 => "Boolean!",
        18 => "[Boolean]",
        19 => "[Int]",
        20 => "[Float]",
        21 => "[String]",
        22 => "[Float32]",
        23 => "Int!",
        24 => "Float!",
        25 => "Float32!",
        26 => "String!",
        27 => "DateTime!",
        28 => "Blob!",
        29 => "JSON!",
        30 => "[DateTime!]",
        31 => "[DateTime]",
        _ => return format!("kind {number}").into(),
    }
    .into()
}

// Name changed properties without dumping potentially large defaults, policies or transforms.
fn metadata(out: &mut String, left: &Value, right: &Value, skip: &str) -> Result<()> {
    let a = left.as_object().context("Invalid definition")?;
    let b = right.as_object().context("Invalid definition")?;
    let mut separator = "; changed: ";
    for key in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
        if key != skip && a.get(key) != b.get(key) {
            write!(out, "{separator}{}", key.escape_debug())?;
            if matches!(key.as_str(), "Typ" | "RelationName" | "IsPrimary" | "Size")
                && let (Some(old), Some(new)) = (a.get(key), b.get(key))
            {
                write!(out, " {old} -> {new}")?;
            }
            separator = ", ";
        }
    }
    Ok(())
}

pub(super) fn compare(left: &Catalog, right: &Catalog) -> Result<String> {
    let (a, b) = (&left.definitions, &right.definitions);
    let (before, after) = (targets(left), targets(right));
    let mut out = String::new();
    for name in a.keys().chain(b.keys().filter(|n| !a.contains_key(*n))) {
        let (old, new) = (a.get(name), b.get(name));
        if old == new {
            continue;
        }
        match (old, new) {
            (Some(l), Some(r)) => {
                write!(out, "~ collection {name}")?;
                metadata(&mut out, l, r, "Fields")?;
                out.push('\n');
                ensure!(out.len() <= MAX_BODY, "Schema comparison exceeds 2 MiB");
                if l["Fields"] == r["Fields"] {
                    continue;
                }
            }
            (Some(_), None) => writeln!(out, "- collection {name}")?,
            _ => writeln!(out, "+ collection {name}")?,
        }
        let start = out.len();
        let mut remaining = new.map(fields).transpose()?.unwrap_or_default();
        if let Some(l) = old {
            for (field, previous) in fields(l)? {
                let current = remaining.remove(field);
                if current == Some(previous) {
                    continue;
                }
                let from = field_type(&before, name, l, &previous["Kind"]);
                if let (Some(r), Some(current)) = (new, current) {
                    let to = field_type(&after, name, r, &current["Kind"]);
                    write!(out, "~ {name}.{field}: {from}")?;
                    if from != to {
                        write!(out, " -> {to}")?;
                    }
                    metadata(
                        &mut out,
                        previous,
                        current,
                        if from == to { "Name" } else { "Kind" },
                    )?;
                    out.push('\n');
                } else {
                    writeln!(out, "- {name}.{field}: {from}")?;
                }
                ensure!(out.len() <= MAX_BODY, "Schema comparison exceeds 2 MiB");
            }
        }
        if let Some(r) = new {
            for (field, value) in remaining {
                let to = field_type(&after, name, r, &value["Kind"]);
                writeln!(out, "+ {name}.{field}: {to}")?;
                ensure!(out.len() <= MAX_BODY, "Schema comparison exceeds 2 MiB");
            }
        }
        if old.is_some() && new.is_some() && out.len() == start {
            out.push_str("  Field order differs\n");
        }
    }
    if out.is_empty() {
        out.push_str("No differences in visible collection definitions");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog<const N: usize>(entries: [(&str, Value); N]) -> Catalog {
        Catalog {
            api: "v1",
            definitions: entries
                .into_iter()
                .map(|(name, v)| (name.to_owned(), v))
                .collect(),
        }
    }

    #[test]
    fn relationships_distinguish_ids_self_links_and_unknown_targets() {
        let schema = catalog([
            (
                "Author",
                json!({"CollectionID":"a", "Fields":[
                    {"Name":"books", "Kind":{"CollectionID":"b", "Array":true}},
                    {"Name":"mentor", "Kind":{"RelativeID":"", "Array":false}}
                ]}),
            ),
            (
                "Book",
                json!({"CollectionID":"b", "Fields":[
                    {"Name":"_authorID", "Kind":1, "RelationName":"author_book"},
                    {"Name":"author", "Kind":{"CollectionID":"a", "Array":false}, "IsPrimary":true},
                    {"Name":"owner", "Kind":{"CollectionID":"hidden", "Array":false}}
                ]}),
            ),
            ("Tag", json!({"Fields":[{"Name":"labels", "Kind":21}]})),
        ]);
        let view = graph(&schema).unwrap();
        assert!(view.contains("Author.books -> Book (many)"));
        assert!(view.contains("Author.mentor -> Author (one)"));
        assert!(view.contains("Book.author -> Author (one) primary"));
        assert!(!view.contains("_authorID"));
        assert!(view.contains("Book.owner -> unresolved") && view.contains("hidden"));
        assert!(view.contains("Tag: no relationship fields"));
    }

    #[test]
    fn relative_ids_do_not_cross_collection_sets() {
        let schema = catalog([
            (
                "A",
                json!({"CollectionSet":{"CollectionSetID":"set","RelativeID":0},
                "Fields":[{"Name":"b","Kind":{"RelativeID":"1","Array":false}}]}),
            ),
            (
                "B",
                json!({"CollectionSet":{"CollectionSetID":"set","RelativeID":1},"Fields":[]}),
            ),
            (
                "C",
                json!({"CollectionSet":{"CollectionSetID":"other","RelativeID":1},"Fields":[]}),
            ),
        ]);
        assert!(graph(&schema).unwrap().contains("A.b -> B (one)"));
    }

    #[test]
    fn comparison_distinguishes_element_nullability_and_storage_changes() {
        let old = catalog([(
            "Book",
            json!({"VersionID":"v1", "Fields":[
                {"Name":"tags", "Kind":21}, {"Name":"title", "Kind":11, "Typ":1}
            ]}),
        )]);
        let new = catalog([(
            "Book",
            json!({"VersionID":"v2", "Fields":[
                {"Name":"tags", "Kind":12}, {"Name":"title", "Kind":11, "Typ":2}
            ]}),
        )]);
        let view = compare(&old, &new).unwrap();
        assert!(view.contains("Book.tags: [String] -> [String!]"));
        assert!(view.contains("Book.title: String; changed: Typ 1 -> 2"));
    }

    #[test]
    fn metadata_only_changes_include_missing_vs_null_properties() {
        let old = catalog([("Book", json!({"VersionID":"v1", "Fields":[]}))]);
        let new = catalog([(
            "Book",
            json!({"VersionID":"v2", "PreviousVersion":null, "Fields":[]}),
        )]);
        let view = compare(&old, &new).unwrap();
        assert!(view.contains("VersionID") && view.contains("PreviousVersion"));
        assert!(!view.contains("order"));
    }

    #[test]
    fn type_changes_and_missing_collections_follow_profile_direction() {
        let old = catalog([
            ("Book", json!({"Fields":[{"Name":"pages","Kind":11}]})),
            ("Reader", json!({"Fields":[]})),
        ]);
        let new = catalog([
            ("Book", json!({"Fields":[{"Name":"pages","Kind":4}]})),
            ("Author", json!({"Fields":[]})),
        ]);
        let view = compare(&old, &new).unwrap();
        assert!(view.contains("~ Book.pages: String -> Int"));
        assert!(view.contains("- collection Reader") && view.contains("+ collection Author"));
    }
}
