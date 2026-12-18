use super::*;
use crate::api::transfer::{Kind::*, Request, prepare};
use std::{fs, path::Path};

pub(super) async fn exercise(
    binary: &str,
    client: &Client,
    nodes: &[Node],
    root: &Path,
) -> Result<()> {
    let [source, fresh, third] = nodes else {
        bail!("Expected three disposable nodes")
    };
    let sdl = "type Scribe { name: String tales: [Tale] } type Tale { title: String pages: Int scribe: Scribe } type Ledger { title: String pages: Int } type Entry { code: String @index(unique: true) note: String }";
    for node in nodes {
        process::run(
            binary,
            &process::command_args(node, None, &format!("collection add '{sdl}'"))?,
        )
        .await?;
    }
    let readonly = Node {
        readonly: true,
        ..source.clone()
    };
    let request = |kind, name: &str, path: &str, options: &str| Request {
        kind,
        collection: name.into(),
        path: root.join(path),
        options: options.into(),
        ids: vec![],
    };
    let create = |q: &'static str| async move {
        query_data(query::response(client, source, q, &json!({})).await?)
    };
    let added = create(r#"mutation {add_Scribe(input:{name:"Early"}){_docID}}"#).await?;
    let old = added["add_Scribe"][0]["_docID"]
        .as_str()
        .context("Missing Scribe ID")?;
    let original = edit::document(client, source, "Scribe", old).await?;
    edit::apply(
        client,
        source,
        "Scribe",
        old,
        &original,
        &json!({"name":"Later"}),
    )
    .await?;
    let title = "A, \"B\"\r\nC";
    let q = "mutation Add($rows:[TaleMutationInputArg!]!){add_Tale(input:$rows){_docID title}}";
    let values =
        json!({"rows":[{"title":title,"_scribeID":old},{"title":"Not selected","_scribeID":old}]});
    let rows = query_data(query::response(client, source, q, &values).await?)?;
    let selected = rows["add_Tale"]
        .as_array()
        .context("Missing Tales")?
        .iter()
        .find(|r| r["title"] == title)
        .and_then(|r| r["_docID"].as_str())
        .context("Missing selected Tale")?;
    let mut backup = request(Backup, "Tale", "subset.json", "");
    backup.ids.push(selected.into());
    let plan = prepare(client, &readonly, backup).await?;
    ensure!(plan.text.contains("2 documents"), "Missing dependency");
    plan.apply(client, &readonly).await?;
    let restore = || request(Restore, "", "subset.json", "");
    ensure!(
        prepare(client, &readonly, restore()).await.is_err(),
        "Read-only restore accepted"
    );
    let plan = prepare(client, fresh, restore()).await?;
    fs::write(root.join("subset.json"), b"[]")?;
    ensure!(
        plan.apply(client, fresh).await?.contains("2/2 verified"),
        "Restore failed"
    );
    let data = query_data(
        query::response(
            client,
            fresh,
            "{Tale{title pages _scribeID scribe{_docID name}}}",
            &json!({}),
        )
        .await?,
    )?;
    let [row] = data["Tale"]
        .as_array()
        .context("Missing restored rows")?
        .as_slice()
    else {
        bail!("Wrong selection")
    };
    ensure!(
        row["title"] == title
            && row.get("pages") == Some(&Value::Null)
            && row["scribe"]["name"] == "Later"
            && row["_scribeID"] == row["scribe"]["_docID"]
            && row["_scribeID"] != old,
        "Lost values or relation ID not remapped"
    );

    let seed = json!({"rows":(0..12).map(|i|json!({"title":format!("{title}{i}"),"pages":null})).collect::<Vec<_>>()});
    let q = "mutation Add($rows:[LedgerMutationInputArg!]!){add_Ledger(input:$rows){_docID}}";
    query_data(query::response(client, source, q, &seed).await?)?;
    for (file, node) in [("rows.csv", fresh), ("rows.json", third)] {
        let export = || request(Export, "Ledger", file, "");
        let import = || request(Import, "Ledger", file, "");
        let plan = prepare(client, &readonly, export()).await?;
        let late = prepare(client, &readonly, export()).await?;
        plan.apply(client, &readonly).await?;
        ensure!(
            late.apply(client, &readonly).await.is_err(),
            "Overwrote existing export"
        );
        let mut plan = prepare(client, node, import()).await?;
        plan.turn(1).await?;
        ensure!(
            plan.text.contains("#12 Ledger"),
            "Cannot inspect final page"
        );
        let stale = prepare(client, node, import()).await?;
        ensure!(
            plan.apply(client, node).await?.contains("12/12 verified"),
            "Flat import failed"
        );
        ensure!(
            stale.apply(client, node).await.is_err()
                && prepare(client, node, import()).await.is_err(),
            "Existing rows ignored"
        );
        let data =
            query_data(query::response(client, node, "{Ledger{title pages}}", &json!({})).await?)?;
        let rows = data["Ledger"].as_array().context("Missing Ledger")?;
        ensure!(
            rows.len() == 12
                && seed["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| rows.contains(row)),
            "Flat round trip lost data"
        );
    }
    fs::write(
        root.join("unique.csv"),
        "key,note\na,first\na,second\nb,last\n",
    )?;
    let plan = prepare(
        client,
        fresh,
        request(Import, "Entry", "unique.csv", r#"{"key":"code"}"#),
    )
    .await?;
    let error = plan
        .apply(client, fresh)
        .await
        .err()
        .context("Unique conflict accepted")?;
    ensure!(
        error.to_string().contains("1/3 verified") && error.to_string().contains("1 not attempted"),
        "Incorrect partial receipt: {error}"
    );
    let entries = explore::page(client, fresh, "Entry", 0, "").await?;
    ensure!(
        entries.rows.len() == 1 && entries.rows[0]["note"] == "first",
        "Did not stop on failure"
    );
    eprintln!(
        "Transfers: CSV, JSON, immutable selection, remapped relation, conflict and partial write verified"
    );
    Ok(())
}
