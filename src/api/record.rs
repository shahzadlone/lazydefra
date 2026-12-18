use super::{documents::Action, *};
use std::{borrow::Cow, sync::Arc};

pub struct Field {
    pub name: String,
    kind: u64,
    pub writable: bool,
}

impl Field {
    pub fn label(&self) -> Cow<'static, str> {
        schema_view::scalar_type(self.kind)
    }

    pub fn text(&self) -> bool {
        matches!(self.kind, 10 | 11 | 13 | 26..=28)
    }

    pub fn accepts(&self, value: &Value) -> bool {
        self.writable && edit::compatible(self.kind, value)
    }
}

pub struct Record {
    pub collection: String,
    pub fields: Vec<Field>,
    pub rows: Arc<Vec<Value>>,
}

// Use the complete document already opened by the user as the before-image.
// Page rows, in contrast, can omit fields and must be expanded before review.
pub enum Selection {
    Open(Value),
    Page(Vec<String>),
}

pub async fn load(
    client: &Client,
    node: &Node,
    collection: String,
    selection: Selection,
    action: Option<Action>,
) -> Result<Record> {
    ensure!(action.is_none() || !node.readonly, "Read-only profile");
    let (api, definition) = schema(client, node, &collection).await?;
    let target = edit::Target::from_schema(api, &collection, &definition)?;
    let mut fields = Vec::new();
    for (&name, field) in &target.fields {
        let kind = field["Kind"].as_u64().unwrap();
        let writable = !name.starts_with('_') && field["Typ"] == 1 && kind != 1;
        if writable || action != Some(Action::Create) {
            fields.push(Field {
                name: name.into(),
                kind,
                writable,
            });
        }
    }
    fields.sort_by_key(|field| !field.writable);
    let rows = match selection {
        Selection::Open(row) => vec![row],
        Selection::Page(ids) => {
            ensure!(ids.len() <= explore::PAGE_SIZE, "Select at most one page");
            let mut rows = Vec::with_capacity(ids.len());
            for id in ids {
                rows.push(target.read(client, node, &id).await?);
            }
            rows
        }
    };
    Ok(Record {
        collection,
        fields,
        rows: Arc::new(rows),
    })
}
