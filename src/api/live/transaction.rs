use super::*;
use crate::api::transaction::{Action, Transaction};

pub(super) async fn exercise(client: &Client, node: &Node, binary: &str) -> Result<()> {
    let readonly = Node {
        readonly: true,
        ..node.clone()
    };
    ensure!(
        Transaction::begin(client, readonly, binary, None)
            .await
            .is_err(),
        "Read-only transaction opened"
    );
    process::checked(
        binary,
        &process::command_args(node, None, "collection add 'type TxBook { title: String }'")?,
    )
    .await?;
    let read = "{ TxBook { title } }";
    let view = || async { query_data(query::response(client, node, read, &json!({})).await?) };
    for (finish, expected) in [(Action::Discard, "Aborted"), (Action::Commit, "Committed")] {
        let mut tx = Transaction::begin(client, node.clone(), binary, None).await?;
        let write = tx.prepare(
            "mutation Add($name: String!) { add_TxBook(input:{title:$name}) { title } }".into(),
            json!({"name":"Dune"}),
        )?;
        let (_, receipt) = tx.apply(client, Action::Run(write)).await?;
        ensure!(
            receipt.contains("Dune") && tx.pending().contains("Dune"),
            "Missing pending mutation: {receipt}"
        );
        let check = tx.prepare(read.into(), json!({}))?;
        let (_, inside) = tx.apply(client, Action::Run(check)).await?;
        ensure!(
            inside.contains("Dune") && view().await?["TxBook"] == json!([]),
            "Pending write not isolated"
        );
        let (closed, receipt) = tx.apply(client, finish).await?;
        ensure!(
            closed && receipt.contains(expected),
            "Missing {expected} decision: {receipt}"
        );
        let rows = if expected == "Committed" {
            json!([{"title":"Dune"}])
        } else {
            json!([])
        };
        ensure!(
            view().await?["TxBook"] == rows,
            "Unexpected rows after {expected}"
        );
    }
    eprintln!("Transactions: isolated mutation, discard and commit verified");
    Ok(())
}

#[cfg(unix)]
pub(super) async fn signed(client: &Client, node: &Node, binary: &str) -> Result<()> {
    let mut tx = Transaction::begin(client, node.clone(), binary, Some("alice".into())).await?;
    let (_, status) = tx.apply(client, Action::Inspect).await?;
    ensure!(
        status.contains("Outcome: Open"),
        "Owner could not inspect transaction: {status}"
    );
    let check = tx.prepare("{ Users { name } }".into(), json!({}))?;
    let (_, inside) = tx.apply(client, Action::Run(check)).await?;
    ensure!(
        inside.contains("sample"),
        "Transaction did not read as original signer"
    );
    let (closed, status) = tx.apply(client, Action::Discard).await?;
    ensure!(
        closed && status.contains("Aborted"),
        "Signed discard failed: {status}"
    );
    eprintln!("Transactions: original signer read protected data and discarded");
    Ok(())
}
