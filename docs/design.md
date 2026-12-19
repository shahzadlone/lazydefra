# Interaction and architecture plan

## Workflow

A workspace is a set of named endpoints, not a cluster. Choosing a row in Nodes changes the target immediately. The header identifies that target regardless of keyboard focus. Focus traversal follows the numbered panes. The document explorer in Detail owns its collection, page, search and selected document independently of subsequent navigation in Collections.

```mermaid
flowchart LR
    N[Select node] --> B[Browse collections or peers]
    B --> D[Inspect schema, documents or peer]
    B --> P[Search or page documents]
    P --> V[Open one document]
    V --> E2[Review a field patch]
    E2 -->|y| S[Check for changes and write once]
    S --> D2[Compare readback with original]
    D2 --> P
    N --> E[Edit CLI or GraphQL input]
    E --> C[Review target and operation]
    C -->|Esc| E
    C -->|y| R[Run once]
    R --> D
    D --> N
    N --> L[Manage owned local process]
    L --> A[Activity and health]
```

## Boundaries

- `main` owns the terminal and multiplexes input, health timers, redraws and worker responses. Terminal input must remain responsive during subprocesses and network timeouts.
- `app` owns navigation, dialogs and per-profile state. An operation snapshots the selected profile before dispatch. Replies carry a monotonically assigned ID, never a row number or name. Late replies for deleted profiles are discarded. One foreground operation per node prevents output races while other nodes remain usable.
- `ui` renders state through Ratatui. It does not perform I/O against nodes. `config` validates profiles and writes edits through a temporary file. A changed on-disk workspace requires a restart rather than an automatic merge.
- `api` uses structured HTTP for reads and GraphQL, including different collection response shapes. It probes for the GraphQL route before submitting a user operation. A failed POST is not replayed against another API version.
- `process` invokes the configured executable directly with argument vectors. A managed process has a private stop channel and child handle. No PID lookup, port-based termination or remote process control. Exiting asks all owned children to stop before the runtime closes.

## Workspace compatibility

