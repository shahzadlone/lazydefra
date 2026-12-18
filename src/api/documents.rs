use std::{collections::BTreeSet, fmt::Write as _, sync::Arc};

use super::edit::{Failure, Target};
use super::*;

const MAX_ID: usize = 256;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Action {
    Create,
    Update,
    Delete,
}

pub struct Review {
    pub text: String,
    name: String,
    url: String,
    api: &'static str,
    collection: String,
    pub(super) definition: Value,
    action: Action,
    rows: Arc<Vec<Value>>,
    values: Value,
}

pub async fn prepare(
    client: &Client,
    node: &Node,
    collection: &str,
    action: Action,
    rows: Arc<Vec<Value>>,
    values: Value,
) -> Result<Review> {
    ensure!(!node.readonly, "Cannot edit documents on a read-only node");
    ensure!(
        identifier(collection) && !collection.starts_with('_'),
        "Invalid or reserved collection name"
    );
    let fields = values
        .as_object()
        .context("Enter a JSON object of field values")?;
    if action == Action::Create {
        ensure!(rows.is_empty(), "Create takes no existing documents");
    } else {
        ensure!(
            (1..=explore::PAGE_SIZE).contains(&rows.len()),
            "Select one to ten documents"
        );
    }
    if action == Action::Delete {
        ensure!(fields.is_empty(), "Delete takes no field values");
    } else {
        ensure!(!fields.is_empty(), "Enter at least one field value");
    }
    let (api, definition) = schema(client, node, collection).await?;
    ensure!(
        definition["Name"] == collection
            && ["CollectionID", "VersionID"]
                .iter()
                .all(|key| definition[key].as_str().is_some_and(|id| !id.is_empty())),
        "Missing or mismatched collection identity"
    );
    let target = Target::from_schema(api, collection, &definition)?;
    target.validate(&values)?;
    let mut text = format!(
        "{action:?} {collection} · {} ({}) · {api}\n",
        node.name, node.url
    );
    render(&mut text, &target, action, &rows, &values)?;
    Ok(Review {
        text,
        name: node.name.clone(),
        url: node.url.clone(),
        api,
        collection: collection.to_owned(),
        definition,
        action,
        rows,
        values,
    })
}

fn render(
    text: &mut String,
    target: &Target<'_>,
    action: Action,
    rows: &[Value],
    values: &Value,
) -> Result<()> {
    let mut count = 0;
    if action == Action::Create {
        writeln!(text, "1 document · ID assigned by node")?;
        for (name, value) in values.as_object().unwrap() {
            writeln!(text, "+ {name}: {value}")?;
        }
    } else {
        writeln!(
            text,
            "Selected: {} · independent writes, not atomic",
            rows.len()
        )?;
        let mut seen = BTreeSet::new();
        for row in rows {
            let id = target.snapshot(row)?;
            ensure!(id.len() <= MAX_ID, "Document ID too long");
            ensure!(seen.insert(id), "Duplicate document ID: {id}");
            writeln!(text, "\n{id}")?;
            if action == Action::Delete {
                for (name, value) in row.as_object().unwrap() {
                    if name != "_docID" {
                        writeln!(text, "- {name}: {value}")?;
                    }
                }
            } else {
                let changes = edit::changes(row, values)?;
                if changes.is_empty() {
                    writeln!(text, "skipped (unchanged)")?;
                    continue;
                }
                edit::write_diff(text, row, &changes)?;
            }
            count += 1;
            ensure!(
                text.len() <= MAX_QUERY,
                "Review exceeds 256 KiB; select fewer documents or smaller values"
            );
        }
        ensure!(count > 0, "No changes to apply");
        writeln!(text, "\n{action:?}: {count} of {} selected", rows.len())?;
    }
    ensure!(
        text.len() <= MAX_QUERY && text.lines().all(|line| line.len() <= u16::MAX as usize),
        "Review exceeds 256 KiB or a line exceeds 65535 bytes; reduce the selection or values"
    );
    Ok(())
}

