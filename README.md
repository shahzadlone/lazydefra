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
  <a href="docs/usage.md#two-node-tour"><strong>Two-node tour</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#data-explorer"><strong>Data explorer</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#query-workspace"><strong>GraphQL</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#replication-lab"><strong>Replication</strong></a> &nbsp;·&nbsp;
  <a href="docs/usage.md#workspace-automation"><strong>Groups</strong></a> &nbsp;·&nbsp;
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

## Install

You'll need [stable Rust](https://rustup.rs/) and a UTF-8 terminal at least 64 columns wide and 18 rows tall.

```sh
git clone https://github.com/sourcenetwork/lazydefra.git
cd lazydefra
cargo install --locked --path .
lazydefra --init
lazydefra
```

`--init` creates a starter configuration once. After that, just run `lazydefra`.

| Where are your nodes? | Start here |
| :--- | :--- |
| **Already running locally** | The default profile points to `http://127.0.0.1:9181`. Press <kbd>2</kbd> to browse collections, then <kbd>v</kbd> to preview documents. |
| **On another host** | Press <kbd>a</kbd> to [add an endpoint](docs/usage.md#connect-to-a-running-node). Leave the root directory blank. No local DefraDB binary is required for HTTP exploration. |
| **I want a sandbox** | Install the [DefraDB.rs CLI](https://github.com/sourcenetwork/defradb.rs/releases) and follow the [two-node tour](docs/usage.md#two-node-tour). The example keeps both databases in memory. |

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

### One query, two nodes

Write a multiline operation, complete fields with <kbd>Tab</kbd> and add JSON variables with <kbd>F2</kbd>. Save with <kbd>F4</kbd>, switch nodes and reopen with <kbd>F3</kbd>. [Inspect a plan or watch live changes →](docs/usage.md#query-workspace)

### Search, inspect and edit

In the explorer, press <kbd>/</kbd> to search across the collection, <kbd>n</kbd> or <kbd>p</kbd> to page, and <kbd>c</kbd> to inspect the selected document's commits. Open a row with <kbd>Enter</kbd> and press <kbd>e</kbd> to [review a JSON patch](docs/usage.md#edit-a-document). LazyDefra shows the proposed changes, then reads the document back after a confirmed write.

### Run one operation across a group

Press <kbd>W</kbd> to select profiles and compare collections, run a CLI command or reuse a GraphQL draft. Review every destination before submitting. Read-only profiles are skipped for free-form operations. [Watch the group demo](docs/usage.md#try-a-group) · [Customize groups and keys](docs/usage.md#customize-groups-and-keys)

### Check access and restore documents

Press <kbd>I</kbd> to select a named CLI identity, compare access, inspect storage or [restore a document backup into a fresh node](docs/usage.md#identity-and-operations). The GraphQL editor and other HTTP views stay unsigned.

### Follow a document across three nodes

Press <kbd>P</kbd> to see peer links and manage subscriptions and replicators. Disconnect a replica, edit a document and press <kbd>m</kbd> in the explorer to compare its heads. [Try the replication lab](docs/usage.md#replication-lab) with [current pinc](examples/replication.toml) or [v0.20.0 libp2p](examples/replication-release.toml).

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
| **Contributing** | [Design](docs/design.md) · [Production checkpoint](docs/roadmap.md#production-checkpoint) · [Phase 2 roadmap](docs/roadmap.md#phase-2-plan) · [DefraDB.rs](https://github.com/sourcenetwork/defradb.rs) |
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

</details>

<p align="center"><sub>Built with <a href="https://www.rust-lang.org/">Rust</a> and <a href="https://ratatui.rs/">Ratatui</a></sub></p>
