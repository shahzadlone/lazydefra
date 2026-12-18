use std::fmt::Write as _;

use super::*;

pub const PAGE_SIZE: usize = 10;

#[derive(Debug)]
pub struct Page {
    pub rows: Vec<Value>,
    pub more: bool,
}

fn page_query(collection: &str, schema: &Value, offset: usize, search: &str) -> Result<String> {
    let fields = schema["Fields"]
        .as_array()
        .context("Missing collection fields")?;
    let scalars = fields.iter().filter_map(|field| {
        let name = field["Name"].as_str()?;
        let kind = field["Kind"].as_u64()?;
        // DefraDB's ScalarKind and ScalarArrayKind share the numeric wire format.
        // Generated relation IDs (kind 1) would sort before the title and
        // fill a narrow row. They remain available on the full document.
        let scalar = matches!(kind, 2 | 4 | 6 | 8 | 10 | 11 | 13..=15 | 23..=29);
        (scalar && name != "_docID" && identifier(name)).then_some((name, kind))
    });
    // Search all String and String! fields, not just the eight shown in the page.
    let mut strings = scalars
        .clone()
        .filter_map(|(name, kind)| matches!(kind, 11 | 26).then_some(name))
        .peekable();
    let mut query = String::from("query");
    if !search.is_empty() && strings.peek().is_some() {
        // Share one encoded pattern across fields; % is DefraDB's wildcard.
        let pattern = serde_json::to_string(&format!("%{search}%"))?;
        write!(query, "($text: String = {pattern})")?;
    }
    write!(
        query,
        " {{ {collection}(limit: {}, offset: {offset}, order: {{_docID: ASC}}",
        PAGE_SIZE + 1
    )?;
    if !search.is_empty() {
        let id = serde_json::to_string(search)?;
        write!(query, ", filter: {{_or: [{{_docID: {{_eq: {id}}}}}")?;
        for name in strings {
            write!(query, ", {{{name}: {{_ilike: $text}}}}")?;
        }
        query.push_str("]}");
    }
    query.push_str(") { _docID");
    for (name, _) in scalars.take(8) {
        query.push(' ');
        query.push_str(name);
    }
    query.push_str(" } }");
    Ok(query)
}

fn query_rows(response: Value, name: &str) -> Result<Vec<Value>> {
    query_data(response)?
        .get_mut(name)
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .with_context(|| format!("Expected an array for {name}"))
}

fn documents(mut rows: Vec<Value>) -> Result<Page> {
    let more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    ensure!(
        rows.iter()
            .all(|row| row["_docID"].as_str().is_some_and(document_id)),
        "Missing or invalid document ID"
    );
    Ok(Page { rows, more })
}

pub async fn page(
    client: &Client,
    node: &Node,
    collection: &str,
    offset: usize,
    search: &str,
) -> Result<Page> {
    let (api, schema) = schema(client, node, collection).await?;
    let query = page_query(collection, &schema, offset, search)?;
    let response = execute(client, node, api, &query).await?;
    documents(query_rows(response, collection)?)
}

fn pretty_list(rows: &[Value], empty: &str) -> Result<String> {
    if rows.is_empty() {
        return Ok(empty.into());
    }
    Ok(serde_json::to_string_pretty(rows)?)
}

pub async fn indexes(client: &Client, node: &Node, collection: &str) -> Result<String> {
    ensure!(identifier(collection), "Invalid GraphQL collection name");
    let (_, indexes) = get(client, node, &format!("collections/{collection}/indexes")).await?;
    pretty_list(
        indexes.as_array().context("Expected a list of indexes")?,
        "No indexes for this collection",
    )
}

pub async fn history(client: &Client, node: &Node, collection: &str, id: &str) -> Result<String> {
    ensure!(document_id(id), "Invalid document ID");
    let (api, schema) = schema(client, node, collection).await?;
    let collection_id = schema["CollectionID"]
        .as_str()
        .context("Missing collection ID")?;
    let query = format!(
        "query {{ _commits(docID: {}, limit: 50, order: {{height: DESC}}) \
         {{ cid docID fieldName height collectionID }} }}",
        serde_json::to_string(id)?
    );
    let response = execute(client, node, api, &query).await?;
    let commits = query_rows(response, "_commits")?;
    // _commits is a global query, not a child of the selected collection.
    ensure!(
        commits
            .iter()
            .all(|commit| commit["docID"] == id && commit["collectionID"] == collection_id),
        "Commit history does not match the selected document"
    );
    pretty_list(&commits, "No commits for this document")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn search_keeps_user_text_in_string_literals_and_untrusted_fields_out() {
        let schema = json!({"Fields": [
            {"Name": "_docID", "Kind": 1},
            {"Name": "author", "Kind": {"CollectionID": "abc", "Array": false}},
            {"Name": "_authorID", "Kind": 1},
            {"Name": "x } } mutation { delete_Book { _docID", "Kind": 11},
            {"Name": "tags", "Kind": 21},
            {"Name": "title", "Kind": 11},
            {"Name": "count", "Kind": 4}
        ]});
        let query = page_query("Book", &schema, 10, "a\"\\\nb").unwrap();
        assert!(query.contains(r#""%a\"\\\nb%""#));
        assert!(query.contains(r#"_docID: {_eq: "a\"\\\nb"}"#));
        assert!(query.contains("title: {_ilike: $text}"));
        assert!(!query.contains("mutation"));
        assert!(!query.contains("count: "));
        assert!(query.ends_with("{ _docID title count } }"));
    }

    #[test]
    fn search_includes_unprojected_strings_and_works_with_no_strings() {
        let mut fields: Vec<_> = (0..8)
            .map(|i| json!({"Name": format!("n{i}"), "Kind": 4}))
            .collect();
        let query = page_query("Book", &json!({"Fields": fields}), 0, "abc").unwrap();
        assert!(query.contains(r#"_docID: {_eq: "abc"}"#));
        assert!(!query.contains("$text"));
        fields.push(json!({"Name": "title", "Kind": 26}));
        let query = page_query("Book", &json!({"Fields": fields}), 0, "abc").unwrap();
        assert!(query.contains("title: {_ilike: $text}"));
        assert!(query.ends_with("{ _docID n0 n1 n2 n3 n4 n5 n6 n7 } }"));
    }

    #[test]
    fn pagination_hides_the_lookahead_and_rejects_unselectable_rows() {
        let rows = (0..=PAGE_SIZE)
            .map(|i| json!({"_docID": format!("id-{i}")}))
            .collect();
        let page = documents(rows).unwrap();
        assert!(page.more);
        assert_eq!(page.rows.len(), PAGE_SIZE);
        assert_eq!(page.rows[0]["_docID"], "id-0");
        assert!(!documents(page.rows).unwrap().more);
        assert!(documents(vec![json!({"_docID": "../other"})]).is_err());
        assert!(documents(vec![json!({"title": "Missing ID"})]).is_err());
    }
}