impl Review {
    pub async fn apply(self, client: &Client, node: &Node) -> Result<String> {
        ensure!(!node.readonly, "Cannot edit documents on a read-only node");
        ensure!(
            self.name == node.name && self.url == node.url,
            "Reviewed node has changed; prepare a new review"
        );
        let target = Target::from_schema(self.api, &self.collection, &self.definition)?;
        let mut report = format!(
            "{:?} {} · {} ({})\n",
            self.action, self.collection, self.name, self.url
        );
        if self.action == Action::Create {
            match self.create(client, node).await {
                Ok(id) => {
                    let result = target
                        .read(client, node, &id)
                        .await
                        .context("Could not read back the new document")
                        .and_then(|row| {
                            for (name, expected) in self.values.as_object().unwrap() {
                                ensure!(
                                    row.get(name) == Some(expected),
                                    "Readback differs for {name}"
                                );
                            }
                            Ok("verified")
                        })
                        .map_err(Failure::Unverified);
                    record(&mut report, &id, result)?;
                }
                Err(e) => record(&mut report, "new document", Err(e))?,
            }
        } else {
            for row in self.rows.iter() {
                let id = row["_docID"].as_str().unwrap(); // validated and immutable since review
                let result = self.apply_one(client, node, &target, id, row).await;
                record(&mut report, id, result)?;
            }
        }
        Ok(report)
    }

    async fn recheck(&self, client: &Client, node: &Node) -> Result<(), Failure> {
        let (api, current) = schema(client, node, &self.collection)
            .await
            .context("Could not recheck collection definition")
            .map_err(Failure::Refused)?;
        if api != self.api || current != self.definition {
            return Err(Failure::Stale("Collection or API changed since review"));
        }
        Ok(())
    }

    async fn apply_one(
        &self,
        client: &Client,
        node: &Node,
        target: &Target<'_>,
        id: &str,
        row: &Value,
    ) -> Result<&'static str, Failure> {
        if self.action == Action::Update {
            let changes = edit::changes(row, &self.values).map_err(Failure::Refused)?;
            if changes.is_empty() {
                return Ok("skipped (unchanged)");
            }
            self.recheck(client, node).await?;
            target.patch(client, node, id, row, &changes).await?;
        } else {
            self.recheck(client, node).await?;
            target.unchanged(client, node, id, row).await?;
            edit::submit(client.delete(target.url(node, id))).await?;
            // Empty reads can mean loss of visibility, not deletion. Require
            // a tombstone for precisely this ID, not just an absent row.
            let query = format!(
                "{{ {}(docID: \"{id}\", showDeleted: true) {{ _docID _deleted }} }}",
                self.collection
            );
            execute(client, node, self.api, &query)
                .await
                .and_then(|response| deleted(response, &self.collection, id))
                .context("Could not confirm the deleted document")
                .map_err(Failure::Unverified)?;
        }
        Ok("verified")
    }

    async fn create(&self, client: &Client, node: &Node) -> Result<String, Failure> {
        self.recheck(client, node).await?;
        add(client, node, self.api, &self.collection, &self.values).await
    }
}

pub(super) async fn add(
    client: &Client,
    node: &Node,
    api: &str,
    name: &str,
    values: &Value,
) -> Result<String, Failure> {
    if node.readonly {
        return Err(Failure::Refused(anyhow::anyhow!("Read-only profile")));
    }
    // Release REST creates return an empty body. A single GraphQL add on
    // both servers gives us the ID without guessing from matching values.
    #[derive(Serialize)]
    struct Add<'a> {
        query: String,
        variables: Input<'a>,
    }
    #[derive(Serialize)]
    struct Input<'a> {
        input: [&'a Value; 1],
    }
    let request = client.post(format!("{}/api/{api}/graphql", node.url)).json(&Add {
            query: format!("mutation Add($input: [{name}MutationInputArg!]!) {{ add_{name}(input: $input) {{ _docID }} }}"),
            variables: Input { input: [values] },
        });
    let response = json(edit::submit(request).await?)
        .await
        .map_err(Failure::Unknown)?;
    created(response, name)
}

