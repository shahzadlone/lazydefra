use std::fmt::Write as _;

use super::{schema_view::Relation, *};

const MAX_LINKS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub field: String,
    pub collection: String,
    pub id: String,
}

pub async fn links(client: &Client, node: &Node, collection: &str, id: &str) -> Result<Vec<Link>> {
    ensure!(identifier(collection), "Invalid collection name");
    ensure!(document_id(id), "Invalid document ID");
    let catalog = studio::catalog(client, node).await?;
    let relations = schema_view::relations(&catalog, collection)?;
    if relations.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = format!("query {{ {collection}(docID: \"{id}\", limit: 1) {{ _docID");
    for relation in &relations {
        write!(query, " {}", relation.field)?;
        if relation.many {
            // Ask for one extra so a partial list is never presented as complete.
            write!(query, "(limit: {}, order: {{_docID: ASC}})", MAX_LINKS + 1)?;
        }
        query.push_str(" { _docID }");
    }
    query.push_str(" } }");
    let data = query_data(execute(client, node, catalog.api, &query).await?)?;
    decode_links(&data[collection], id, &relations)
}

fn decode_links(rows: &Value, id: &str, relations: &[Relation<'_>]) -> Result<Vec<Link>> {
    let [row] = rows
        .as_array()
        .context("Missing document result")?
        .as_slice()
    else {
        bail!("Expected one visible source document");
    };
    ensure!(row["_docID"] == id, "Wrong source document");
    let mut links = Vec::new();
    // The same collection and field names may be repeated across many output rows.
    let mut remaining = MAX_BODY;
    for &Relation {
        field,
        target,
        many,
    } in relations
    {
        let value = row
            .get(field)
            .with_context(|| format!("Missing relation {field}"))?;
        let documents = if many {
            let list = value
                .as_array()
                .with_context(|| format!("Expected a list for {field}"))?;
            ensure!(
                list.len() <= MAX_LINKS,
                "More than {MAX_LINKS} links in {field}; use GraphQL to page this relation"
            );
            list.as_slice()
        } else if value.is_null() {
            continue;
        } else {
            std::slice::from_ref(value)
        };
        for document in documents {
            let id = document["_docID"]
                .as_str()
                .filter(|id| document_id(id))
                .with_context(|| format!("Missing or invalid document ID in {field}"))?;
            remaining = remaining
                .checked_sub(field.len() + target.len() + id.len())
                .context("Relation list exceeds 2 MiB")?;
            links.push(Link {
                field: field.to_owned(),
                collection: target.to_owned(),
                id: id.to_owned(),
            });
        }
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn absent_or_invalid_relations_are_not_empty_links() {
        let fields = [Relation {
            field: "author",
            target: "Author",
            many: false,
        }];
        let decode = |row: Value| decode_links(&json!([row]), "book", &fields);
        assert!(
            decode(json!({"_docID":"book", "author":null}))
                .unwrap()
                .is_empty()
        );
        assert!(decode(json!({"_docID":"book"})).is_err());
        assert!(decode(json!({"_docID":"book", "author":{"_docID":"../bad"}})).is_err());
        assert!(decode(json!({"_docID":"other", "author":null})).is_err());
    }

    #[test]
    fn refuses_partial_inverse_list() {
        let fields = [Relation {
            field: "books",
            target: "Book",
            many: true,
        }];
        let mut books = (0..=MAX_LINKS)
            .map(|n| json!({"_docID":format!("book-{n}")}))
            .collect::<Vec<_>>();
        let decode = |books: &[Value]| {
            decode_links(
                &json!([{"_docID":"author", "books":books}]),
                "author",
                &fields,
            )
        };
        assert!(decode(&books).is_err());
        books.pop();
        let links = decode(&books).unwrap();
        assert_eq!(links.len(), MAX_LINKS);
        assert_eq!(links[0].collection, "Book");
        assert_eq!(links[0].id, "book-0");
    }
}
