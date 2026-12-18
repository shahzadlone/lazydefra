use std::collections::BTreeMap;
use std::fmt::{self, Write};

use super::*;

// Only send fields shown in the diff. Even writing an unchanged value can create
// a new commit or overwrite a concurrent edit.
pub(super) type Changes<'a> = BTreeMap<&'a str, &'a Value>;

fn field_name(name: &str) -> Result<()> {
    ensure!(
        identifier(name) && !name.starts_with('_'),
        "Invalid or reserved field: {name:?}"
    );
    Ok(())
}

pub(super) fn changes<'a>(before: &Value, patch: &'a Value) -> Result<Changes<'a>> {
    ensure!(
        before["_docID"].as_str().is_some_and(document_id),
        "Missing or invalid document ID"
    );
    let mut changes = Changes::new();
    for (name, value) in patch
        .as_object()
        .context("Enter a JSON object of field values")?
    {
        field_name(name)?;
        let old = before
            .get(name)
            .with_context(|| format!("Unknown field: {name}"))?;
        if value != old {
            changes.insert(name.as_str(), value);
        }
    }
    Ok(changes)
}

pub(super) fn write_diff(text: &mut String, before: &Value, changes: &Changes<'_>) -> Result<()> {
    ensure!(!changes.is_empty(), "No changes to apply");
    for (name, value) in changes {
        writeln!(text, "{name}:\n- {}\n+ {value}", before[*name])?;
    }
    Ok(())
}

fn diff(before: &Value, changes: &Changes<'_>) -> Result<String> {
    let mut text = String::new();
    write_diff(&mut text, before, changes)?;
    Ok(text)
}

pub fn preview(before: &Value, patch: &Value) -> Result<String> {
    diff(before, &changes(before, patch)?)
}

// REST GET omits lists on both supported nodes. Select all stored values via
// GraphQL, including relation IDs but not the related documents themselves.
pub(super) struct Target<'a> {
    api: &'static str,
    collection: &'a str,
    pub(super) fields: BTreeMap<&'a str, &'a Value>,
}

impl<'a> Target<'a> {
    pub(super) fn from_schema(
        api: &'static str,
        collection: &'a str,
        schema: &'a Value,
    ) -> Result<Self> {
        ensure!(identifier(collection), "Invalid collection name");
        let mut fields = BTreeMap::new();
        for field in schema["Fields"]
            .as_array()
            .context("Missing collection fields")?
        {
            if field["Kind"].is_object() || field["Name"] == "_docID" {
                continue;
            }
            let name = field["Name"]
                .as_str()
                .filter(|s| identifier(s))
                .context("Invalid field name in schema")?;
            ensure!(field["Kind"].is_u64(), "Unknown field kind for {name}");
            ensure!(
                fields.insert(name, field).is_none(),
                "Duplicate field {name}"
            );
        }
        Ok(Self {
            api,
            collection,
            fields,
        })
    }

    pub(super) fn validate(&self, values: &Value) -> Result<()> {
        for (name, value) in values
            .as_object()
            .context("Enter a JSON object of field values")?
        {
            field_name(name)?;
            let field = self
                .fields
                .get(name.as_str())
                .with_context(|| format!("Unknown or non-stored field: {name}"))?;
            // PATCHing a counter with 3 increments it by 3, not a replacement.
            ensure!(
                field["Typ"] == 1,
                "{name} is not a last-write-wins field; cannot replace its value"
            );
            ensure!(
                compatible(field["Kind"].as_u64().unwrap(), value),
                "Invalid value for {name} (field kind {})",
                field["Kind"]
            );
        }
        Ok(())
    }

