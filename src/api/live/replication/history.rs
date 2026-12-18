use super::*;

// Create two siblings at the same parent. Check for two real heads before
// writing a third field version: receiving a branch need not mint a merge.
pub(super) async fn fork(client: &Client, nodes: &[Node], id: &str, gamma: &str) -> Result<()> {
    let source = &nodes[0];
    let target = &nodes[2];
    let peer = network::peer_id(gamma).context("Invalid ticket")?;
    network::apply(client, source, RemoveReplicator, peer, "Note").await?;
    network::apply(client, source, Disconnect, gamma, "").await?;
    let update = |node, input: &str| {
        let query = format!("mutation {{update_Note(docID:\"{id}\",input:{{{input}}}){{_docID}}}}");
        async move {
            let result = query::run(client, node, &query, &json!({})).await?;
            ensure!(
                query_data(serde_json::from_str(&result)?)?["update_Note"][0]["_docID"] == id,
                "Failed to update note"
            );
            Ok::<_, anyhow::Error>(())
        }
    };
    update(source, "text:\"Blue\"").await?;
    update(target, "text:\"Gold\"").await?;
    network::apply(client, source, Connect, gamma, "").await?;
    network::apply(client, source, AddReplicator, gamma, "Note").await?;
    let readonly = Node {
        readonly: true,
        ..target.clone()
    };
    let load = || crate::api::history::load(client, &readonly, "Note".into(), id.to_owned());
    time::timeout(Duration::from_secs(12), async {
        loop {
            if let Ok(state) = load().await
                && state.commits.iter().filter(|c| c.head).count() == 2
            {
                break;
            }
            time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Expected two concurrent heads on gamma")?;
    update(target, "revision:1").await?;
    let state = load().await?;
    ensure!(
        state.graph.complete
            && state.commits.len() == 5
            && state.commits[0].parents.len() == 2
            && state.graph.relation(1, 2) == "concurrent",
        "Missing merge or branches"
    );
    let diff = state.compare(client, &readonly, 1, 2).await?;
    ensure!(
        diff.contains("Blue") && diff.contains("Gold") && diff.contains("text · LWW"),
        "Missing concurrent values: {diff}"
    );
    let merge = state.inspect(client, &readonly, 0).await?;
    ensure!(
        merge.contains("revision · LWW · written here")
            && merge.contains("LWW tie")
            && merge.contains("+ #1 \"Gold\""),
        "Missing merge evidence: {merge}"
    );
    let index = if diff.contains("- \"Blue\"") { 1 } else { 2 };
    let merged = state.compare(client, &readonly, index, 0).await?;
    ensure!(
        merged.contains("+ \"Gold\"") && merged.contains("- \"Blue\""),
        "Incorrect comparison to merge: {merged}"
    );
    ensure!(
        state
            .restore(client, &readonly, index, "text")
            .await
            .is_err(),
        "Read-only restore accepted"
    );
    let proof = state.evidence(client, &readonly, index).await?;
    ensure!(proof.starts_with("Verified Merkle path"), "{proof}");
    let plan = state.restore(client, target, index, "text").await?;
    ensure!(
        plan.text.contains("Gold") && plan.text.contains("Blue"),
        "No restore diff"
    );
    let result = state.apply(client, target, plan).await?;
    ensure!(result.contains("verified:"), "Restore failed: {result}");
    let after = load().await?;
    ensure!(
        after.commits.len() == 6
            && after.commits[0].parents == [state.commits[0].cid.as_str()]
            && state
                .commits
                .iter()
                .all(|old| after.commits.iter().any(|c| c.cid == old.cid)),
        "Restore did not preserve original commits"
    );
    let row = edit::document(client, &readonly, "Note", id).await?;
    ensure!(
        row["text"] == "Blue" && row["revision"] == 1,
        "Restore changed the wrong fields"
    );
    eprintln!("Time Travel: two heads, merge, verified path, new commit and five original CIDs");
    Ok(())
}
