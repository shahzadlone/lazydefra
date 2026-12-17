<p align="center">
  <img src="docs/assets/lazydefra.svg" alt="LazyDefra — DefraDB in your terminal" width="100%">
</p>

<p align="center">
  <strong>Switch nodes. Inspect documents. Run GraphQL. Keep your hands on the keyboard.</strong>
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img alt="Rust 2024" src="https://img.shields.io/badge/Rust-2024-ffc795?style=flat-square&amp;logo=rust&amp;labelColor=112235"></a>
  <a href="https://ratatui.rs/"><img alt="Built with Ratatui" src="https://img.shields.io/badge/TUI-Ratatui-74edd9?style=flat-square&amp;labelColor=112235"></a>
  <a href="https://github.com/sourcenetwork/defradb.rs"><img alt="For DefraDB.rs" src="https://img.shields.io/badge/database-DefraDB.rs-75d9ff?style=flat-square&amp;labelColor=112235"></a>
  <a href="man/lazydefra.1"><img alt="Manual sections 1 and 5" src="https://img.shields.io/badge/man-1%20%7C%205-cabaff?style=flat-square&amp;labelColor=112235"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> &nbsp;·&nbsp;
  <a href="#two-nodes-one-terminal">Two-node tour</a> &nbsp;·&nbsp;
  <a href="#keyboard-map">Keys</a> &nbsp;·&nbsp;
  <a href="#workspaces">Configuration</a> &nbsp;·&nbsp;
  <a href="docs/roadmap.md">Roadmap</a>
</p>

<p align="center">
  <img src="docs/assets/workspace.png" alt="LazyDefra terminal showing two local nodes, the selected collection, document data and recent activity" width="100%">
</p>

