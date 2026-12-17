use std::collections::BTreeMap;
use std::fmt::Write;

use super::*;

// Only send fields shown in the diff. Even writing an unchanged value can create
// a new commit or overwrite a concurrent edit.
type Changes<'a> = BTreeMap<&'a str, &'a Value>;

fn changes<'a>(before: &Value, patch: &'a Value) -> Result<Changes<'a>> {
    ensure!(
        before["_docID"].as_str().is_some_and(document_id),
        "Missing or invalid document ID"
    );
    let mut changes = Changes::new();
    for (name, value) in patch
        .as_object()
        .context("Enter a JSON object of field values")?
    {
        ensure!(
            identifier(name) && !name.starts_with('_'),
            "Invalid or reserved field: {name:?}"
        );
        let old = before
            .get(name)
            .with_context(|| format!("Unknown field: {name}"))?;
        if value != old {
            changes.insert(name.as_str(), value);
        }
    }
    ensure!(!changes.is_empty(), "No changes to apply");
    Ok(changes)
}

fn diff(before: &Value, changes: &Changes<'_>) -> Result<String> {
    let mut text = String::new();
    for (name, value) in changes {
        writeln!(text, "{name}:\n- {}\n+ {value}", before[*name])?;
    }
    Ok(text)
}

pub fn preview(before: &Value, patch: &Value) -> Result<String> {
    diff(before, &changes(before, patch)?)
}

// REST GET omits lists on both supported nodes. Select all stored values via
// GraphQL, including relation IDs but not the related documents themselves.
struct Target<'a> {
    api: &'static str,
    collection: &'a str,
    id: &'a str,
    query: String,
    field_count: usize,
}

impl<'a> Target<'a> {
    async fn prepare(
        client: &Client,
        node: &Node,
        collection: &'a str,
        id: &'a str,
        changes: &Changes<'_>,
    ) -> Result<Self> {
        ensure!(identifier(collection), "Invalid collection name");
        ensure!(document_id(id), "Invalid document ID");
        let (api, schema) = schema(client, node, collection).await?;
        Self::from_schema(api, collection, id, &schema, changes)
    }

    fn from_schema(
        api: &'static str,
        collection: &'a str,
        id: &'a str,
        schema: &Value,
        changes: &Changes<'_>,
    ) -> Result<Self> {
        let fields = schema["Fields"]
            .as_array()
            .context("Missing collection fields")?;
        let mut query = format!("query {{ {collection}(docID: \"{id}\") {{ _docID");
        let mut field_count = 1;
        let mut editable = 0;
        for field in fields {
            if field["Kind"].is_object() || field["Name"] == "_docID" {
                continue;
            }
            let name = field["Name"]
                .as_str()
                .filter(|s| identifier(s))
                .context("Invalid field name in schema")?;
            ensure!(field["Kind"].is_u64(), "Unknown field kind for {name}");
            if changes.contains_key(name) {
                // Only LWW fields have replacement semantics. For instance,
                // PATCHing a counter with 3 increments it by 3.
                ensure!(
                    field["Typ"] == 1,
                    "{name} is not a last-write-wins field; cannot replace its value"
                );
                editable += 1;
            }
            write!(query, " {name}")?;
            field_count += 1;
        }
        ensure!(
            editable == changes.len(),
            "An edited field is no longer available"
        );
        query.push_str(" } }");
        Ok(Self {
            api,
            collection,
            id,
            query,
            field_count,
        })
    }

    async fn read(&self, client: &Client, node: &Node) -> Result<Value> {
        let response = execute(client, node, self.api, &self.query).await?;
        self.single(query_data(response)?)
    }

    fn single(&self, mut data: Value) -> Result<Value> {
        let rows = data
            .get_mut(self.collection)
            .and_then(Value::as_array_mut)
            .context("Missing document results")?;
        ensure!(!rows.is_empty(), "Document not found");
        let [row] = rows.as_mut_slice() else {
            bail!("Expected exactly one document")
        };
        ensure!(
            row["_docID"] == self.id,
            "Document ID missing or different from the requested ID"
        );
        ensure!(
            row.as_object()
                .is_some_and(|obj| obj.len() == self.field_count),
            "Incomplete document response"
        );
        Ok(row.take())
    }
}

pub async fn document(client: &Client, node: &Node, collection: &str, id: &str) -> Result<Value> {
    let target = Target::prepare(client, node, collection, id, &Changes::new()).await?;
    target.read(client, node).await
}

fn readback(before: &Value, expected: &Changes<'_>, after: &Value) -> Result<String> {
    let actual: Changes<'_> = after
        .as_object()
        .context("Invalid readback document")?
        .iter()
        .filter(|(name, value)| before.get(*name) != Some(*value))
        .map(|(name, value)| (name.as_str(), value))
        .collect();
    ensure!(
        !actual.is_empty(),
        "PATCH accepted but no change was visible on readback. Reload before retrying."
    );
    let text = diff(before, &actual)?;
    ensure!(
        actual == *expected,
        "PATCH accepted but readback differs from the proposal. Reload before retrying.\n\nActual changes:\n{text}"
    );
    Ok(text)
}

