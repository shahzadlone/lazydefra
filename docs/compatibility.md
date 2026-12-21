[LazyDefra](../README.md) / [Agent handbook](../AGENTS.md) / **DefraDB.rs compatibility**

# Updating LazyDefra when DefraDB changes

The [CI workflow](../.github/workflows/ci.yml) checks real **Rust** servers on pull requests, pushes to `main`, manual runs and daily at **06:17 UTC**. The two compatibility jobs run independently. The Rust formatting, lint, offline tests and example validation job runs on non-scheduled events. A daily job detects upstream drift even if LazyDefra has not changed. It is not a webhook for every upstream commit.

| Job | Server selection | What a failure suggests |
| --- | --- | --- |
| `DefraDB.rs / release` | Pinned [v0.20.0](https://github.com/sourcenetwork/defradb.rs/releases/tag/v0.20.0), build `27342659b06960e3a3f86c2c8117aa86755e0198` | Regression against the supported release, or a broken fixture/download. |
| `DefraDB.rs / main` | Resolve `sourcenetwork/defradb.rs` `main` to a full SHA at job start. Require the Linux artifact for that exact SHA. | If only this lane fails, check upstream changes and artifact availability first. |

Each job prints the requested revision in the run summary and the running server's version response in its logs. Each lane verifies the binary's reported commit. Do not select a server by the `version` field alone: two different builds can report the same version.

## Run locally

Use Linux x86-64, stable Rust, Git, Bash, curl, jq, sha256sum, tar and unzip. From the checkout:

```sh
bash scripts/compat.sh release
bash scripts/compat.sh main
```

To replay a particular `main` failure, copy the full 40-character commit from the job summary. For example:

```sh
bash scripts/compat.sh sha 53ebe6958da0b630383e7eed04f9bcdccd706681
```

[The runner](../scripts/compat.sh) checks the release archive against a pinned SHA-256. For `main`, it reads `refs/heads/main` once with `git ls-remote`, then resolves a push run of the upstream [Artifacts workflow](https://github.com/sourcenetwork/defradb.rs/actions/workflows/artifacts.yml) for that SHA. CI requests the [artifact download redirect](https://docs.github.com/en/rest/actions/artifacts#download-an-artifact) using the job's read-only token on `api.github.com` only. It discards the token before fetching the ZIP. If cross-repository access is denied (403/404), or on a local run without a token, the public `nightly.link` URL supplies the bytes for that same run. In either case the runner verifies **GitHub's** artifact digest before extracting the CLI. A missing digest, mismatched hash or missing artifact fails the job. It never silently substitutes an older build.

GitHub Actions waits up to 45 minutes for that exact run, including time queued before any jobs exist. Once its Linux job completes, the runner checks for the artifact one last time without waiting for macOS. Local runs fail fast. If a build failed or an artifact expired, inspect the linked upstream run. A rate limit, missing artifact or hash mismatch is a **provisioning failure**, not evidence that a request changed. Never substitute an older revision, skip verification or mark the lane successful without a live run. To use a trusted local build instead, check out that exact SHA in a separate DefraDB.rs checkout, follow its build prerequisites and build `cargo build --locked -p cli`. From LazyDefra:

```sh
LAZYDEFRA_TEST_BINARY=/absolute/path/to/defradb.rs/target/debug/defradb \
LAZYDEFRA_TEST_COMMIT=53ebe6958da0b630383e7eed04f9bcdccd706681 \
cargo test --locked api::live::defradb_contract -- --ignored --exact --nocapture
```

Expect **one executed test**, not zero filtered matches. [The contract](../src/api/live.rs) launches a temporary loopback server with in-memory storage, P2P disabled and a disposable root. It exercises startup, health, version, CLI schema creation/listing, HTTP collections, indexes, GraphQL writes, ordered page traversal, search, a generated document read, read-only refusal, patch preview, write/readback, stale-edit refusal and commit history. The executable is trusted code. Do not point the test at a production database or run it with production credentials.

The query workspace also checks schema completion, a variable-bound query, `@explain` and a real subscription event. For stream failures, compare the `Accept: text/event-stream` negotiation, event names, JSON envelope and termination signal. Distinguish connection readiness from delivery of the first change; use a second request to create the change.

The same contract starts three additional loopback processes with P2P enabled. It checks peer resolution, the network map before and after adding replicators, disconnect/reconnect and actual document heads before and after a write. With a pinc CLI it also starts and stops a hub and checks the advertised loopback ticket. Keep libp2p addresses separate from pinc tickets. Preserve the algorithm tag on newer pinc IDs (`04.` followed by 64 hex digits); older builds use bare hex. Check `crates/database/pinc/src/addr.rs` and `commands/hub.rs` together. Use the [manual lab](usage.md#replication-lab) for topic behavior.

For the [timeline](usage.md#trace-replication), check the receiver's `/api/v1/events` SSE framing and `merge-complete` payload against a known replicated document. Do not interpret connection readiness, event counts or replicator completion as proof of matching heads. Verify subscription lists independently of `CollectionIDs` on replicators: these are opaque IDs, not collection names. Include mixed readable and unavailable IDs in a comparison.

[Network Playground](usage.md#network-playground) runs five additional nodes: direct push on the release, hub topics on pinc. Check `start --help`, the post-bind JSON log and peer ID against `/p2p/info` if readiness changes. Verify both sides of the cut, two distinct edits, the exact merge parents and all fixture heads. In a disposable directory export and replay the scenario, then interrupt a second replay and check that its processes and temporary root are gone.

On v0.20.0, use distinct nonzero TCP ports for HTTP and libp2p. The peer listener starts first and can take the planned HTTP port if given `/tcp/0`. A failed HTTP bind can still produce exit status 0. Pinc uses UDP and can select its own port.

On the release, `POST /p2p/replicators` starts asynchronous replay. Overlapping bursts can lose streams. Exercise Star with both the default three Notes and `fixtures = 10`. Check that each new target has all heads before the next enrollment, including after merging. The last sample must still include every node. The 15-second window is shared, not per peer. Keep `--replicator-retry-intervals` scoped to disposable libp2p nodes; do not resubmit mutations or enrollment on timeout.

On v0.20.0, a remote hangup clears active peers but not the local Kademlia route. Disconnect each crossing pair from **both** ends, even if already inactive. Do not apply that rule to pinc: the disconnecting side must explicitly redial. To exercise delayed libp2p discovery on a disposable Star, connect `n2` to `n5` about 500 ms after the first empty peer list on `n5`. Setup must close the new link and observe two clean snapshots at least 750 ms apart within five seconds. Repeat **after** isolation is reported: `w` must refuse to write, not silently restore the partition. Never count missing topology data as a clean snapshot.

[Advanced Query Studio](usage.md#advanced-query-studio) checks variable-bound plans on two profiles, known COSINE and BM25 ranks, transaction isolation, discard and commit. Check `handlers/graphql/transactions.rs`, `x-defradb-tx`, `identity token`, `FullTextIndexes` and `@explain(type: execute)` when upgrading. On Unix the current CLI also reads a protected document inside a signed transaction. Test a dropped commit reply with a disposable forwarding proxy: expect exactly one POST to `/tx/{id}`, then GET. v0.20.0 returns 405 for GET; never infer rollback from that. Upstream must return `committed` after a landed commit. Do not log authorization headers.

[Import and export](usage.md#import-and-export) runs before peer enrollment. Check a multi-page CSV and JSON round trip, a selected story with a renamed author, and a unique-index failure on row two. Verify that the restored story points to the newly returned author ID and row three was never submitted. Do not infer a rollback from a missing receipt.

[Automation](usage.md#headless-automation) checks a variable-bound GraphQL read against a live node alongside a closed loopback port and a read-only alias. Expect a failed exit, no second step and one row per profile per step. A separate successful run checks CLI output. When changing batch dispatch, also run `cargo test --locked --test automation` for process-level refusal, dry-run isolation and workflow validation. Verify `run --approve-writes replay` with a disposable scenario and no TTY.

If CI reports exit 101, look for a source annotation on the failed job. The runner reports the first LazyDefra source location in the failure backtrace and the tested DefraDB revision, without copying response bodies into the annotation. This identifies where the error surfaced, not necessarily the cause. Reproduce with the recorded revision; do not make a retry count as a pass.

## Agent checklist for an upstream change

1. **Classify the failure.** Save the LazyDefra SHA, server SHA, exact command and first failing operation. Check the release job independently. For a successful download followed by an early exit, inspect the startup log and run the matching executable's `--help`, `start --help` and `client --help`.
2. **Compare the contract.** Find the last green SHA from Actions. In a separate `sourcenetwork/defradb.rs` checkout, compare `git diff GOOD_SHA BAD_SHA -- crates/surfaces/http crates/entry-points/cli crates/engine/query tools/integration-test`. Replace both SHA names. Check renamed directories in older revisions. Use the specific upstream SHA, not a moving branch URL, in reports.
3. **Confirm on the wire.** Reproduce with disposable nodes. Record the method, route, query shape, status, content type and smallest sanitized response. Inspect the route and its handler as well as the spec. Check `/api/v1` versus `/api/v0`, casing, missing/null fields, response wrappers, empty success bodies, and GraphQL `errors` alongside `data`. For GraphQL, inspect the generated schema on a node with the test collection installed. Never replay a write to diagnose an ambiguous outcome.
4. **Patch the narrowest boundary.** Use the mapping below. Normalize release and upstream differences in the adapter, not in rendering code. Prefer a response-shape or safe read probe over a guessed version check. Keep every mutation single-shot. When a behavior truly cannot be supported, surface an actionable error rather than returning empty data.
5. **Lock the behavior down.** Add an offline regression test using a small, sanitized wire fixture for both shapes. Extend the live contract for new operations. Run both lanes and the failing SHA when available. Exercise the affected keys on both servers and confirm read-only, cancellation, stale-result and multi-node behavior. Run the [repository checks](../AGENTS.md#checks-and-delivery).
6. **Document and publish.** Note which server revisions were verified, changes in user-visible behavior, and any untested paths. Update the usage guide, relevant manuals, examples and keyboard help. Do not bump the pinned baseline merely to make CI green.

| Contract surface | Check upstream | Change here |
| --- | --- | --- |
| CLI flags, environment, exit statuses | `crates/entry-points/cli/src/cli.rs`, `commands/`, `config/` | `src/process.rs`, `src/config.rs`, `examples/local.toml` |
| HTTP routes, status and envelopes | `crates/surfaces/http/src/router`, `handlers/`, `handlers/openapi.rs.json` | `src/api.rs` |
| [Schema Studio](usage.md#schema-studio) | `handlers/schema.rs`, `handlers/index/go_api.rs`, `crates/foundation/lens/src/config.rs`, `crates/engine/query/src/sdl_parse` | `src/api/studio.rs`, `src/api/schema_view.rs`, `src/api/schema_change.rs` |
| GraphQL variables, explain, introspection and SSE | `handlers/graphql/`, `handlers/delivery.rs`, `crates/engine/query` | `src/api/query.rs`, `src/api.rs`, `src/app/query.rs` |
| Filters, paging, schema kinds, indexes and `_commits` | `crates/engine/query`, HTTP index handlers, upstream integration tests | `src/api/explore.rs` |
| [Document Time Travel](usage.md#document-time-travel) | `_commits` heads and links, `cid` reads, `_version`, `handlers/block.rs`, `defra-core/src/block.rs` | `src/api/history.rs`, `src/api/history/`, `src/api/live/replication/history.rs` |
| Single-document reads, patch semantics, CRDTs | `handlers/documents.rs`, `crates/engine/query/src/documents`, `crates/building-blocks/crdt` | `src/api/edit.rs`, `src/app/explorer.rs` |
| [Document Studio](usage.md#document-studio) | `handlers/documents.rs`, generated `add_` input types, nested GraphQL relation projections | `src/api/documents.rs`, `src/api/record.rs`, `src/api/relations.rs`, `src/api/live/documents.rs` |
| Replication and document heads | `handlers/p2p/`, the query engine's `_commits`, `commands/hub.rs` | `src/api/network.rs`, `src/api/heads.rs`, `src/api/topology.rs`, `src/process/hub.rs`, `src/api/live/replication.rs` |
| Portable transfers | `Fields`, `Kind`, `IsPrimary`, generated relation IDs, `showDeleted`, mutation inputs and receipts | `src/api/transfer/`, `src/api/live/transfer.rs` |
| User interactions and node isolation | Compare live results and error cases | `src/app.rs`, `src/app/input.rs`, `src/ui.rs` |

### Extension checks

Build the [node tools example](usage.md#extensions). Verify the cached panel and the explicit unsigned `/health-check` command on both server lanes. The extension interface version is independent of the server version. Run `cargo test --locked --bin lazydefra extensions::` for access boundaries, incompatible replies and workspace recovery. Reject an incompatible manifest with `--check`; in the TUI the error belongs in F11, not a startup failure. Test a slow command with Esc and confirm the child exits.

### Schema checks

Exercise names plus individual descriptions on v0.20.0 and complete definitions on current `main`. The live contract adds a self-referencing type, checks stale review refusal, adds a field and creates and drops an index. Verify successful empty bodies by reading the result, not by replaying a mutation. Check the Lens manifest shape separately: the studio previews it locally and never registers a transform.

### Document Studio checks

Check both relation directions and the returned ID of a create. The release can acknowledge a REST create without returning an ID; never follow an empty acknowledgement with another create. Verify a two-row edit with a competing writer, then check both IDs after deletion. To simulate lost responses on a disposable node, drop one acknowledgement after forwarding a write. Its outcome must remain unknown and the request count must stay at one.

### Time Travel checks

Confirm `_C` parents come from `heads`, direct field links from `links`, and current tips from `depth: 1`, not the maximum height. The live exercise requires two independently edited heads before making a merge. Compare both edits and the merge, then verify the original CIDs and unrelated field after restoration. Some builds return ancestors even with `_version(limit: 1)`; the historical tip must still match the requested CID. Use signed GraphQL edits to exercise `/api/v1/block/signed`. Test a changed byte under the same CID and an unavailable block separately. Do not accept server assertions in place of local hash checks.

### Monitor checks

Compare [capabilities](usage.md#node-monitor) with real `--help` output and introspection, not the advertised API number. The live contract checks both CLIs and verifies numeric fields under `p2p/sync/status` on a P2P-enabled node. A missing counter must not display as zero. Keep expensive storage scans and trial writes out of monitoring. Use fixed outcomes only in exported capability results, never server-provided labels, help text or error bodies.

### Identity and backup checks

For [Security Studio](usage.md#security-studio), compare `client query`, `client acp document` and `client encrypted-index` with the live keyring fixture. Exercise variables and a missing alias. Check the same protected ID as two actors before grant, after grant and after revocation. For deletion, legacy `ExistedAlready: false` and newer `RecordFound: true` both mean removed. Check actual visibility, not just exit status. Test explicit denial separately from empty results and offline transport. Never include key bytes or raw process diagnostics in the matrix.

On Unix the live contract uses an isolated file keyring and local document ACP. A protected row must be visible to its creator and absent for a second alias. Check `commands/client/acp/`, `collection describe` and `storage stats` when changing `src/process/operations.rs`. Current v1 builds also exercise policy bindings and storage. For `src/process/backup.rs`, compare `commands/client/backup.rs` and `handlers/backup.rs`: export privately, prevent overwrites and restore the reviewed bytes on a second server. Verify field values, not stable IDs. For JSON, pre-create matching schemas. Since [6d31cbe](https://github.com/sourcenetwork/defradb.rs/commit/6d31cbe885e38aa6d7c3a4459298649db1c06e2a) the CLI replaces its destination with a zstd CAR. Check `backup verify` and `backup inspect`, reject a truncated file and restore to an empty node with `application/vnd.ipld.car+zstd`. Do not log payloads or use a personal keyring to reproduce failures.

For newer [backup CLIs](https://github.com/sourcenetwork/defradb.rs/blob/e4947af9f7872114590d4f227931112de2aabaca/crates/entry-points/cli/src/commands/backup/mod.rs), compare `backup verify` with the final lines of `backup inspect`. Accept legacy `ok CID` only without a seal line. `ok CID unsealed` requires `sealed by: none`; `ok CID sealed by DID` requires the same DID. Exercise mismatches, incremental archives and truncation. Never log the DID or treat an unpinned seal as a trusted signer.

## Release checkpoint

1. Update the package version, manual headers and [install commands](../README.md#install) together. Run `bash scripts/package.sh` on each native host (Linux x86-64, Apple silicon macOS, Windows x86-64 with Git Bash and PowerShell). Push CI checks the extracted binary, starter workspace, examples, checksum rejection, install, repair and uninstall. Separately test upgrading from a previous release when available, exercise the installed TUI and render both manuals. Client checks on macOS and Windows do not imply live DefraDB support there.
2. Run `cargo audit --deny warnings` against the current RustSec database and the locked dependency graph. CI also runs this check daily. Resolve findings before tagging. Never skip the live contract because an upstream artifact was cancelled: test a newly resolved head and record the SHA that actually ran.
3. Require successful `main` push CI on **sourcenetwork/lazydefra** for the exact LazyDefra commit. Compare the two live jobs' success annotations with the expected DefraDB.rs commits. Create an annotated version tag on the tested commit with both server SHAs, test scope, installation link and known limits. Push the same commit and tag to Source Network and the `shahzadlone/lazydefra` Git mirror. Report any failed push separately; never move a tag.
4. Use `vX.Y.Z-rc.N` for a candidate, never `vX.Y.Z`. Only Source Network runs the [release jobs](../.github/workflows/release.yml). They check the primary CI run, build three native packages and publish candidates as prereleases with **Latest** disabled. Keep the stable install, formula and Arch pins unchanged. Mirror jobs are not release gates; do not rerun older mirror workflows.
5. Wait for **Verify published download** on all three Source Network runners. Each checks the release channel, signed archive, signed manifest, native installer, installed terminal, repair and removal. These checks run **after** publication. A failed or missing check blocks sign-off even if a release page exists. For a corrected candidate, use the next RC number.

For a checksum failure, check the exact archive name and digest. GNU manifests can use two spaces or a space and `*` before the name. Push CI exercises the archive-directory path with the installed client before tagging, including a Linux-style manifest on Windows. Missing, duplicate or mismatched entries for the native archive must fail before extraction.

### Release engineering checks

Use Rust from [rust-toolchain.toml](../rust-toolchain.toml) and Python 3.12. From a clean checkout:

```sh
cargo test --locked --test workspace --test automation
cargo build --locked --bin lazydefra
python3 -m venv .venv
.venv/bin/python -m pip install --require-hashes --only-binary=:all: -r scripts/terminal-requirements.txt
.venv/bin/python scripts/check-terminal.py target/debug/lazydefra
bash scripts/check-supply-chain.sh > target/dependency-licenses.tsv
```

**Terminal:** on Windows use `.venv/Scripts/python.exe` and `target/debug/lazydefra.exe`. The harness opens a disposable PTY or ConPTY, shrinks below the minimum and recovers, cancels a replay, exports a recipe twice and checks that the second attempt preserves the file. It switches profiles, exercises read-only refusal, cancels quit, then confirms quit and observes the managed test process disconnecting. Check the inherited input mode on all hosts, plus alternate-screen and bracketed-paste restoration on Unix. Unix compares the visible text with [reviewed screens](../tests/screens); ConPTY reflows output, so Windows checks visible states instead.

**Approvals:** at both sizes, verify the GraphQL target, draft and variables, then cancel and check the batch review excludes the observer. Snapshots mask the ephemeral loopback port and crop the batch dialog to omit the workspace behind it. The harness also holds a CLI reply until after switching to the observer; only the initiating profile should show the result.

**Recording:** only for an intentional UI change, install `Pillow==13.0.0` in that environment and DejaVu Sans Mono (regular and bold) on Linux. Run the terminal command with `--record` to replace the text snapshots and the [two stills and GIF](usage.md#replay-a-scenario) from the actual Star session. Inspect both sizes and every caption before committing, then rerun without `--record`. Never use an operator workspace or publish paths, tokens or document data.

**Performance:** after `bash scripts/package.sh` on Linux x86-64, run `python3 scripts/check-performance.py target/x86_64-unknown-linux-gnu/release/lazydefra`. The isolated workload uses 32 loopback profiles, a 50,000-collection catalog, 20 selection changes in a 140 × 44 PTY and three ten-row pages with one lookahead each. A separate batch measures overlapping CLI work. No real database is required.

| Measurement | Previous Linux preview | Maximum |
| --- | ---: | ---: |
| Key to highlighted name, p95 / worst | 35.4 / 35.5 ms | 125 / 500 ms |
| TUI peak resident memory | 57.2 MiB | 100 MiB |
| HTTP requests | 74 | 72 |
| Simultaneous probe requests | 32 | 8 |
| Concurrent CLI commands | 4 | 4 |

The previous build fetched both lists twice. Expect one health/version pair per profile, one catalog and peer list, and up to two requests per page at offsets 0, 10 and 20. Compare the Linux push summary with the same workload, not a debug build or a live network. Investigate regressions before changing the limits.

**Release inputs:** Linux CI records the sorted all-target dependency inventory. Review new license expressions and checksums before changing the allowlist; missing metadata, unpinned sources or toolchain drift fail the check. Native builds require Python 3 on `PATH` as `python`. [Notice collection](../scripts/notices.py) groups identical texts from the target's locked Cargo graph, including build dependencies, and copies Rust's `COPYRIGHT-library.html`. Inspect new crates for nonstandard filenames, vendored code and attribution obligations. Automation does not establish legal compatibility.

**Provenance:** the release job signs and verifies the three archives and `SHA256SUMS` against the tag and commit before publishing. Download those four files and `provenance.json` from the same [Source Network release](https://github.com/sourcenetwork/lazydefra/releases) into an empty directory. Set `tag` to the version tag and `commit` to the full reviewed commit SHA. Use Bash, a current [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify) and GNU coreutils:

```sh
set -e
repo=sourcenetwork/lazydefra
for file in SHA256SUMS lazydefra-"$tag"-{x86_64-unknown-linux-gnu,aarch64-apple-darwin,x86_64-pc-windows-msvc}.tar.gz; do
  gh attestation verify "$file" --repo "$repo" --bundle provenance.json \
    --signer-workflow "$repo/.github/workflows/release.yml" \
    --source-ref "refs/tags/$tag" --source-digest "$commit" --deny-self-hosted-runners
done
sha256sum --check --strict SHA256SUMS
```

Stop on a missing or unverifiable file. To additionally check GitHub's current repository association, sign in and repeat without `--bundle provenance.json`. From a trusted checkout of the same tag with the terminal dependencies active, run `bash scripts/package.sh "$tag" --archive-dir /absolute/path/to/verified/files` on the matching host. This executes the downloaded code, not a rebuild. The original Linux-only v0.1.0 predates attestations; use its [pinned install instructions](https://github.com/sourcenetwork/lazydefra/blob/a41422be7e106fc48f2f420c384365f0c0c04e31/README.md#install).

### Distribution checks

Run `bash scripts/check-upgrade.sh` on Linux x86-64 after `bash scripts/package.sh`. It upgrades separate disposable homes from v0.1.0 and the stable Linux asset pinned in the Arch recipe. Only the unversioned workspace needs a migration backup. The two binaries can still have the same version string; compare bytes, validate the old workspace, dry-run the saved query and check both files after removal. All three native jobs also reject bad checksums on initial install and repair. Confirm ordinary TUI startup works without GitHub, including with an unreachable node. With `--notify-updates`, try an unavailable release service and quit during the check. `--check-update` alone should match the canonical stable tag.

For the shutdown check, use a numeric loopback profile and a DNS server that receives requests but never responds in an isolated network namespace. Expect no DNS traffic by default. With `--notify-updates`, quit while GitHub resolution is pending: check **process exit**, not just terminal restoration. Neither quitting nor a timed-out `--check-update` should wait for the system resolver's longer timeout.

After verifying a new stable release, update the [formula](../Formula/lazydefra.rb) and [Arch recipe](../packaging/aur/PKGBUILD) in a **separate** change. Pin the GitHub source tarball digest for Homebrew (verify its commit against the annotated tag), and the Source Network Linux asset digest for Arch (compare `SHA256SUMS` and the GitHub asset digest). Reset `pkgrel` to 1 on a version bump. Regenerate metadata with `(cd packaging/aur && makepkg --printsrcinfo > .SRCINFO)`. Push CI builds the formula in a local macOS tap and uses an isolated Arch environment to check `.SRCINFO`, install the package and remove it. Never substitute a mirror archive or skip verification. Check that the tagged source and packages carry the approved licenses and notices before external submissions.

For Homebrew, compare the installed `COPYRIGHT-library.html` with the build compiler's notice under `share/doc/rustc` (rustup uses `share/doc/rust`). Remove the v0.2.0 formula's `inreplace` when the pinned source supports both layouts. A missing notice must fail the build.

## Maintaining the baseline

When deliberately raising the minimum release, get the Linux amd64 archive URL and digest from the official GitHub release. Verify the archive, inspect its executable name, and record the build's `/api/v1/version` commit (or `/api/v0/version` on older builds). Update the tag, digest, expected SHA and extraction path together in the runner. Keep fixtures for any wire shapes that remain supported. Update this page and rerun both lanes.

To rerun in GitHub, open **Actions → LazyDefra CI → Run workflow** on [Source Network](https://github.com/sourcenetwork/lazydefra/actions/workflows/ci.yml). The Git mirror skips CI jobs. These are integration checks, not a full spec diff: unexercised features such as remote transports and multi-hop delivery need their own tests when touched.
