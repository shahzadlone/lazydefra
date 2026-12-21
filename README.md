<p align="center">
  <img src="docs/assets/lazydefra.svg" alt="LazyDefra — DefraDB in your terminal" width="100%">
</p>

<p align="center">
  <strong>A keyboard-driven workspace for <a href="https://github.com/sourcenetwork/defradb.rs">DefraDB.rs</a>, inspired by <a href="https://github.com/jesseduffield/lazygit">LazyGit</a>.</strong><br>
  Run a query on one node, inspect another, and come back to your result.
</p>

<p align="center">
  <a href="#install"><strong>Install</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md"><strong>Usage guide</strong></a> &nbsp;·&nbsp;
  <a href="#try-two-local-nodes"><strong>Try two nodes</strong></a> &nbsp;·&nbsp;
  <a href="#try-the-preview"><strong>Preview</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#data-explorer"><strong>Data explorer</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#query-workspace"><strong>GraphQL</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#replication-lab"><strong>Replication</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#workspace-automation"><strong>Groups</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#headless-automation"><strong>Automation</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#extensions"><strong>Extensions</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#keyboard-map"><strong>Keys</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#workspaces"><strong>Configuration</strong></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/workspace.png">
    <img src="docs/assets/demo.gif" width="100%" alt="LazyDefra previews Book documents on alpha, queries their titles with GraphQL, switches to beta, then returns to alpha's saved result.">
  </picture>
</p>

<p align="center">
  <sub>Recorded with two local DefraDB.rs nodes &nbsp;·&nbsp; <a href="docs/assets/workspace.png">Full-size screenshot</a> &nbsp;·&nbsp; <a href="docs/usage.md#run-a-client-command">CLI demo</a> &nbsp;·&nbsp; <a href="docs/usage.md#edit-a-document">Edit a document</a></sub>
</p>

<p align="center">
  <strong>Source Network</strong> &nbsp;·&nbsp; <a href="https://github.com/sourcenetwork/lazydefra">Repository</a> &nbsp;·&nbsp; <a href="https://github.com/sourcenetwork/lazydefra/issues">Issues</a> &nbsp;·&nbsp; <a href="https://github.com/sourcenetwork/lazydefra/pulls">Pull requests</a> &nbsp;·&nbsp; <a href="https://github.com/sourcenetwork/lazydefra/releases">Official releases</a><br>
  <sub><a href="https://github.com/shahzadlone/lazydefra">shahzadlone/lazydefra</a> mirrors Git commits and tags only.</sub>
</p>

## Install

**[LazyDefra v0.1.0](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.1.0) · Linux x86-64** (Ubuntu 24.04-compatible glibc). No Rust, Git, `sudo` or configuration file required.

```sh
curl -fsSL https://raw.githubusercontent.com/sourcenetwork/lazydefra/237df92f3198be18daae01685695bfbabbea599f/scripts/install.sh | bash -s -- v0.1.0
export PATH="$HOME/.local/bin:$PATH"
lazydefra --version
```

