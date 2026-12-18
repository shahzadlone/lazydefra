use std::fmt::Write as _;

use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Vector,
    Text,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Vector => "COSINE similarity",
            Self::Text => "BM25 (positive scores only)",
        }
    }
}

pub struct Search {
    kind: Kind,
    collection: String,
    field: String,
    limit: usize,
    selection: String,
}

const EXPLAIN: &str = "query @explain(type: execute)";

impl Search {
    pub fn parse(kind: Kind, input: &str) -> Result<Self> {
        ensure!(input.len() <= 60 * 1024, "Search input exceeds 60 KiB");
        let mut lines = input.lines();
        let mut header = lines.next().unwrap_or_default().split_whitespace();
        let (Some(collection), Some(field)) = (header.next(), header.next()) else {
            bail!("First line: Collection field [limit]");
        };
        ensure!(
            identifier(collection) && identifier(field),
            "Invalid GraphQL collection or field name"
        );
        let limit = header
            .next()
            .unwrap_or("10")
            .parse()
            .context("Expected a limit of 1–50")?;
        ensure!(
            header.next().is_none() && (1..=50).contains(&limit),
            "First line: Collection field [limit of 1–50]"
        );
        let value = lines.next().unwrap_or_default().trim();
        ensure!(
            !value.is_empty() && lines.next().is_none(),
            "Enter the search value on the second line only"
        );
        let (score, filter) = match kind {
            Kind::Vector => {
                // The release requires a literal list, not a variable in `vector:`.
                let vector: Vec<f64> = serde_json::from_str(value)
                    .context("Expected a JSON array of finite numbers")?;
                ensure!(
                    vector.iter().any(|&x| x != 0.0),
                    "COSINE requires a nonzero embedding"
                );
                let vector = serde_json::to_string(&vector)?;
                (
                    format!("SIMILARITY({field}: {{vector: {vector}, metric: COSINE}})"),
                    "",
                )
            }
            Kind::Text => {
                let text = serde_json::to_string(value)?;
                (
                    format!(r#"BM25(query: {text}, fields: ["{field}"])"#),
                    ", filter: {_alias: {score: {_gt: 0}}}",
                )
            }
        };
        let selection = format!(
            "{{ {collection}(limit: {limit}{filter}, order: {{_alias: {{score: DESC}}}}) \
             {{ _docID value: {field} score: {score} }} }}"
        );
        ensure!(
            selection.len() + EXPLAIN.len() < u16::MAX as usize,
            "Encoded query exceeds 65,535 bytes; shorten the search value"
        );
        Ok(Self {
            kind,
            collection: collection.into(),
            field: field.into(),
            limit,
            selection,
        })
    }

    pub fn preview(&self) -> String {
        format!(
            "{} · unsigned HTTP\nRead schema and index metadata, then rank and run the same read\nagain with {EXPLAIN}. The server may scan the collection.\n\n{}",
            self.kind.label(),
            self.selection
        )
    }

    pub async fn run(self, client: &Client, node: &Node) -> Result<String> {
        ensure!(
            !node.readonly,
            "Ranked search is disabled on read-only nodes"
        );
        let (api, definition) = schema(client, node, &self.collection).await?;
        let metadata = self.metadata(&definition)?;
        let response = execute(client, node, api, &self.selection).await?;
        let mut report = self.ranked(response)?;
        writeln!(
            report,
            "\nIndex metadata · configured, not proof of use\n{metadata}"
        )?;
        writeln!(report, "Execution plan · separate {EXPLAIN} read")?;
        let explain = format!("{EXPLAIN} {}", self.selection);
        match execute(client, node, api, &explain).await.and_then(unpack) {
            Ok((data, extensions)) => {
                let plan = &data["explain"];
                if plan["executionSuccess"] != true || !plan["operationNode"][0].is_object() {
                    writeln!(report, "Missing or unsuccessful execution plan")?;
                }
                writeln!(report, "{plan:#}")?;
                if !extensions.is_null() {
                    writeln!(report, "Plan extensions: {extensions}")?;
                }
            }
            Err(error) => writeln!(report, "Execution plan unavailable: {error:#}")?,
        }
        ensure!(
            report.len() <= MAX_BODY && report.lines().all(|line| line.len() <= u16::MAX as usize),
            "Search report exceeds 2 MiB or 65,535 bytes per line; reduce the limit"
        );
        Ok(report)
    }

    fn metadata(&self, definition: &Value) -> Result<String> {
        ensure!(
            definition["Name"] == self.collection,
            "Collection name mismatch"
        );
        let field_kind = definition["Fields"]
            .as_array()
            .context("Missing collection fields")?
            .iter()
            .find(|field| field["Name"] == self.field)
            .context("Field not found in this collection")?["Kind"]
            .as_u64();
        let mut metadata = String::new();
        match self.kind {
            Kind::Vector => {
                // Numeric ScalarArrayKind values, including nullable elements.
                ensure!(
                    matches!(field_kind, Some(5 | 7 | 9 | 19 | 20 | 22)),
                    "SIMILARITY requires a numeric array field"
                );
                for index in definition["Indexes"].as_array().into_iter().flatten() {
                    if index["Fields"].as_array().is_some_and(|fields| {
                        fields.iter().any(|field| field["Name"] == self.field)
                    }) {
                        writeln!(metadata, "{index:#}")?;
                    }
                }
                if metadata.is_empty() {
                    metadata.push_str("No index reported for this field.\n");
                }
            }
            Kind::Text => {
                // Without a full-text index both servers can silently score every row zero.
                ensure!(
                    matches!(field_kind, Some(11 | 26)),
                    "BM25 requires a String field"
                );
                let index = definition["FullTextIndexes"].as_array()
                    .and_then(|indexes| indexes.iter().find(|index| index["FieldName"] == self.field))
                    .context("No full-text index reported for this field; choose a String field with @fulltext")?;
                writeln!(metadata, "{index:#}")?;
                writeln!(
                    metadata,
                    "K1 controls term saturation; B controls length normalization."
                )?;
                writeln!(metadata, "Scores are totals, not per-term contributions.")?;
            }
        }
        Ok(metadata)
    }

    fn ranked(&self, response: Value) -> Result<String> {
        let (data, extensions) = unpack(response)?;
        let rows = data[&self.collection]
            .as_array()
            .context("Missing ranked rows")?;
        ensure!(
            rows.len() <= self.limit,
            "Server exceeded the requested rank limit"
        );
        let mut report = format!(
            "{} · {}.{} · {} rows in server order\n",
            self.kind.label(),
            self.collection,
            self.field,
            rows.len()
        );
        if !extensions.is_null() {
            writeln!(report, "Ranking extensions: {extensions}")?;
        }
        for (i, row) in rows.iter().enumerate() {
            let id = row["_docID"]
                .as_str()
                .filter(|id| document_id(id))
                .context("Missing or invalid ranked document ID")?;
            let score = row.get("score").context("Missing rank score")?;
            let value = row.get("value").context("Missing ranked field value")?;
            match self.kind {
                Kind::Vector if score.is_null() && value.is_null() => {
                    writeln!(report, "- not scored (null embedding)  _docID={id}")?;
                    continue;
                }
                Kind::Vector => ensure!(
                    score.is_number() && value.is_array(),
                    "Invalid similarity result"
                ),
                Kind::Text => ensure!(
                    score.as_f64().is_some_and(|s| s > 0.0) && value.is_string(),
                    "Invalid BM25 result"
                ),
            }
            writeln!(report, "#{} score={score}  _docID={id}", i + 1)?;
            let start = report.len();
            write!(report, "  {value}")?;
            if report.len() - start > 32 * 1024 {
                report.truncate(report.floor_char_boundary(start + 32 * 1024));
                report.push_str(" … [value truncated]");
            }
            report.push('\n');
        }
        Ok(report)
    }
}

// Keep the server's VECTOR_INDEX_UNUSED warnings, including on failed searches.
fn unpack(mut response: Value) -> Result<(Value, Value)> {
    let extensions = response
        .get_mut("extensions")
        .map(Value::take)
        .unwrap_or_default();
    match query_data(response) {
        Err(error) if !extensions.is_null() => bail!("{error:#}; extensions: {extensions}"),
        data => Ok((data?, extensions)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn search_values_cannot_change_the_selection_or_remove_the_limit() {
        for bad in [
            "Doc) field\n[1]",
            "Doc field:alias\n[1]",
            "Doc f 0\n[1]",
            "Doc f 51\n[1]",
            "Doc f\n[1]\n[2]",
            "Doc f\n[1] } }",
            "Doc f\n[1,null]",
            "Doc f\n[1e999]",
            "Doc f\n[0,-0.0]",
            "Doc f\n[]",
        ] {
            assert!(Search::parse(Kind::Vector, bad).is_err(), "{bad}");
        }
        let input = "Doc body 3\n\" ) } } mutation { delete_Doc { _docID } } # \\";
        let search = Search::parse(Kind::Text, input).unwrap();
        query::operation(&search.selection).unwrap();
        assert!(
            search
                .selection
                .contains(r#"query: "\" ) } } mutation { delete_Doc { _docID } } # \\""#)
        );
    }

    #[test]
    fn an_unrelated_index_cannot_make_an_unindexed_text_search_look_empty() {
        let search = Search::parse(Kind::Text, "Doc body\nsand").unwrap();
        let definition = json!({"Name":"Doc", "Fields":[{"Name":"body", "Kind":11}], "FullTextIndexes":[{"FieldName":"title"}]});
        assert!(
            search
                .metadata(&definition)
                .unwrap_err()
                .to_string()
                .contains("@fulltext")
        );
    }

    #[test]
    fn show_unused_index_warning_and_distinguish_zero_from_unscored() {
        let search = Search::parse(Kind::Vector, "Doc v 2\n[1,0]").unwrap();
        let result = search.ranked(json!({"data":{"Doc":[
            {"_docID":"orthogonal", "score":0, "value":[0,1]},
            {"_docID":"empty", "score":null, "value":null}
        ]}, "extensions":{"warnings":[{"code":"VECTOR_INDEX_UNUSED", "detail":{"reason":"metricMismatch"}}]}})).unwrap();
        assert!(result.contains("metricMismatch"));
        assert!(result.contains("score=0  _docID=orthogonal"));
        assert!(result.contains("not scored (null embedding)  _docID=empty"));
        assert!(!result.contains("#2"));
    }

    #[test]
    fn long_multibyte_text_does_not_hide_the_next_rank() {
        let search = Search::parse(Kind::Text, "Doc body\nsand").unwrap();
        let result = search
            .ranked(json!({"data":{"Doc":[
                {"_docID":"first", "score":2, "value":"砂".repeat(24_000)},
                {"_docID":"second", "score":1, "value":"sand"}
            ]}}))
            .unwrap();
        assert!(result.contains("[value truncated]\n#2 score=1  _docID=second"));
    }
}
