# LazyDefra roadmap

## Initial release scope

- Manage local and remote profiles, validate workspaces, switch targets without crossing output streams, and refuse free-form operations on read-only profiles.
- Start and stop owned local processes, display recent activity, and leave external nodes alone on quit.
- Browse collection definitions, preview documents, inspect active peers and run GraphQL and DefraDB client commands with review and per-node history.

Release exercise: follow the [two-node walkthrough](usage.md#two-node-tour), switch nodes during a request, disconnect a node and refresh, then quit. A failed endpoint must not freeze input or replace another node's output. Verify terminal restoration and process cleanup.

## Data explorer

[Browse, search and edit documents](usage.md#data-explorer), inspect collection indexes and view document commits. Exercise a collection larger than two pages, compare the reviewed patch to readback, and check that stale and read-only edits cannot submit writes. The [live contract](compatibility.md) covers these flows against the pinned release and the exact head of upstream `main`.

## Query workspace

[Edit multiline GraphQL](usage.md#query-workspace), complete schema names, supply JSON variables, inspect query plans and follow subscriptions. Save a named operation on one node and reopen it on a compatible node. Cancel a subscription with `x` and check that the original draft is still editable. The [live contract](compatibility.md) exercises variables, introspection, explain and subscription delivery.

## Replication lab

[Run a three-node lab](usage.md#replication-lab), manage a local pinc hub, connect and disconnect peers, subscribe to collections or documents and manage outbound replicators. Inspect live links separately from document heads. Disconnect one replica, change a document, reconnect and check the heads again; missing evidence must not produce a convergence claim.

## Identity and operations

[Select a CLI identity](usage.md#identity-and-operations), inspect ACP and storage, and review backup exports and restores. Verify the target and alias before submitting. The live contract compares two identities on a protected collection and restores an immutable snapshot into a fresh node with matching schemas.

## Workspace automation

[Choose a group or mark individual targets](usage.md#workspace-automation), customize shortcuts and compare results. Preview every target before a CLI or GraphQL run. Verify that read-only profiles are skipped for writes, one offline node cannot hide successful results and no failed target is silently resubmitted.

## Release checks

For each milestone, test against a pinned release and current upstream, add regression cases for divergent wire formats, exercise the keyboard path in a PTY, and update both manuals when options or controls change.
