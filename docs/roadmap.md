# LazyDefra roadmap

[Usage guide](usage.md) · [Compatibility runbook](compatibility.md) · [Phase 2 plan](#phase-2-plan) · [Release engineering](#release-engineering)

## Production checkpoint

The original seven milestones describe implemented workflows, not a production certification. Before opening Phase 2, record a go/no-go decision for a specific LazyDefra commit and supported environment. Source Network is the sole release authority. Do not promote a build with a failed, skipped or pending required check there.

- **Build:** formatting, Clippy, offline tests, the [dependency audit](compatibility.md#release-checkpoint), every example workspace and both rendered manuals pass. Check installation and first launch from a clean home.
- **Compatibility:** both [CI lanes](compatibility.md) run the real contract on the pinned release and the exact upstream `main` revision. Record both server SHAs. A missing artifact is not a pass or an API regression.
- **Operator exercise:** repeat the workflows below on disposable data at 64 × 18 and a wider size. Check cancellation, an unreachable target, stale replies after switching profiles, terminal restoration and cleanup of owned processes only.
- **Data safety:** verify reviewed targets, read-only exclusions, stale-edit refusal, ambiguous write outcomes, identity isolation and fresh-node restore. Identify unsupported transports and operational limits explicitly. Never treat development-mode backups as a production disaster-recovery plan.
- **Sign-off:** link the Source Network CI and publication runs, list tested platforms and remaining risks, and obtain confirmation before starting the next feature phase. Shipping source to `main` and approving a production release are separate decisions.

**v0.1.0 — Linux x86-64:** [Source Network CI](https://github.com/sourcenetwork/lazydefra/actions/runs/50154036119) and [mirror CI](https://github.com/shahzadlone/lazydefra/actions/runs/50154029312) passed for `631ba232a9`. [Release notes](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.1.0) record the exact DefraDB.rs builds and limits. This checkpoint does not cover other platforms or later commits on `main`.

**v0.2.0 — supported scope.** [RC3](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.2.0-rc.3) (`f431de6410`) passed [Source Network CI](https://github.com/sourcenetwork/lazydefra/actions/runs/50856216451), compact and wide operator exercises and [all three signed download checks](https://github.com/sourcenetwork/lazydefra/actions/runs/50859317484). Linux x86-64 exercised DefraDB.rs v0.20.0 (`27342659`) and upstream `main` (`e4947af9`). Apple silicon macOS and Windows x86-64 are client targets only. [Stable v0.2.0](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.2.0) (`fda431a1b2`) passed [CI](https://github.com/sourcenetwork/lazydefra/actions/runs/50870206448) against `27342659` and `13fadb24` and [all three native download checks](https://github.com/sourcenetwork/lazydefra/actions/runs/50871727046).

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

[Select a CLI identity](usage.md#identity-and-operations), inspect ACP and storage, and review backup exports and restores. Verify the target and alias before submitting. The live contract compares two identities on a protected collection and restores a reviewed snapshot into a fresh node (matching schemas for JSON, empty for full CAR).

## Workspace automation

[Choose a group or mark individual targets](usage.md#workspace-automation), customize shortcuts and compare results. Preview every target before a CLI or GraphQL run. Verify that read-only profiles are skipped for writes, one offline node cannot hide successful results and no failed target is silently resubmitted.

## Phase 2 plan

**Planned unless marked as included in v0.2.0.** P0 is the first release priority, P1 follows its prerequisites, and P2 extends the stable interfaces. The numbers identify milestones, not a strict build order. Keep each workflow usable without unsupported server features. If DefraDB.rs lacks a signal, document the upstream requirement and show “unavailable” rather than estimating it from unrelated data.

### 8. Developer experience · P0

- **Included in v0.2.0:** the [Ctrl+P palette](usage.md#command-palette) provides fuzzy search, contextual actions and effective shortcuts. [Terminal preferences](usage.md#terminal-preferences) add light and monochrome themes and optional mouse navigation alongside the keyboard.
- **Acceptance:** find “replication” from any panel, open topology and return without losing focus or drafts. Show why an action is disabled. Palette, mouse and shortcuts must use the same target, read-only checks and confirmation path.

### 9. Node observability · P0

- **Included in v0.2.0:** the [F8 node monitor](usage.md#node-monitor) shows bounded latency and availability history, sampled sync counters, Linux child resources and filterable activity. Pause sampling or inspect stale results. Check HTTP routes, GraphQL features and CLI help without trial writes and preview a sanitized diagnostics file before saving.
- **Acceptance:** stop a node and distinguish lost contact from zero activity. Show which features are unavailable on the pinned release. Verify diagnostics exclude credentials, query variables, documents, private paths and raw logs by default.

### 10. Visual replication debugger · P0

- **Included in v0.2.0:** the [replication timeline](usage.md#trace-replication) shows link changes, subscription evidence and opt-in live events. Compare heads across profiles for up to ten selected IDs in one collection. Report progress for the sample only; the API does not establish a collection-wide delivery fraction.
- **Acceptance:** disconnect one of three peers, edit a document and distinguish confirmed divergence from missing or inaccessible data. Reconnect and show convergence only after reading matching heads. Label coverage; a sample is not a database-wide count.

### 11. Schema studio · P0

- **Included in v0.2.0:** [Schema Studio](usage.md#schema-studio) validates new collection SDL, maps relationships, compares profiles and reviews field migrations and index creation or removal. Supported additive changes include readback. Destructive field changes and Lens/WASM manifests are preview-only.
- **Acceptance:** compare two different schemas, preview an index and a migration, cancel without changing either node, then apply a supported change to one node and read back the resulting schema. Keep unsupported transformations explicit.

### 12. Document studio · P0

- **Included in v0.2.0:** [Document Studio](usage.md#document-studio) adds typed fields and JSON drafts, forward and inverse relation navigation, and reviewed creates, updates and deletes. Select up to ten rows on one page. Results distinguish stale rows, confirmed changes and uncertain writes by ID.
- **Acceptance:** follow a relation and return, edit a row changed by another writer, and cancel a multi-document deletion. Report partial or unknown outcomes per document without replaying successful writes.

### 13. Document time travel · P1

- **Included in v0.2.0:** [Document Time Travel](usage.md#document-time-travel) maps up to 64 document commits, compares historical values, shows field links and explains supported LWW merges. Verify Merkle paths from observed heads and review a single-field restore as a new commit. Signer identity and returned snapshot values are not authenticated by the path check.
- **Acceptance:** compare two concurrent edits with their merge, identify the affected fields, detect a mismatched proof and restore one eligible field while preserving the original commits.

### 14. Network playground · P1

- **Included in v0.2.0:** [Network Playground](usage.md#network-playground) runs seeded Star and Hub scenarios on 2–5 disposable nodes. Inspect the cut, concurrent updates and two-parent merge, reset or remove the cluster, and export a replayable recipe. Isolation is checked through DefraDB's reported routes, not enforced at the OS level.
- **Acceptance:** replay a five-node hub scenario with concurrent writes during a partition. Compare heads after reconnection, reproduce the scenario from its export and verify cleanup after interruption. A direct disconnect alone does not establish a partition.

### 15. Security studio · P1

- **Included in v0.2.0:** [Security Studio](usage.md#security-studio) compares signed reads, reviews document policy creation and relationship grants or revocations, and inspects encrypted indexes and profile settings. F8 in GraphQL selects signed CLI submission. The CLI cannot replace policies in place or attest live storage encryption.
- **Acceptance:** compare the same protected read as two identities. Distinguish denial, hidden data and transport failure. Review policy changes with the acting identity and destination visible. Never silently downgrade a signed request to unsigned.

### 16. Advanced query studio · P1

- Profile queries and compare plans, timings and result differences across nodes. Inspect explicit transactions and pending changes; commit or discard on the original node under the original identity.
- Add a vector search playground for embeddings, similarity scores and index behavior, plus a full-text debugger for BM25 ranking and available scoring details.
- **Included in v0.2.0:** [Advanced Query Studio](usage.md#advanced-query-studio) compares a draft and plan on two profiles, ranks vector and text results and tracks reviewed transactions per node. Signed transactions require `identity token`; v0.20.0 supports unsigned transactions but not outcome lookup.
- **Acceptance:** compare two query plans under the same inputs, inspect ranked results on a known fixture, discard one transaction and commit another. If a commit response is lost, inspect the transaction outcome rather than resubmitting.

### 17. Import and export · P1

- **Included in v0.2.0:** [Import and export](usage.md#import-and-export) streams flat CSV and JSON, maps fields, generates seeded fixture files and restores selections with their stored dependencies. Create-only imports require compatible, visibly empty collections.
- **Acceptance:** round-trip a selection into a fresh compatible node, including nulls, quoted fields and relations. Identify malformed rows, preserve existing files and report partial imports without claiming that document IDs are stable.

### 18. Automation · P1

- **Included in v0.2.0:** [Headless automation](usage.md#headless-automation) runs workspace actions, saved queries, TOML workflows and disposable scenarios without a terminal. Scripts and CI get JSON Lines, dry runs, explicit write approval and nonzero failure statuses.
- **Acceptance:** run a saved scenario without a terminal. Return machine-readable results for successful, offline and read-only profiles, a nonzero status for failures, and no writes on a dry run.

### 19. Extensions · P2

- **Included in v0.2.0:** [Extensions](usage.md#extensions) loads a separate v1 manifest on request. F11 reviews executable paths, arguments and data access for each profile. Read-only panels refresh manually; commands need separate approval on every run. Failures disable the affected integration, not the workspace.
- **Acceptance:** load a read-only panel and a custom command, reject an incompatible interface and disable a failing extension without losing the workspace. Never pass credentials or document data implicitly.

### 20. Distribution · P0

- **Included in v0.2.0:** [native installers](usage.md#native-installers) and CI packaging for Linux x86-64, Apple silicon macOS and Windows x86-64. [Homebrew and Arch recipes](usage.md#package-managers) pin the source and Linux binary respectively. [Release notifications](usage.md#release-notifications) are opt-in and never install updates.
- **Distribution:** [v0.2.0](usage.md#verify-a-download) targets all three platforms. The [publication checks](compatibility.md#release-checkpoint) verify Source Network downloads on fresh native runners. Homebrew and Arch pin the verified v0.2.0 source and Linux archive respectively.
- **Acceptance:** install, verify, upgrade and uninstall on clean systems. Reject a mismatched checksum, preserve existing configuration and allow offline startup without an update check.

## Delivery order

1. After the production checkpoint, start with **8** and run **20** and release engineering in parallel.
2. Build **9 → 10** for replication evidence and **11 → 12 → 13** for document history. Prioritize the visual debugger and time travel over adding more command wrappers.
3. Combine **10 and 13** in **14**. Build **15 and 16** on schema and document support, and **17** on document selection and restore safeguards.
4. Expose tested workflows through **18**, then stabilize the extension contract for **19**. Gate 1.0 on the supported release scope and evidence below, not on a milestone count.

## Release engineering

**Hardening in v0.2.0:** [workspace format 1](usage.md#workspace-upgrades) has an explicit backed-up migration. [Release checks](compatibility.md#release-engineering-checks) drive native terminals, compare minimum and wide Playground screens, bound large-workspace workloads and check locked license metadata. The release workflow requires signed artifact provenance before publication. This is not a new production sign-off.

**Candidate gates:** verify Source Network downloads and attestations against the reviewed tag and commit. Compare the GraphQL and batch approval screens as well as replay. Review the [contribution terms](../CONTRIBUTING.md), licenses and per-target notices before packaging.

- **Portability:** run Linux, macOS and Windows CI. Exercise terminal restoration, resizing, key input, path handling and process shutdown on each supported OS. Keep live server support distinct from client build support.
- **Visual regressions:** capture deterministic terminal screenshots at minimum and wide sizes. Make the GIFs reproducible from disposable fixtures and actual keyboard sessions, with reduced-motion stills.
- **Upgrades:** version configuration changes, test migration from older workspaces, preserve user settings and refuse unsupported newer formats without overwriting them.
- **Performance:** track input latency, peak memory, network requests and subprocess concurrency with large collections and many nodes. Set regression budgets from measured baselines; keep paging and monitoring bounded.
- **Supply chain:** audit dependencies, licenses and release inputs. Pin build tooling, verify checksums and publish provenance. Ship both project licenses and dependency notices.

## Release checks

For each milestone, test against a pinned release and current upstream, add regression cases for divergent wire formats, exercise the keyboard path in a PTY, and update both manuals when options or controls change.