pub async fn apply(
    client: &Client,
    node: &Node,
    collection: &str,
    id: &str,
    before: &Value,
    patch: &Value,
) -> Result<String> {
    ensure!(!node.readonly, "Cannot edit documents on a read-only node");
    let changes = changes(before, patch)?;
    ensure!(
        before["_docID"] == id,
        "Reviewed document ID does not match the target"
    );
    let target = Target::prepare(client, node, collection, id, &changes).await?;
    // Optimistic check, not an atomic compare-and-swap. Reuse the same API and
    // projection for readback and never replay the PATCH, even on a 404.
    ensure!(
        target.read(client, node).await? == *before,
        "Document changed since review. Reload before editing."
    );
    let url = format!(
        "{}/api/{}/collections/{collection}/document/{id}",
        node.url, target.api
    );
    let response = client
        .patch(url)
        .json(&changes)
        .send()
        .await
        .context("PATCH outcome unknown. Reload the document before retrying.")?;
    if !response.status().is_success() {
        json(response)
            .await
            .context("PATCH failed. Check the document before retrying.")?;
    }
    // Successful PATCH responses have no body.
    let after = target
        .read(client, node)
        .await
        .context("PATCH accepted but readback failed. Reload the document before retrying.")?;
    readback(before, &changes, &after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_or_reserved_keys_reject_the_entire_edit() {
        let before = json!({"_docID":"abc", "title":"Old", "_ownerID":"def"});
        for patch in [
            json!([{"title":"New"}]),
            json!({}),
            json!({"title":"Old"}),
            json!({"title":"New", "_docID":"abc"}),
            json!({"title":"New", "_ownerID":null}),
            json!({"title":"New", "missing":null}),
        ] {
            assert!(preview(&before, &patch).is_err());
        }
    }

    #[test]
    fn diff_shows_whole_replacements_and_omits_unchanged_values() {
        let before = json!({"_docID":"abc", "title":"keep", "meta":{"old":1}, "notes":"clear"});
        let patch = json!({"title":"keep", "meta":{"new":2}, "notes":null});
        let proposed = preview(&before, &patch).unwrap();
        assert!(!proposed.contains("title"));
        assert!(proposed.contains(r#"- {"old":1}"#));
        assert!(proposed.contains(r#"+ {"new":2}"#));
        assert!(proposed.contains("+ null"));
        let after = json!({"_docID":"abc", "title":"keep", "meta":{"new":2}, "notes":null});
        assert_eq!(
            readback(&before, &changes(&before, &patch).unwrap(), &after).unwrap(),
            proposed
        );
    }

    #[test]
    fn reject_counter_increments_and_incomplete_or_ambiguous_reads() {
        let schema = json!({"Fields":[
            {"Name":"_docID","Kind":1,"Typ":0},
            {"Name":"tags","Kind":21,"Typ":1},
            {"Name":"views","Kind":4,"Typ":4},
            {"Name":"related","Kind":{"Array":true},"Typ":0}
        ]});
        let before = json!({"_docID":"abc","tags":["a"],"views":8});
        let counter = json!({"views":9});
        let edit = changes(&before, &counter).unwrap();
        assert!(Target::from_schema("v1", "Book", "abc", &schema, &edit).is_err());

        let patch = json!({"tags":["b"]});
        let edit = changes(&before, &patch).unwrap();
        let target = Target::from_schema("v1", "Book", "abc", &schema, &edit).unwrap();
        assert_eq!(target.single(json!({"Book":[before]})).unwrap(), before);
        for result in [
            json!({"Book":[]}),
            json!({"Book":[before,before]}),
            json!({"Book":[{"_docID":"abc","views":8}]}),
            json!({"Book":[{"_docID":"xyz","tags":["a"],"views":8}]}),
        ] {
            assert!(target.single(result).is_err());
        }
    }

    #[test]
    fn readback_does_not_claim_success_for_partial_or_concurrent_changes() {
        let before = json!({"_docID":"abc", "title":"Old", "rank":1});
        let patch = json!({"title":"New", "rank":2});
        let expected = changes(&before, &patch).unwrap();
        assert!(readback(&before, &expected, &before).is_err());
        let partial = json!({"_docID":"abc", "title":"New", "rank":1});
        assert!(readback(&before, &expected, &partial).is_err());
        let other = json!({"_docID":"abc", "title":"Concurrent", "rank":2});
        let err = readback(&before, &expected, &other)
            .unwrap_err()
            .to_string();
        assert!(err.contains("Concurrent"));
    }
}
