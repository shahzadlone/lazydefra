# Working on LazyDefra

These instructions apply to the entire repository. LazyDefra is a Rust terminal client for **sourcenetwork/defradb.rs**, not the Go server. Keep it usable without an installed DefraDB executable for HTTP-only work.

## Start here

Follow the [contribution terms](CONTRIBUTING.md). Preserve both project licenses and review third-party notices whenever the locked inputs change.

1. Read [the user guide](docs/usage.md), [design](docs/design.md) and the relevant [roadmap](docs/roadmap.md) acceptance criterion. Check the current tree for user edits. Do not reset or commit unrelated changes.
2. Reproduce the affected workflow with disposable data. For API or CLI drift, follow [the compatibility runbook](docs/compatibility.md) before editing. Record the exact failing server SHA; the reported version number alone is not a reliable identifier.
3. Keep the change focused. Do not replace the client with an embedded database, add another async runtime, or change wire formats based on a README alone.

## Ownership and invariants

| Area | Source of truth |
| --- | --- |
| CLI options, event loop, terminal restoration | `src/main.rs` |
| Per-node state and asynchronous dispatch | `src/app.rs`, `src/app/input.rs`, `src/app/explorer.rs` |
| Layout, hints, dialogs and shortcuts | `src/ui.rs` and the corresponding input handlers |
| Command palette, themes and mouse | `src/app/palette.rs`, `src/ui/preferences.rs`, `src/ui/pointer.rs`, `src/app/input.rs` |
| Native packages and user installers | `scripts/package.sh`, `scripts/check-upgrade.sh`, `scripts/install.sh`, `scripts/install.ps1`, [release checks](docs/compatibility.md#release-checkpoint) |
| Stable packages and opt-in release checks | `Formula/lazydefra.rb`, `packaging/aur/`, `src/api/updates.rs`, `src/main.rs` |
| Workspace validation, migration and persistence | `src/config.rs`, `tests/workspace.rs`, `scripts/check-upgrade.sh`, `examples/local.toml` |
| Native terminals, replay snapshots and performance budgets | `scripts/check-terminal.py`, `scripts/render_terminal.py`, `tests/screens/`, `scripts/check-performance.py` |
| Toolchain, locked licenses and provenance | `rust-toolchain.toml`, `scripts/check-supply-chain.sh`, `scripts/notices.py`, `.github/workflows/release.yml` |
| Groups, bindings, target review and results | `src/config/automation.rs`, `src/app/batch.rs`, `src/ui/batch.rs`, `examples/automation.toml` |
| Headless commands, JSON Lines, workflow files and shared batch guards | `src/automation.rs`, `src/app/batch/plan.rs`, `tests/automation.rs`, `src/automation/live.rs`, `examples/workflows/` |
| Opt-in executable panels and commands | `src/extensions.rs`, `src/app/extensions.rs`, `src/ui/extensions.rs`, `examples/extensions/`, `examples/node_tools.rs` |
| HTTP envelope, API selection, schema compatibility | `src/api.rs` |
| CSV, JSON, fixtures and selection transfers | `src/api/transfer.rs`, `src/api/transfer/`, `src/app/transfer.rs`, `src/ui/transfer.rs`, `src/api/live/transfer.rs` |
| Schema Studio, comparison and reviewed changes | `src/api/studio.rs`, `src/api/schema_view.rs`, `src/api/schema_change.rs`, `src/app/studio.rs`, `src/ui/studio.rs` |
| GraphQL operations, explain, subscriptions | `src/api/query.rs`, `src/app/query.rs` |
| Advanced Query Studio, rankings, transactions and lost replies | `src/app/advanced.rs`, `src/ui/advanced.rs`, `src/api/profile.rs`, `src/api/ranking.rs`, `src/api/transaction.rs`, `src/process.rs`, `src/api/live/` |
| Multiline editing, completion and saved queries | `src/editor.rs`, `src/library.rs` |
| Document paging, search, indexes, history and patches | `src/api/explore.rs`, `src/api/edit.rs` |
| Document Time Travel, Merkle path checks and restoration | `src/api/history.rs`, `src/api/history/`, `src/app/history.rs`, `src/ui/history.rs`, `src/api/live/replication/history.rs` |
| Document Studio, typed reads, links and per-ID writes | `src/api/record.rs`, `src/api/relations.rs`, `src/api/documents.rs`, `src/app/documents.rs`, `src/ui/documents.rs`, `src/api/live/documents.rs` |
| Replication, head comparisons and hub ownership | `src/api/network.rs`, `src/api/heads.rs`, `src/api/topology.rs`, `src/app/lab.rs`, `src/process/hub.rs` |
| Disposable networks and scenario replay | `src/playground.rs`, `src/playground/`, `src/ui/playground.rs`, `examples/scenarios/`, `src/api/live/replication.rs` |
| Interactive topology, timeline and refresh lifecycle | `src/api/topology.rs`, `src/api/events.rs`, `src/app/topology.rs`, `src/app/topology/timeline.rs`, `src/ui/topology.rs` |
| Health, capabilities, counters and diagnostics | `src/app/monitor.rs`, `src/ui/monitor.rs`, `src/api/capabilities.rs`, `src/api/metrics.rs`, `src/process/resources.rs` |
| CLI aliases, ACP, storage, backup snapshots | `src/app/operations.rs`, `src/process/operations.rs`, `src/process/backup.rs`, `src/api/live/operations.rs` |
| Security Studio, signed queries, permission matrix, policy writes and encryption | `src/app/operations/security.rs`, `src/ui/operations.rs`, `src/process/signed.rs`, `src/process/policy.rs`, `src/process/encryption.rs`, `src/api/live/operations.rs` |
| CLI targeting, argument checks, child lifecycle | `src/process.rs` |
| Real server regression contract | `src/api/live.rs`, `scripts/compat.sh`, `.github/workflows/ci.yml` |

- Render state only. Do network and process I/O outside the terminal loop. Snapshot the target before dispatch and route replies by stable profile ID, never by list position or the currently focused node.
- Keep one foreground operation per node, bounded bodies, logs and pages. Do not fetch an entire collection to filter or paginate. Escape data values and validate generated GraphQL names and URL segments.
- A read-only profile permits generated reads only. Enforce write restrictions in both the UI and adapter. Never infer authorization from a healthy endpoint. Never put private keys, tokens, production data or real user paths in tests, logs, recordings or examples.
- Show the exact target and proposed changes before a write. Never retry an ambiguous mutation or fall back to another route after submitting it. Distinguish a rejected write from failed readback. Do not claim an optimistic comparison is an atomic lock.
- Invoke the CLI with argument vectors, not a shell. Preserve endpoint and root-directory ownership, input restrictions, output limits, timeouts and cleanup. Stop only processes LazyDefra started. Use temporary loopback nodes, not a user's workspace, for testing.
- Extensions are separate trusted programs, not sandboxed plugins. Preserve opt-in loading, per-profile approval, an empty child environment and the v1 request allowlist. Never serialize a workspace or node into a request. A failed extension must not replace the user's last result or disable built-in actions.
- Never poll for releases on ordinary startup, validation or automation. Keep update checks independent of workspace settings and node credentials. Packages must pin published inputs from the same repository as their checksums.

## Checks and delivery

Use the pinned stable Rust toolchain with `Cargo.lock`. Follow the [release engineering checks](docs/compatibility.md#release-engineering-checks) for terminal, performance or supply-chain changes. Don't regenerate snapshots to silence a regression, raise budgets without measurements or opt a legacy workspace into a newer format during ordinary edits. Run the relevant checks after the final edit:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- -c examples/local.toml --check
```

For server-facing changes, run both `bash scripts/compat.sh release` and `bash scripts/compat.sh main` on Linux x86-64. For TUI changes, exercise the real keyboard workflow in a PTY, including cancellation, errors, read-only mode, node switching and shutdown. Use a disposable copy of the example with a temporary home. Check the minimum 64 × 18 layout as well as a wider terminal. Keep ordinary tests deterministic and offline; live contracts are explicitly opt-in.

Update `docs/usage.md`, affected man pages, in-app help and README links when behavior changes. Keep planned workflows separate from delivered ones in the [roadmap](docs/roadmap.md); respect its production checkpoint before Phase 2 implementation. Re-record changed demos from real sessions, not invented output. Render manuals with `man -l man/lazydefra.1` and `man -l man/lazydefra.5`. Report commands run, server revisions, results and any untested surfaces.

`sourcenetwork/lazydefra` is the primary repository for contributions, CI, releases and provenance. `shahzadlone/lazydefra` is a Git mirror only. Check `git remote get-url --push --all origin`: this checkout normally pushes to both through `origin`; a fresh clone may not. Push the same branch tip and any approved annotated tags to both unless explicitly asked to keep them local. Never force-push or move a release tag. Report each failed destination separately. Follow the [release checkpoint](docs/compatibility.md#release-checkpoint) on Source Network; never publish or rerun a release on the mirror.