**LazyDefra** is a [LazyGit](https://github.com/jesseduffield/lazygit)-inspired terminal workspace for [DefraDB.rs](https://github.com/sourcenetwork/defradb.rs). Keep a local development node, a second test node and a remote endpoint in one view. The highlighted node sets the target. Switch back and its history, last result and activity are still there.

## Quick start

From this checkout, with stable Rust and a UTF-8 terminal of at least 64 × 18:

```sh
cargo install --locked --path .
lazydefra --init
lazydefra
```

Already running DefraDB on `127.0.0.1:9181`? You're connected to the default profile. Press <kbd>2</kbd> to browse collections or <kbd>a</kbd> to add a different endpoint. An offline indicator is normal if no server is running. LazyDefra never starts one automatically.

> [!TIP]
> The HTTP explorer works without a local DefraDB installation. For commands and managed processes, install the [DefraDB.rs CLI](https://github.com/sourcenetwork/defradb.rs/releases). Set `binary` to its name on `PATH` or an absolute path. The default is `defradb`; some releases ship `defra`.

## Two nodes, one terminal

Try the included [local workspace](examples/local.toml). It uses `defra` and two loopback ports. Both nodes run **in memory**, without P2P or a persistent keyring. Stopping a node discards its data. Use only for disposable development.

```sh
lazydefra -c examples/local.toml --check
lazydefra -c examples/local.toml -n alpha
```

### 01 &nbsp; Start alpha

Press <kbd>s</kbd>. Wait for the green health indicator or press <kbd>r</kbd>. If startup fails, open <kbd>5</kbd> and inspect the latest process output with <kbd>Enter</kbd>.

### 02 &nbsp; Give it a collection

Press <kbd>:</kbd> and enter the arguments after `defradb client`. Press <kbd>Enter</kbd> to review the target, then <kbd>y</kbd> to run.

```sh
collection add 'type Book { title: String }'
```

### 03 &nbsp; Write and inspect a document

Press <kbd>g</kbd>, enter this operation on one line, then confirm as above:

```graphql
mutation { add_Book(input: {title: "Dune"}) { _docID title } }
```

Press <kbd>r</kbd> then <kbd>2</kbd>. Highlight `Book` and press <kbd>v</kbd> to preview documents, or <kbd>Enter</kbd> for the schema. To choose the fields yourself, run `{ Book { title } }` with <kbd>g</kbd>.

### 04 &nbsp; Switch to beta

Press <kbd>1</kbd> → <kbd>j</kbd> → <kbd>s</kbd>. Beta's collection list should be empty: these nodes are isolated. Switch back with <kbd>k</kbd> to see alpha's result. Press <kbd>q</kbd> then <kbd>y</kbd> to stop both owned processes and exit.

## Keyboard map

| Panel | Focus | Contextual actions |
| :--- | :---: | :--- |
| **Nodes** | <kbd>1</kbd> | <kbd>a</kbd> add · <kbd>d</kbd> forget profile · <kbd>s</kbd> start or stop · <kbd>Enter</kbd> overview |
| **Collections** | <kbd>2</kbd> | <kbd>Enter</kbd> schema · <kbd>v</kbd> preview up to 10 documents |
| **Peers** | <kbd>3</kbd> | <kbd>Enter</kbd> inspect peer or endpoint error |
| **Detail** | <kbd>4</kbd> | <kbd>j</kbd> <kbd>k</kbd> scroll · <kbd>h</kbd> <kbd>l</kbd> pan · <kbd>Home</kbd> reset |
| **Activity** | <kbd>5</kbd> | Newest first · <kbd>Enter</kbd> inspect a line |

| Anywhere in the workspace | Action |
| :--- | :--- |
| <kbd>:</kbd> &nbsp; / &nbsp; <kbd>g</kbd> | Client command / one-line GraphQL. Use ↑ ↓ for history, Enter to review, `y` to run, `n` to cancel. |
| <kbd>Tab</kbd> &nbsp; / &nbsp; <kbd>Shift</kbd> + <kbd>Tab</kbd> | Cycle panels. Esc returns to Nodes or backs out of a dialog. |
| <kbd>j</kbd> <kbd>k</kbd> &nbsp; / &nbsp; <kbd>↓</kbd> <kbd>↑</kbd> | Navigate. Page Down and Page Up move ten rows. |
| <kbd>r</kbd> | Probe all nodes and reload collections and peers on the selected node. |
| <kbd>?</kbd> &nbsp; / &nbsp; <kbd>q</kbd> | Show help / quit. |

## Workspaces

`--init` creates `~/.config/lazydefra/config.toml` or `$XDG_CONFIG_HOME/lazydefra/config.toml`. Without a default file, interactive mode uses an in-memory `local` profile. Keep separate TOML files for different environments and switch with `-c FILE`.

```toml
binary = "defradb"
refresh_seconds = 5

[[nodes]]
name = "local"
url = "http://127.0.0.1:9181"

[[nodes]]
name = "staging"
url = "https://db.example.org"
readonly = true
```

Add profiles with <kbd>a</kbd>, Tab between fields, toggle read-only with <kbd>F2</kbd> and save with Enter. Edits persist immediately. To rename a node or change flags, close LazyDefra and edit the file. `--check` validates the workspace without testing credentials, executables, ports or release-specific flags.

<details>
<summary><strong>Local processes, remote endpoints and ownership</strong></summary>

- Omit `rootdir` to connect to an external node. LazyDefra never adopts or stops an existing server.
- Supply a unique absolute `rootdir` and loopback port to manage a local process. The add dialog sets `start_args = ["--no-p2p"]` for managed nodes. Configure separate P2P ports before enabling networking.
- `M` means managed, `PID` means an owned child, and `RO` means read-only. Health is independent of ownership. Disabled P2P can show an unavailable Peers pane while other operations work.
- A persistent file keyring may require `DEFRA_KEYRING_SECRET` in the environment. Configure it according to your DefraDB release. Only open trusted workspaces: they select a local executable and its startup arguments.

</details>

<details>
<summary><strong>Command syntax, identity and write safety</strong></summary>

- HTTP(S) exploration is unauthenticated. CLI targets must use HTTP and an IP address or `localhost` because DefraDB expects `--url IP:PORT`. For DNS and HTTPS use the HTTP explorer or GraphQL.
- `collection list` and `client collection list` are equivalent. Shell quoting works, but there are no pipes, redirection, expansion or interactive stdin. The CLI inherits its environment and DefraDB configuration.
- Use `--identity-name` rather than raw keys. Don't paste secrets. History is in memory only, scoped by node and input kind.
- `readonly = true` disables **all** free-form commands and GraphQL, including queries. Generated read previews remain available. Enforce actual permissions on the server.
- A timeout, interrupted request or CLI exit code 4 can leave a write's outcome unknown. Inspect the node before retrying.

</details>

## Manuals & development

[**lazydefra(1)** · commands and keys](man/lazydefra.1) &nbsp;·&nbsp; [**lazydefra(5)** · configuration](man/lazydefra.5) &nbsp;·&nbsp; [**Design**](docs/design.md) &nbsp;·&nbsp; [**Roadmap**](docs/roadmap.md)

```sh
man -l man/lazydefra.1
man -l man/lazydefra.5
```

<details>
<summary><strong>Install the manuals locally</strong></summary>

```sh
install -Dm644 man/lazydefra.1 ~/.local/share/man/man1/lazydefra.1
install -Dm644 man/lazydefra.5 ~/.local/share/man/man5/lazydefra.5
```

</details>

<details>
<summary><strong>Build and check a change</strong></summary>

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- -c examples/local.toml
```

Use the [two-node tour](#two-nodes-one-terminal) for a live CLI and HTTP smoke test.

</details>
