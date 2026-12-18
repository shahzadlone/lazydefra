use super::*;
use crate::api::documents::{Action::*, prepare};
use record::Selection;

pub(super) async fn exercise(client: &Client, node: &Node, readonly: &Node) -> Result<()> {
    let sdl =
        "type Writer { name: String stories: [Story] } type Story { title: String writer: Writer }";
    studio::prepare(client, node, studio::Kind::Add, sdl.into())
        .await?
        .plan
        .context("Missing relationship plan")?
        .apply(client, node)
        .await?;
    let values = json!({"name": "Ada"});
    ensure!(
        prepare(
            client,
            readonly,
            "Writer",
            Create,
            Default::default(),
            values.clone()
        )
        .await
        .is_err(),
        "Read-only create accepted"
    );
    let create = prepare(client, node, "Writer", Create, Default::default(), values).await?;
    let result = create.apply(client, node).await?;
    let writers = explore::page(client, readonly, "Writer", 0, "Ada").await?;
    let [writer] = writers.rows.as_slice() else {
        bail!("Expected one writer: {result}")
    };
    let writer = writer["_docID"].as_str().context("Missing writer ID")?;
    ensure!(
        result.contains(&format!("verified: {writer}")),
        "Create did not verify: {result}"
    );
    let mutation = format!(
        r#"mutation {{ add_Story(input: [{{title:"First", _writerID:"{writer}"}}, {{title:"Second", _writerID:"{writer}"}}]) {{ _docID }} }}"#
    );
    query_data(serde_json::from_str(
        &query::run(client, node, &mutation, &json!({})).await?,
    )?)?;
    let stories = relations::links(client, readonly, "Writer", writer).await?;
    ensure!(
        stories.len() == 2
            && stories
                .iter()
                .all(|link| link.collection == "Story" && link.field == "stories")
            && stories[0].id != stories[1].id,
        "Missing inverse links: {stories:?}"
    );
    let first = &stories[0].id;
    let second = &stories[1].id;
    let authors = relations::links(client, readonly, "Story", first).await?;
    ensure!(
        matches!(authors.as_slice(), [link] if link.id == writer && link.collection == "Writer" && link.field == "writer"),
        "Missing forward link: {authors:?}"
    );
    let load = || {
        record::load(
            client,
            node,
            "Story".into(),
            Selection::Page(vec![first.clone(), second.clone()]),
            Some(Update),
        )
    };
    let record = load().await?;
    ensure!(
        record
            .fields
            .iter()
            .any(|field| field.name == "title" && field.writable && field.label() == "String"),
        "Missing editable title"
    );
    let delete = prepare(
        client,
        node,
        "Story",
        Delete,
        record.rows.clone(),
        json!({}),
    )
    .await?;
    ensure!(
        delete.text.contains(first)
            && delete.text.contains(second)
            && delete.text.contains("First")
            && delete.text.contains("Second"),
        "Incomplete delete review"
    );
    drop(delete);
    let change = prepare(
        client,
        node,
        "Story",
        Update,
        record.rows.clone(),
        json!({"title":"Reviewed"}),
    )
    .await?;
    edit::apply(
        client,
        node,
        "Story",
        second,
        &record.rows[1],
        &json!({"title":"Other writer"}),
    )
    .await?;
    let result = change.apply(client, node).await?;
    let after = load().await?;
    ensure!(
        after.rows[0]["title"] == "Reviewed"
            && after.rows[1]["title"] == "Other writer"
            && result.contains(first)
            && result.contains(second)
            && result.contains("stale"),
        "Partial update mishandled: {result}"
    );
    let delete = prepare(client, node, "Story", Delete, after.rows, json!({})).await?;
    let result = delete.apply(client, node).await?;
    ensure!(
        result.contains(&format!("verified: {first}"))
            && result.contains(&format!("verified: {second}"))
            && explore::page(client, readonly, "Story", 0, "")
                .await?
                .rows
                .is_empty(),
        "Delete failed: {result}"
    );
    eprintln!(
        "Document Studio: create, forward and inverse links, stale second row, two deletions"
    );
    Ok(())
}