    pub(super) fn snapshot<'r>(&self, row: &'r Value) -> Result<&'r str> {
        let id = row["_docID"]
            .as_str()
            .filter(|id| document_id(id))
            .context("Missing or invalid document ID")?;
        ensure!(
            row.as_object()
                .is_some_and(|obj| obj.len() == self.fields.len() + 1
                    && self.fields.keys().all(|name| obj.contains_key(*name))),
            "Incomplete document response"
        );
        Ok(id)
    }

    pub(super) async fn read(&self, client: &Client, node: &Node, id: &str) -> Result<Value> {
        ensure!(document_id(id), "Invalid document ID");
        let mut query = format!("query {{ {}(docID: \"{id}\") {{ _docID", self.collection);
        for name in self.fields.keys() {
            write!(query, " {name}")?;
        }
        query.push_str(" } }");
        let response = execute(client, node, self.api, &query).await?;
        self.single(id, query_data(response)?)
    }

    fn single(&self, id: &str, mut data: Value) -> Result<Value> {
        let rows = data
            .get_mut(self.collection)
            .and_then(Value::as_array_mut)
            .context("Missing document results")?;
        ensure!(!rows.is_empty(), "Document not found");
        let [row] = rows.as_mut_slice() else {
            bail!("Expected exactly one document")
        };
        ensure!(
            self.snapshot(row)? == id,
            "Document ID missing or different from the requested ID"
        );
        Ok(row.take())
    }

    pub(super) async fn unchanged(
        &self,
        client: &Client,
        node: &Node,
        id: &str,
        before: &Value,
    ) -> Result<(), Failure> {
        // Optimistic check, not an atomic compare-and-swap.
        let current = self
            .read(client, node, id)
            .await
            .context("Could not recheck document; reload before editing")
            .map_err(Failure::Refused)?;
        if current != *before {
            return Err(Failure::Stale(
                "Document changed since review. Reload before editing.",
            ));
        }
        Ok(())
    }

    pub(super) fn url(&self, node: &Node, id: &str) -> String {
        format!(
            "{}/api/{}/collections/{}/document/{id}",
            node.url, self.api, self.collection
        )
    }

    pub(super) async fn patch(
        &self,
        client: &Client,
        node: &Node,
        id: &str,
        before: &Value,
        changes: &Changes<'_>,
    ) -> Result<(), Failure> {
        self.unchanged(client, node, id, before).await?;
        submit(client.patch(self.url(node, id)).json(changes)).await?;
        // Successful PATCH responses have no body. Reuse the same projection.
        let after = self
            .read(client, node, id)
            .await
            .context("PATCH readback failed. Reload before retrying.")
            .map_err(Failure::Unverified)?;
        readback(before, changes, &after).map_err(Failure::Unverified)?;
        Ok(())
    }
}

// ScalarKind and ScalarArrayKind share the numeric wire format. The server
// still validates formats (e.g. dates), constraints and permissions.
pub(super) fn compatible(kind: u64, value: &Value) -> bool {
    if value.is_null() {
        return matches!(kind, 2..=14 | 18..=22 | 30..=31);
    }
    match kind {
        2 | 15 => value.is_boolean(),
        4 | 23 => value.is_i64(),
        6 | 8 | 24 | 25 => value.is_number(),
        10 | 11 | 13 | 26..=28 => value.is_string(),
        14 | 29 => true,
        _ => {
            let element = match kind {
                3 => 15,
                5 => 23,
                7 => 24,
                9 => 25,
                12 => 26,
                30 => 27,
                18 => 2,
                19 => 4,
                20 => 6,
                21 => 11,
                22 => 8,
                31 => 10,
                _ => return false,
            };
            value
                .as_array()
                .is_some_and(|list| list.iter().all(|v| compatible(element, v)))
        }
    }
}

pub async fn document(client: &Client, node: &Node, collection: &str, id: &str) -> Result<Value> {
    ensure!(document_id(id), "Invalid document ID");
    let (api, definition) = schema(client, node, collection).await?;
    Target::from_schema(api, collection, &definition)?
        .read(client, node, id)
        .await
}