The [pinned installer](https://github.com/sourcenetwork/lazydefra/blob/237df92f3198be18daae01685695bfbabbea599f/scripts/install.sh) checks the release archive against `SHA256SUMS` and installs the binary and both manuals under `~/.local`. If needed, add the `export` line to your shell profile.

[**v0.1.0 usage guide**](https://github.com/sourcenetwork/lazydefra/blob/v0.1.0/docs/usage.md) · [Downloads and checksums](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.1.0) · [Offline install, upgrades and removal](docs/usage.md#native-installers)

**Looking for macOS, Windows or the new tools?** [Try v0.2.0-rc.3 alongside stable](docs/usage.md#release-candidate). The prerelease includes Linux x86-64, Apple silicon and Windows x86-64 binaries, both manuals and runnable examples. Use RC3 rather than RC2 for [backups with newer DefraDB builds](docs/usage.md#restore-into-a-fresh-node).

<details>
<summary>Build the same release with Cargo</summary>

With Git and [stable Rust](https://rustup.rs/):

```sh
cargo install --locked --git https://github.com/sourcenetwork/lazydefra.git --tag v0.1.0 lazydefra
```

Cargo installs the binary only, normally in `~/.cargo/bin`. There are no macOS or Windows binaries in v0.1.0.

</details>

<details>
<summary><strong>Homebrew or Arch Linux</strong> · v0.1.0 with both manuals</summary>

**Homebrew** builds the pinned release from source. Review the [formula](Formula/lazydefra.rb) before trusting it.

```sh
brew tap sourcenetwork/lazydefra https://github.com/sourcenetwork/lazydefra
brew trust --formula sourcenetwork/lazydefra/lazydefra
brew install sourcenetwork/lazydefra/lazydefra
brew test sourcenetwork/lazydefra/lazydefra
```

**Arch x86-64** uses the released Linux binary. From a checkout, review the [PKGBUILD](packaging/aur/PKGBUILD) and run as a regular user with `base-devel`:

```sh
(cd packaging/aur && makepkg -si)
lazydefra --version
```

These recipes live here, not in Homebrew Core or the AUR. [Upgrades, removal and checksums](docs/usage.md#package-managers).

</details>

**Already running DefraDB?** Open LazyDefra in your terminal:

```sh
lazydefra
```

The default profile checks `http://127.0.0.1:9181`. Press <kbd>2</kbd> to select a collection, then <kbd>v</kbd> to browse documents. For a remote node, press <kbd>a</kbd> to [add its URL](docs/usage.md#connect-to-a-running-node) and leave **Root directory** blank. No local DefraDB CLI is needed for browsing.

## Try two local nodes

**No database yet?** Start here after installing LazyDefra. You'll add a book to `alpha`, switch to `beta` and see why the book is only on `alpha`.

<details open>
<summary><strong>One-time setup · Linux x86-64</strong> — skip if you already have the sandbox</summary>

This downloads [DefraDB.rs v0.20.0](https://github.com/sourcenetwork/defradb.rs/releases/tag/v0.20.0), verifies its checksum and configures the [v0.1.0 example](https://github.com/sourcenetwork/lazydefra/blob/v0.1.0/examples/local.toml) in a new directory. It won't replace an existing sandbox or change your default workspace.

```sh
(
  set -eu
  sandbox="$HOME/.local/share/lazydefra/sandbox"
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  cd "$work"
  curl -fsSL https://github.com/sourcenetwork/defradb.rs/releases/download/v0.20.0/defra_v0.20.0_linux_amd64.tar.gz -o defra.tar.gz
  echo '654ecc7e48c88744a2d0bb3bd4697de95eec6b806b258c4ee2a639a871236c29  defra.tar.gz' | sha256sum -c -
  tar -xzf defra.tar.gz defra
  curl -fsSL https://raw.githubusercontent.com/sourcenetwork/lazydefra/v0.1.0/examples/local.toml -o local.toml
  sed -i -e 's|lazydefra/|lazydefra/sandbox/|g' -e "s|^binary = .*|binary = \"$sandbox/defra\"|" local.toml
  lazydefra -c local.toml --check
  mkdir -p "$HOME/.local/share/lazydefra"
  mkdir "$sandbox"
  mv defra local.toml "$sandbox/"
)
```

</details>

### Start the sandbox

Make sure ports `19181` and `19182` are free. Run this whenever you want a fresh session:

```sh
lazydefra -c ~/.local/share/lazydefra/sandbox/local.toml
```

| In the Nodes panel | What happens |
| :--- | :--- |
| <kbd>s</kbd> | Start `alpha`. Wait for a green dot and `PID`. Press <kbd>r</kbd> to refresh. |
| <kbd>j</kbd> then <kbd>s</kbd> | Select and start `beta`. Wait for its green dot. |
| <kbd>k</kbd> | Return to `alpha`. Check the header says `alpha` and `127.0.0.1:19181`. |

### Add your first book

**1. Create a collection.** Inside LazyDefra, press <kbd>:</kbd> and paste this one line **without** the colon:

```text
collection add 'type Book { title: String }'
```

Press <kbd>Enter</kbd> to review, then <kbd>y</kbd> to run. Wait for `exit status: 0` and press <kbd>r</kbd>. `Book` should appear under **Collections**.

**2. Insert a document.** Press <kbd>g</kbd> and paste this GraphQL mutation:

```graphql
mutation { add_Book(input: {title: "Dune"}) { _docID title } }
```

Press <kbd>F5</kbd> to review, then <kbd>y</kbd> to submit. Look for `Dune` and its `_docID` in **Detail**.

**3. See the difference.** Press <kbd>2</kbd> then <kbd>v</kbd> to browse `Book`. Press <kbd>1</kbd> then <kbd>j</kbd> to switch to `beta`. Its collection list is empty because this sandbox has replication disabled. Press <kbd>k</kbd> to return to `alpha`.

**4. Stop or keep exploring.** Press <kbd>?</kbd> for help or [continue the two-node tour](docs/usage.md#write-and-query-documents). Press <kbd>q</kbd> then <kbd>y</kbd> to quit and stop both nodes. **Stopping a sandbox node clears its in-memory data.**

## Try the preview

[**Download v0.2.0-rc.3**](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.2.0-rc.3) · [Verify and run without replacing stable](docs/usage.md#release-candidate) · [Release checks](docs/compatibility.md#release-checkpoint)

Features marked **on `main`** aren't in v0.1.0. Quit the release before opening the same sandbox in the preview. The commands below use `lazydefra-preview` for the preview executable.

<details>
<summary><strong>Build <code>lazydefra-preview</code> alongside the release</strong> · Git and stable Rust required</summary>

From a checkout of [LazyDefra `main`](https://github.com/sourcenetwork/lazydefra/tree/main), run:

```sh
cargo build --release --locked --target-dir target &&
  install -Dm755 target/release/lazydefra "$HOME/.local/bin/lazydefra-preview"
```

This leaves `lazydefra` and its release manuals untouched.

</details>

```sh
lazydefra-preview -c ~/.local/share/lazydefra/sandbox/local.toml
```

Start the nodes with the same keys as above. Press <kbd>F9</kbd> for [Schema Studio](docs/usage.md#schema-studio), <kbd>F8</kbd> for the [node monitor](docs/usage.md#node-monitor) or <kbd>Ctrl</kbd> + <kbd>P</kbd> to search for an action.

**Check for releases only when you want to.** Run `lazydefra-preview --check-update` once, or add `--notify-updates` when opening the workspace. [Release checks](docs/usage.md#release-notifications) are off by default and never install software.

**Sharing a workspace with v0.1.0?** Keep it unversioned. The preview reads it as-is. When you're ready to switch, [migrate with a backup](docs/usage.md#workspace-upgrades) without contacting any nodes.

### Split a five-node network

On `main`, press <kbd>F10</kbd> for [Network Playground](docs/usage.md#network-playground). You don't need to start `alpha` or `beta`. The sandbox CLI supports the default **Star**. With a current pinc build, press <kbd>t</kbd> for **Hub** before starting.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/playground.png">
  <img src="docs/assets/playground.gif" width="100%" alt="Five local nodes agree, split into west and east branches and converge on a two-parent merge">
</picture>

Press <kbd>s</kbd> to seed, <kbd>p</kbd> to partition, <kbd>w</kbd> to write on both sides and <kbd>c</kbd> to reconnect. Review each step with <kbd>y</kbd> and wait for its result. Compare the head suffixes for `n1` and `n5`. Press <kbd>d</kbd> then <kbd>y</kbd> to remove the run, or [export a recipe and replay it](docs/usage.md#replay-a-scenario).

## Inside the workspace

The **highlighted node** is the default target. Its name and endpoint stay in the header, even when you move to another panel. Workspace actions show their own target list.

| Focus | Panel | Try it |
| :---: | :--- | :--- |
| <kbd>1</kbd> | **Nodes** | Switch with <kbd>j</kbd> / <kbd>k</kbd>. Start or stop a managed node with <kbd>s</kbd>. |
| <kbd>2</kbd> | **Collections** | Press <kbd>Enter</kbd> for the schema, <kbd>i</kbd> for indexes or <kbd>v</kbd> for the [data explorer](docs/usage.md#data-explorer). |
| <kbd>3</kbd> | **Peers** | Inspect an active peer or see why the endpoint is unavailable. |
| <kbd>4</kbd> | **Detail** | Scroll results with <kbd>j</kbd> / <kbd>k</kbd> and pan long lines with <kbd>h</kbd> / <kbd>l</kbd>. |
| <kbd>5</kbd> | **Activity** | Inspect recent operations and managed process logs, newest first. |

From any panel, press <kbd>:</kbd> for a [client command](docs/usage.md#run-a-client-command) or <kbd>g</kbd> for the [GraphQL workspace](docs/usage.md#query-workspace). Review with <kbd>Enter</kbd> for CLI or <kbd>F5</kbd> for GraphQL. Check the target, then press <kbd>y</kbd> to submit. Press <kbd>?</kbd> outside the editor for help.

### Review a schema change

On `main`, press <kbd>F9</kbd> for [Schema Studio](docs/usage.md#schema-studio). Map relationships, compare two nodes and review SDL, migrations or index changes before writing to one node. [Watch the two-node demo](docs/assets/studio.gif).

### Find an action without leaving your panel

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/palette.png">
  <img src="docs/assets/palette.gif" width="100%" alt="Searching for the topology map from Peers, following gamma and returning to alpha without changing the command target">
</picture>

On `main`, press <kbd>Ctrl</kbd> + <kbd>P</kbd>, type `repl map` and press <kbd>Enter</kbd>. Follow a peer without changing your command target. <kbd>Esc</kbd> returns to your panel. The [command palette](docs/usage.md#command-palette) shows remapped keys and explains disabled actions. [Light and monochrome themes and mouse navigation](docs/usage.md#terminal-preferences) are optional.

### Check a node before you retry

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/monitor.png">
  <img src="docs/assets/monitor.gif" width="100%" alt="Beta goes offline. Its missing counters show question marks while alpha still reports measured zeroes. Inspect alpha’s capabilities and filter child logs.">
</picture>

On `main`, open the [node monitor](docs/usage.md#node-monitor) with <kbd>F8</kbd>. See failed probes alongside the last successful ones, inspect push queues, filter managed logs and compare available HTTP, GraphQL and CLI features. Preview a diagnostics report without exporting names, addresses, query text or logs.

### One query, two nodes

Write a multiline operation, complete fields with <kbd>Tab</kbd> and add JSON variables with <kbd>F2</kbd>. Save with <kbd>F4</kbd>, switch nodes and reopen with <kbd>F3</kbd>. [Inspect a plan or watch live changes →](docs/usage.md#query-workspace)

### Same query, different answer?

On `main`, press <kbd>F12</kbd> in the GraphQL editor, then <kbd>p</kbd>. Choose a second node and review both targets. [Advanced Query Studio](docs/usage.md#advanced-query-studio) shows where the results and plans differ, with separate request timings.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/advanced.png">
  <img src="docs/assets/advanced.gif" width="100%" alt="Comparing a query on two nodes and inspecting cosine and BM25 rankings on a three-document collection.">
</picture>

Try the [ranked search fixture](docs/usage.md#ranked-search) or [stage a write](docs/usage.md#explicit-transactions) and read it before deciding whether to commit.

### Search, inspect and edit

In the explorer, press <kbd>/</kbd> to search across the collection, <kbd>n</kbd> or <kbd>p</kbd> to page, and <kbd>c</kbd> to inspect the selected document's commits. Open a row with <kbd>Enter</kbd> and press <kbd>e</kbd> to [review a JSON patch](docs/usage.md#edit-a-document). LazyDefra shows the proposed changes, then reads the document back after a confirmed write.

On `main`, press <kbd>F4</kbd> in the explorer for [Document Studio](docs/usage.md#document-studio). Try it with the **Book** collection above: press <kbd>a</kbd>, select `title`, press <kbd>Enter</kbd>, type `Dune Messiah`, then press <kbd>Enter</kbd> and <kbd>F5</kbd>. Check the target before pressing <kbd>y</kbd>. Press <kbd>Esc</kbd> to reload the page.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/documents.png">
  <img src="docs/assets/documents.gif" width="100%" alt="Following a book to its author, returning to the book list and cancelling a two-document deletion.">
</picture>

### Take one story and its author to a fresh node

On `main`, mark stories with <kbd>Space</kbd> in the explorer. Press <kbd>F7</kbd> then <kbd>b</kbd> to see which authors will come along. Switch to a fresh node with the same schema, press <kbd>F7</kbd> then <kbd>r</kbd>, and review the new documents before writing. LazyDefra reconnects each story using the author's **new** ID.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/transfer.png">
  <img src="docs/assets/transfer.gif" width="100%" alt="Backing up selected stories on alpha, checking their shared author and restoring the selection on beta.">
</picture>

[Try a seeded CSV, map a column or restore a selection →](docs/usage.md#import-and-export)

### Which edit survived the merge?

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/history.png">
  <img src="docs/assets/history.gif" width="100%" alt="Comparing concurrent book titles, inspecting their merge and reviewing a single-field restore on a real node.">
</picture>

On `main`, press <kbd>F6</kbd> on a document. Pin one commit with <kbd>Space</kbd>, move to another and press <kbd>d</kbd>. Inspect a merge with <kbd>Enter</kbd> or check its Merkle path with <kbd>p</kbd>. [Document Time Travel](docs/usage.md#document-time-travel) can bring back one eligible value in a new commit without erasing either branch.

### Run one operation across a group

Press <kbd>W</kbd> to select profiles and compare collections, run a CLI command or reuse a GraphQL draft. Review every destination before submitting. Read-only profiles are skipped for free-form operations. [Watch the group demo](docs/usage.md#try-a-group) · [Customize groups and keys](docs/usage.md#customize-groups-and-keys)

### Run it without a terminal

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/headless.png">
  <img src="docs/assets/headless.gif" width="100%" alt="A dry run, approved workflow and readback on two writers, followed by an offline node causing a nonzero pipeline exit.">
</picture>

From the checkout, [build the preview](#try-the-preview) and inspect a three-step workflow. This dry run needs neither a running node nor the DefraDB CLI.

```sh
lazydefra-preview -c examples/automation.toml run --group development \
  --dry-run --show-data workflow examples/workflows/notes.toml
```

Check each target, command and variable. `observer` is read-only, so it stays out of the writes. Replace `--dry-run` with `--approve-writes` **only on fresh, running sandbox nodes**. [Run saved queries, replay a partition and consume JSON Lines in CI](docs/usage.md#headless-automation).

### Add your own panel

On `main`, [load the example extensions](docs/usage.md#extensions) and press <kbd>F11</kbd>. **Node pulse** compares the last health probe with a latency budget. **Direct health check** sends one fresh request after you approve the endpoint.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/extensions.png">
  <img src="docs/assets/extensions.gif" width="100%" alt="Reviewing a status-only panel, opening Node pulse and approving a separate direct health check.">
</picture>

Programs are off by default. Review the path, arguments and access before enabling one. **Only use trusted programs:** they run as your OS user, not in a sandbox.

### Who can see this document?

On `main`, open [Security Studio](docs/usage.md#security-studio) with <kbd>I</kbd> then <kbd>m</kbd>. Compare a protected read as `alice` and `bob`, review a reader grant, then run the same comparison again. An empty result is not proof of denial.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/security.png">
  <img src="docs/assets/security.gif" width="100%" alt="Two identities reading the same document before and after a reviewed reader grant in Security Studio.">
</picture>

Select a CLI alias with <kbd>I</kbd> then <kbd>i</kbd>. In the GraphQL editor, <kbd>F8</kbd> toggles signing for GraphQL and new transactions on that profile. The same menu lets you inspect encrypted indexes, check storage or [restore a backup](docs/usage.md#restore-into-a-fresh-node).

### Follow a document across three nodes

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/topology.png">
  <img src="docs/assets/topology.gif" width="100%" alt="Alpha sees two peers but pushes only to beta. Follow gamma and inspect its peer ID without changing the command target.">
</picture>

Press <kbd>P</kbd> then <kbd>t</kbd> to [explore the network map](docs/usage.md#explore-the-network-map). Follow a peer with <kbd>Enter</kbd> or pause the map with <kbd>p</kbd>. Disconnect a replica, edit a document and press <kbd>m</kbd> in the explorer to compare its heads. [Try the replication lab](docs/usage.md#replication-lab) with [current pinc](examples/replication.toml) or [v0.20.0 libp2p](examples/replication-release.toml).

On `main`, press <kbd>t</kbd> again to open the [replication timeline](docs/usage.md#trace-replication). Follow merge events on a receiver, filter by document ID, then compare up to ten documents across your workspace. A missing response is never counted as a match.

The topology view takes inspiration from [Edjroz's Meshscope](https://github.com/edjroz/meshscope). LazyDefra observes existing Rust nodes over HTTP rather than joining the mesh.

## See the workspace at rest

<details>
<summary><strong>Open the full terminal screenshot</strong> — two managed nodes, three collections, and two books</summary>

[![LazyDefra's five panels with alpha and beta online, Book selected, and two GraphQL results in the detail pane](docs/assets/workspace.png)](docs/assets/workspace.png)

The `PID` tags identify processes started by LazyDefra. The [example workspace](examples/local.toml) disables P2P, so the two nodes can hold different documents.

</details>

## Documentation

| Topic | Resources |
| :--- | :--- |
| **Using LazyDefra** | [Usage guide](docs/usage.md) · [Keyboard map](docs/usage.md#keyboard-map) · [Troubleshooting](docs/usage.md#troubleshooting) |
| **Running nodes** | [Workspace settings](docs/usage.md#workspaces) · [Example TOML](examples/local.toml) · [Read-only profiles](docs/usage.md#read-only-profiles) |
| **Terminal manuals** | [lazydefra(1)](man/lazydefra.1) · [lazydefra(5)](man/lazydefra.5) · [Install the man pages](docs/usage.md#manuals) |
| **Contributing** | [Workflow and terms](CONTRIBUTING.md) · [Design](docs/design.md) · [Production checkpoint](docs/roadmap.md#production-checkpoint) · [Phase 2 roadmap](docs/roadmap.md#phase-2-plan) · [DefraDB.rs](https://github.com/sourcenetwork/defradb.rs) |
| **Compatibility** | [Agent handbook](AGENTS.md) · [Upstream upgrade runbook](docs/compatibility.md) · [Release and main CI](https://github.com/sourcenetwork/lazydefra/actions/workflows/ci.yml) |

<details>
<summary><strong>Build and check a change</strong></summary>

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- -c examples/local.toml
```

Use the [two-node tour](docs/usage.md#two-node-tour) for a live CLI and HTTP smoke test.
See [release checks](docs/compatibility.md#release-engineering-checks) for the pinned toolchain, native terminal recordings, performance budgets, dependency inventory and artifact verification.

</details>

## License

LazyDefra is available under [MIT](LICENSE-MIT) **or** [Apache-2.0](LICENSE-APACHE), at your option. Dependencies retain their own terms. Starting with RC3, release archives include the project licenses, Cargo dependency notices and Rust standard library notices.

<p align="center"><sub>Built with <a href="https://www.rust-lang.org/">Rust</a> and <a href="https://ratatui.rs/">Ratatui</a></sub></p>