fn created(response: Value, collection: &str) -> Result<String, Failure> {
    let aborted = edit::refused(StatusCode::OK, &response);
    let data = query_data(response)
        .context("Create did not return a successful GraphQL result")
        .map_err(|e| {
            if aborted {
                Failure::Refused(e)
            } else {
                Failure::Unknown(e)
            }
        })?;
    if let Some([row]) = data[format!("add_{collection}")]
        .as_array()
        .map(Vec::as_slice)
        && let Some(id) = row["_docID"]
            .as_str()
            .filter(|id| id.len() <= MAX_ID && document_id(id))
    {
        return Ok(id.to_owned());
    }
    Err(Failure::Unverified(anyhow::anyhow!(
        "Expected one created document ID"
    )))
}

fn deleted(response: Value, collection: &str, id: &str) -> Result<()> {
    let data = query_data(response)?;
    ensure!(
        matches!(data[collection].as_array().map(Vec::as_slice), Some([row]) if row["_docID"] == id && row["_deleted"] == true),
        "Deletion not confirmed for this ID"
    );
    Ok(())
}

fn record(report: &mut String, id: &str, result: Result<&str, Failure>) -> Result<()> {
    match result {
        Ok(status) => writeln!(report, "{status}: {id}")?,
        Err(error) => {
            writeln!(report, "{}: {id}", error.label())?;
            // Don't include full readback diffs or raw server errors here.
            let detail = error.reason().to_string();
            writeln!(
                report,
                "  {:.256}",
                detail.lines().next().unwrap_or_default()
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn review_counts_only_writes_and_never_infers_bulk_targets() {
        let schema = json!({"Fields":[{"Name":"title","Kind":11,"Typ":1}]});
        let target = Target::from_schema("v1", "Book", &schema).unwrap();
        let rows = [
            json!({"_docID":"a","title":"new"}),
            json!({"_docID":"b","title":"old"}),
        ];
        let mut text = String::new();
        render(
            &mut text,
            &target,
            Action::Update,
            &rows,
            &json!({"title":"new"}),
        )
        .unwrap();
        assert!(text.contains("a\nskipped (unchanged)"));
        assert!(text.contains("b\ntitle:\n- \"old\"\n+ \"new\""));
        assert!(text.contains("Update: 1 of 2 selected"));
        let duplicate = [rows[0].clone(), rows[0].clone()];
        assert!(
            render(
                &mut String::new(),
                &target,
                Action::Delete,
                &duplicate,
                &json!({})
            )
            .is_err()
        );
        let too_big = [json!({"_docID":"a","title":"x".repeat(MAX_QUERY)})];
        assert!(
            render(
                &mut String::new(),
                &target,
                Action::Delete,
                &too_big,
                &json!({})
            )
            .is_err()
        );
    }

    #[test]
    fn receipts_require_a_single_unambiguous_id_and_positive_deletion_evidence() {
        let row = json!({"_docID":"abc","_deleted":true});
        assert!(deleted(json!({"data":{"Book":[row]}}), "Book", "abc").is_ok());
        for list in [
            json!([]),
            json!([row, row]),
            json!([{"_docID":"abc","_deleted":false}]),
            json!([{"_docID":"other","_deleted":true}]),
        ] {
            assert!(deleted(json!({"data":{"Book":list}}), "Book", "abc").is_err());
        }
        let partial = json!({"data":{"add_Book":[row]},"errors":[{"message":"interrupted"}]});
        assert!(matches!(created(partial, "Book"), Err(Failure::Unknown(_))));
        for list in [json!([]), json!([row, row]), json!([{"_docID":"../other"}])] {
            assert!(matches!(
                created(json!({"data":{"add_Book":list}}), "Book"),
                Err(Failure::Unverified(_))
            ));
        }
    }
}
