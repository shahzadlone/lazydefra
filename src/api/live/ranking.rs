use super::*;
use crate::api::ranking::{Kind, Search};

pub(super) async fn exercise(client: &Client, node: &Node, binary: &str) -> Result<()> {
    let command = process::command_args(
        node,
        None,
        "collection add 'type RankStory { embedding: [Float!] @index(vector: {dimensions: 3}) body: String @fulltext }'",
    )?;
    process::run(binary, &command).await?;
    let mutation = r#"mutation {
        add_RankStory(input: [
            {body: "desert sand", embedding: [1,0,0]},
            {body: "dune dune dune", embedding: [0,1,0]},
            {body: "dune and sand", embedding: [0.6,0.8,0]}
        ]) { _docID body }
    }"#;
    let added = query_data(query::response(client, node, mutation, &json!({})).await?)?;
    let stories = added["add_RankStory"]
        .as_array()
        .context("Missing ranked fixtures")?;
    let id = |body: &str| {
        stories
            .iter()
            .find(|row| row["body"] == body)
            .and_then(|row| row["_docID"].as_str())
            .context("Missing story ID")
    };
    let shared = id("dune and sand")?;
    let vector = Search::parse(Kind::Vector, "RankStory embedding 2\n[1,0,0]")?
        .run(client, node)
        .await?;
    check_ranks(&vector, [(id("desert sand")?, 1.0), (shared, 0.6)])?;
    ensure!(
        vector.contains("\"Algorithm\": \"HNSW\"")
            && vector.contains("\"vectorIndex\": \"RankStory_embedding_ASC\""),
        "Missing vector index definition or execution evidence: {vector}"
    );

    // Ask for three: a score of zero must not turn an unrelated row into a hit.
    let text = Search::parse(Kind::Text, "RankStory body 3\ndune")?
        .run(client, node)
        .await?;
    check_ranks(
        &text,
        [(id("dune dune dune")?, 0.695967), (shared, 0.499176)],
    )?;
    ensure!(
        text.contains("\"K1\": 1.2")
            && text.contains("\"B\": 0.75")
            && text.contains("\"Language\": \"english\""),
        "Missing BM25 configuration: {text}"
    );
    // v0.20.0 returns a scan plan without a BM25 node, even for positive hits.
    let (_, version) = get(client, node, "version").await?;
    if version["httpAPI"] == "v1" {
        ensure!(
            text.contains("\"docsScored\": 2"),
            "Missing BM25 scoring evidence: {text}"
        );
    }
    Ok(())
}

fn check_ranks(report: &str, expected: [(&str, f64); 2]) -> Result<()> {
    let mut rows = report.lines().filter(|line| line.starts_with('#'));
    for (i, (id, score)) in expected.into_iter().enumerate() {
        let row = rows
            .next()
            .with_context(|| format!("Missing ranked hit: {report}"))?;
        let actual = row
            .strip_prefix(&format!("#{} score=", i + 1))
            .and_then(|row| row.strip_suffix(&format!("  _docID={id}")))
            .with_context(|| format!("Expected ranked ID {id}: {report}"))?
            .parse::<f64>()?;
        ensure!(
            (actual - score).abs() < 1e-5,
            "Wrong score for {id}: {report}"
        );
    }
    ensure!(
        rows.next().is_none()
            && report.contains("\"executionSuccess\": true")
            && report.contains("\"scanNode\""),
        "Unexpected ranks or missing execution plan: {report}"
    );
    Ok(())
}
