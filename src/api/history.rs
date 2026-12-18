mod graph;
mod proof;
mod states;

use super::*;
use heads::take_cid;
use std::{collections::BTreeSet, fmt::Write as _};

const LIMIT: usize = 64;

pub struct Commit {
    pub cid: String,
    pub version: String,
    pub height: u64,
    pub parents: Vec<String>,
    pub fields: Vec<Field>,
    pub head: bool,
}

pub struct Field {
    pub name: String,
    pub cid: String,
    pub height: u64,
}

pub struct History {
    pub collection: String,
    pub id: String,
    pub commits: Vec<Commit>,
    pub graph: graph::Graph,
    api: &'static str,
    definition: Value,
    heads: BTreeSet<String>,
}

fn data(response: Value) -> Result<Value> {
    let warnings = &response["extensions"]["warnings"];
    ensure!(
        warnings.is_null() || warnings.as_array().is_some_and(Vec::is_empty),
        "Incomplete history: GraphQL warnings"
    );
    query_data(response)
}

fn height(row: &Value) -> Result<u64> {
    row["height"]
        .as_u64()
        .filter(|h| *h > 0)
        .context("Invalid commit height")
}

fn commit(
    mut row: Value,
    id: &str,
    collection_id: &str,
    heads: &BTreeSet<String>,
) -> Result<Commit> {
    ensure!(
        row["docID"] == id && row["collectionID"] == collection_id && row["fieldName"] == "_C",
        "Commit belongs to another document, collection or field"
    );
    let cid = take_cid(&mut row["cid"]).context("Invalid commit CID")?;
    let version =
        take_cid(&mut row["collectionVersionId"]).context("Invalid collection version")?;
    let links = row["heads"].as_array_mut().context("Missing parent list")?;
    ensure!(links.len() <= LIMIT, "Too many parents");
    let mut parents = Vec::with_capacity(links.len());
    for link in links {
        let parent = link
            .get_mut("cid")
            .and_then(take_cid)
            .context("Invalid parent CID")?;
        ensure!(!parents.contains(&parent), "Duplicate parent CID");
        parents.push(parent);
    }
    let links = row["links"].as_array_mut().context("Missing field links")?;
    ensure!(
        links.len() <= 128,
        "More than 128 field links in one commit"
    );
    let mut fields = Vec::with_capacity(links.len());
    for link in links {
        let name = link["fieldName"]
            .as_str()
            .filter(|s| identifier(s) && s.len() <= 256)
            .context("Missing or invalid field link")?
            .to_owned();
        fields.push(Field {
            name,
            cid: link
                .get_mut("cid")
                .and_then(take_cid)
                .context("Invalid field CID")?,
            height: height(link)?,
        });
    }
    fields.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    ensure!(
        fields.windows(2).all(|w| w[0].name != w[1].name),
        "Ambiguous field links"
    );
    Ok(Commit {
        head: heads.contains(&cid),
        cid,
        version,
        height: height(&row)?,
        parents,
        fields,
    })
}

async fn tips(
    client: &Client,
    node: &Node,
    api: &str,
    collection: &str,
    id: &str,
    collection_id: &str,
) -> Result<BTreeSet<String>> {
    let response = execute(client, node, api, &heads::head_query(collection, id)).await?;
    heads::heads(response, collection, id, collection_id)
}

pub async fn load(client: &Client, node: &Node, collection: String, id: String) -> Result<History> {
    ensure!(document_id(&id), "Invalid document ID");
    let (api, definition) = schema(client, node, &collection).await?;
    ensure!(definition["Name"] == collection, "Collection name mismatch");
    let collection_id = definition["CollectionID"]
        .as_str()
        .context("Missing collection ID")?;
    let query = format!(
        "query {{ _commits(docID: \"{id}\", filter: {{fieldName: {{_eq: \"_C\"}}}}, order: {{height: DESC}}, limit: {}) {{ cid height docID collectionID collectionVersionId fieldName heads {{cid}} links {{cid fieldName height}} }} }}",
        LIMIT + 1
    );
    // Read independently: a tip is not necessarily the tallest returned row.
    let (rows, heads) = tokio::try_join!(
        execute(client, node, api, &query),
        tips(client, node, api, &collection, &id, collection_id)
    )?;
    let Some(Value::Array(mut rows)) = data(rows)?.get_mut("_commits").map(Value::take) else {
        bail!("No commit list")
    };
    ensure!(!rows.is_empty(), "No visible history");
    let cropped = rows.len() > LIMIT;
    rows.truncate(LIMIT);
    let mut commits = rows
        .into_iter()
        .map(|row| commit(row, &id, collection_id, &heads))
        .collect::<Result<Vec<_>>>()?;
    commits.sort_unstable_by(|a, b| b.height.cmp(&a.height).then_with(|| a.cid.cmp(&b.cid)));
    ensure!(
        commits
            .iter()
            .map(|c| &c.cid)
            .collect::<BTreeSet<_>>()
            .len()
            == commits.len(),
        "Duplicate commit CID"
    );
    ensure!(
        commits.iter().filter(|c| c.head).count() == heads.len(),
        "Current heads outside the history window or changed during read; reopen history"
    );
    let graph = graph::Graph::build(&commits, cropped)?;
    Ok(History {
        collection,
        id,
        commits,
        graph,
        api,
        definition,
        heads,
    })
}

impl History {
    async fn proof(&self, client: &Client, node: &Node, index: usize) -> Result<proof::Proof> {
        let indices = self
            .graph
            .path(index)
            .context("Unverified: missing path from a current head")?;
        let path = indices
            .into_iter()
            .map(|i| &self.commits[i])
            .collect::<Vec<_>>();
        proof::inspect(client, node, &path).await
    }

    pub async fn evidence(&self, client: &Client, node: &Node, index: usize) -> Result<String> {
        let mut text = self.proof(client, node, index).await?.text;
        if !self.graph.complete {
            text.push_str("\nIncomplete graph · only this path was checked.");
        }
        Ok(text)
    }

    pub(super) async fn unchanged(&self, client: &Client, node: &Node) -> Result<()> {
        let current = tips(
            client,
            node,
            self.api,
            &self.collection,
            &self.id,
            self.definition["CollectionID"].as_str().unwrap(),
        )
        .await?;
        ensure!(
            current == self.heads,
            "Document heads changed; reopen Time Travel"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn incomplete_links_and_wrong_scope_are_not_genesis() {
        let cid = "bafyreictudcgnnw7yqrjq4ghdzt5imrem4tzo25fvgvn5pqkicso4xaj5q";
        let mut row = json!({"cid":cid,"docID":"id","collectionID":cid,"collectionVersionId":cid,"fieldName":"_C","height":1,"links":[]});
        let parse = |row| commit(row, "id", cid, &BTreeSet::new());
        assert!(parse(row.clone()).is_err());
        row["heads"] = json!([]);
        assert!(parse(row.clone()).unwrap().parents.is_empty());
        row["docID"] = json!("other");
        assert!(parse(row).is_err());
    }
}