#[derive(Debug)]
pub(super) enum Failure {
    Refused(anyhow::Error),
    Stale(&'static str),
    Unknown(anyhow::Error),
    Unverified(anyhow::Error),
}

impl Failure {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Refused(_) => "refused",
            Self::Stale(_) => "refused (stale)",
            Self::Unknown(_) => "outcome unknown",
            Self::Unverified(_) => "accepted but unverified",
        }
    }

    pub(super) fn reason(&self) -> &dyn fmt::Display {
        match self {
            Self::Refused(e) | Self::Unknown(e) | Self::Unverified(e) => e,
            Self::Stale(reason) => reason,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.label(), self.reason())?;
        if matches!(self, Self::Unknown(_)) {
            write!(f, ". Inspect before retrying.")?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}

pub(super) async fn submit(request: reqwest::RequestBuilder) -> Result<Response, Failure> {
    let response = request
        .send()
        .await
        .map_err(|e| Failure::Unknown(e.into()))?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let mut remaining = MAX_BODY;
    let error = body(response, &mut remaining)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let message = anyhow::anyhow!("HTTP {status}");
    Err(if refused(status, &error) {
        Failure::Refused(message)
    } else {
        Failure::Unknown(message)
    })
}

// An explicit commit outcome takes priority over status codes. Older nodes
// return no outcome; a timeout or 5xx alone cannot establish a refusal.
pub(super) fn refused(status: StatusCode, error: &Value) -> bool {
    if let Some(outcome) = error.get("outcome") {
        return outcome == "aborted";
    }
    if let Some(errors) = error["errors"].as_array()
        && errors
            .iter()
            .any(|e| e["extensions"].get("outcome").is_some())
    {
        return errors
            .iter()
            .all(|e| e["extensions"]["outcome"] == "aborted");
    }
    status.is_client_error() && status != StatusCode::REQUEST_TIMEOUT
}

fn readback<'a>(before: &Value, expected: &Changes<'_>, after: &'a Value) -> Result<Changes<'a>> {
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
    ensure!(
        actual == *expected,
        "PATCH accepted but readback differs from the proposal. Reload before retrying.\n\nActual changes:\n{}",
        diff(before, &actual)?
    );
    Ok(actual)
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
    ensure!(!changes.is_empty(), "No changes to apply");
    let (api, definition) = schema(client, node, collection).await?;
    let target = Target::from_schema(api, collection, &definition)?;
    target.validate(patch)?;
    target.patch(client, node, id, before, &changes).await?;
    diff(before, &changes)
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
        let expected = changes(&before, &patch).unwrap();
        let actual = readback(&before, &expected, &after).unwrap();
        assert_eq!(diff(&before, &actual).unwrap(), proposed);
    }

    #[test]
    fn explicit_write_outcomes_override_http_status() {
        assert!(refused(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"outcome":"aborted"})
        ));
        assert!(!refused(
            StatusCode::BAD_REQUEST,
            &json!({"outcome":"indeterminate"})
        ));
        assert!(!refused(StatusCode::REQUEST_TIMEOUT, &Value::Null));
        assert!(!refused(
            StatusCode::OK,
            &json!({"errors":[{"extensions":{"outcome":"aborted"}},{"message":"unknown"}]})
        ));
    }

    #[test]
    fn replacement_types_distinguish_lists_and_nullable_elements() {
        assert!(compatible(21, &json!(["a", null])));
        assert!(!compatible(12, &json!(["a", null])));
        assert!(!compatible(21, &json!(["a", 2])));
        assert!(!compatible(11, &json!(["a"])));
        assert!(!compatible(23, &Value::Null));
        assert!(compatible(4, &Value::Null));
        assert!(!compatible(4, &json!(1.2)));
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
        let target = Target::from_schema("v1", "Book", &schema).unwrap();
        assert!(target.validate(&counter).is_err());
        target.validate(&json!({"tags":["b"]})).unwrap();
        assert_eq!(
            target.single("abc", json!({"Book":[before]})).unwrap(),
            before
        );
        for result in [
            json!({"Book":[]}),
            json!({"Book":[before,before]}),
            json!({"Book":[{"_docID":"abc","views":8}]}),
            json!({"Book":[{"_docID":"abc","views":8,"wrong":null}]}),
            json!({"Book":[{"_docID":"xyz","tags":["a"],"views":8}]}),
        ] {
            assert!(target.single("abc", result).is_err());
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