Unversioned workspaces remain editable for the original client. Only [explicit migration](usage.md#workspace-upgrades) adds the format marker. Validate both representations, preserve the original bytes in a new sibling backup, and recheck the source before replacing it. This check is optimistic, not a filesystem lock. Leave saved-query paths and node directories alone.

## Monitoring

Health sweeps queue profile IDs, not cloned configurations. Eight slots cover health and version together. A queued or active profile cannot be enqueued twice. Release a slot even if the profile was forgotten, and discard removed IDs before launch. Display only visible one-line rows, sharing the scroll origin with mouse hit testing.

The [monitor](usage.md#node-monitor) shares the existing health timer and retains 24 outcomes per profile. Its independent focus never changes the command target. Only the focused summary polls sync status and samples an owned Linux child via a procfs handle bound at launch. Closing, pausing or changing focus cancels the active sample. Capability inspection is explicit and bounded. Diagnostic JSON is assembled from numeric observations and fixed labels rather than redacting a dump of application state.

## Schema reviews

[Schema Studio](usage.md#schema-studio) keeps drafts per profile and operation. Each cancellable preview has a generation number. Only a supported review carries an executable plan. It binds the destination, route and observed definitions to the proposed write. A second read rejects stale plans; it cannot exclude a concurrent write after that check. Comparison reads both catalogs independently and never creates a plan. Lens previews operate on manifest text alone.

## Document reviews

[Document Studio](usage.md#document-studio) keeps navigation above the explorer. Related reads never replace the original collection, filter, offset or marks. Page selections expand into full before-images, while an already open document remains the basis for editing even if the server has changed. Each preview belongs to one profile and one generation. Confirmation consumes it once. A batch is a list of independent document operations, not a transaction. No background refresh resubmits a write.

## Portable transfers

[Import and export](usage.md#import-and-export) separates flat data from selections with dependencies. Only the latter follows stored outgoing IDs. A selection is dependency-ordered, not a copy of the source graph or its history. A reviewed import uses staged values, never a reopened path. Before submission, check the profile, API, definitions and visible destination rows again. Each create needs an ID receipt and matching readback before the next one. Stop on the first failure. A validated preview is not a transaction.

## History and trust

[Time Travel](usage.md#document-time-travel) reads a bounded composite graph and the current head set independently. Parent edges, not equal heights or response order, determine ancestry. A gap disables concurrency claims. Historical reads must return the requested document and composite tip. A verified path binds raw block bytes and links to one observed head; neither the head itself nor projected field values are independently trusted. A restore uses the ordinary reviewed update path plus a fresh head comparison, never an alternate database or history rewrite.

## Query isolation

The editor and input history belong to a profile, but explicit saves belong to the workspace. Recalling a saved query never selects a node or runs a request. Explain changes only the reviewed operation. Schema completion uses a generated introspection query, not a scan of documents.

A subscription holds the node's foreground slot until cancellation, completion or failure. Only its most recent event is displayed. An acknowledgement limits each stream to one event waiting in the UI queue. Cancellation drops the transport and returns to the draft. A generation number prevents a queued event from an earlier stream replacing a newer result on the same node.

[Advanced Query Studio](usage.md#advanced-query-studio) reserves both foreground slots during a comparison. Results and plans are independent observations. Configured indexes are not proof that a plan used them.

An explicit transaction pins its endpoint, API version and original authorization. A signed begin asks the CLI for one audience-bound, short-lived token. It lives only in memory, never in an argument, saved draft or activity log. Pending entries are the submitted mutations, not a server-side diff. An uncertain mutation prevents commit. Once finalization starts, a missing receipt triggers a status read, never a second write. Neither a racing open response nor an absent record unlocks resubmission.

## Identity and evidence

[Security Studio](usage.md#security-studio) delegates signing to DefraDB by keyring name. Signing mode is independent of alias selection: clearing an alias blocks submission rather than changing transport. Unsigned batches cannot reuse signed drafts. ACL changes bind the reviewed actor, node and inputs. Matrix cells reflect individual observations, never inferred permissions. No result row, explicit refusal and failed transport have distinct meanings. Profile flags are not live encryption evidence.

## Replication evidence

A hub is a workspace-owned process, not an HTTP profile. Its validated public loopback address can be substituted only at explicit node startup. Peers and replicators are observed separately: a connection does not prove that data was delivered. The topology labels a peer only when its transport ID maps to one profile. The document comparison samples the selected collection and document on each endpoint and treats missing evidence separately from different heads. No cross-node snapshot is implied.

The [topology map](usage.md#explore-the-network-map) uses independent observations of peers and push targets, with the focused profile at the root. It keeps the command target fixed. One cancellable snapshot runs at a time; a generation check discards late responses. Refresh preserves the selected transport ID when possible. Peer routes are deduplicated before counting reporting profiles.

The [timeline](usage.md#trace-replication) compares consecutive readable observations by transport ID. Lost access breaks continuity. A separate cancellable event stream follows only the explicitly chosen profile. Its local arrival order is not a causal ordering. Head comparisons read one collection definition and node identity per profile per run, with independent document results and at most four profiles in flight.

## Disposable networks

[Network Playground](usage.md#network-playground) takes a trusted executable from the workspace, never targets or process arguments from the recipe. It owns a private temporary directory and supervises every child through shutdown. Startup requires a post-bind announcement and a loopback address matching the child's peer identity. The topic-only hub stays online without receivers. The observed partition checks active links in both directions, subscriptions, push routes and the absence of unexpected fixture changes. A merge requires the exact two competing tips as parents and matching heads across distinct nodes for every fixture. Replay reproduces the experiment, not the generated identities.

## Workspace actions

The selector builds a fixed plan in workspace order. Only eligible rows receive jobs. Each uses its own profile ID, CLI arguments or the common unsigned GraphQL operation. Pending rows occupy their profile's foreground slot until completion, even after closing the results view. Errors never count toward agreement. A run is not a distributed transaction; if interrupted, inspect each target before running another write.

[Headless automation](usage.md#headless-automation) shares batch exclusions, client argument checks and request execution with `W`. There is no session state, default target, implicit process startup or terminal initialization. The runner snapshots the workspace, workflow and any saved drafts, validates every step and checks approval before dispatch. Up to four requests are in flight; results stream in workspace order. A failed step stops subsequent steps, not its remaining targets. Replay instead uses the Playground lifecycle and completes teardown before reporting success.

## Opt-in programs

[Extensions](usage.md#extensions) are independent of both workspace parsing and headless dispatch. A grant binds one manifest entry to a stable profile ID in memory, not its name or list position. An invocation owns the foreground slot until its direct child is reaped. The modal keeps the target fixed while the event loop continues processing probes and cancellation. Output stays in the modal, separate from node results and drafts.

The protocol accepts text, never instructions for the host. A panel can consume a small snapshot of cached status, not an endpoint. Only a separately reviewed command can receive the origin. These are limits on what LazyDefra sends, not OS permissions: trust the executable, its arguments and the directory containing it.

## Design choices

Keep the database out of the TUI process. This allows a single build to inspect multiple servers without linking a particular engine version. The cost is a version boundary: the HTTP adapter needs wire-format tests, and commands and start flags depend on the installed CLI. Prefer structured HTTP for new read views and explicit reviews for mutating actions. Never use a shell to interpret user input.

Health is not evidence of ownership, synchronization or authorization. Report these independently. Keep history in memory, bound HTTP and subprocess output, and avoid background polling of documents. An explicit refresh reloads metadata; health probes continue even when another profile is selected.
