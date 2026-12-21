[LazyDefra](../README.md) / **Usage guide**

# Using LazyDefra

[Install](../README.md#install) · [Connect](#connect-to-a-running-node) · [Two-node tour](#two-node-tour) · [GraphQL](#query-workspace) · [Data explorer](#data-explorer) · [Keys](#keyboard-map) · [Workspaces](#workspaces) · [Troubleshooting](#troubleshooting) · [Manuals](#manuals)

[![Running LazyDefra with two managed nodes, the Book collection selected, GraphQL results and a per-node activity log](assets/workspace.png)](assets/workspace.png)

**Read the header first.** In this screenshot, `alpha` is the target. `beta` is also online, but a command issued now goes to `alpha`. Pressing <kbd>1</kbd> then <kbd>j</kbd> changes the target to `beta`. Each node keeps its own last result, activity and input history for this session.

## Native installers

[Install v0.1.0](../README.md#install) on Linux x86-64 or read the [guide for that release](https://github.com/sourcenetwork/lazydefra/blob/v0.1.0/docs/usage.md). This page also covers features on `main`. The release predates the installer, so the quick start pins the installer separately from the binary.

**Offline install:** save the [installer](https://raw.githubusercontent.com/sourcenetwork/lazydefra/237df92f3198be18daae01685695bfbabbea599f/scripts/install.sh) as `install.sh`. Download `lazydefra-v0.1.0-x86_64-unknown-linux-gnu.tar.gz` and `SHA256SUMS` from the [release assets](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.1.0) into the same directory. From that directory, as your regular user:

```sh
bash install.sh v0.1.0 --archive-dir .
```

**Upgrade:** follow the new release's install instructions, then run `lazydefra --check -c /path/to/your/workspace.toml` if you use a workspace file. Don't repeat `--init`.

**Remove:** run `bash install.sh --uninstall` using the same installer. It removes only unchanged files it installed, not your configuration. It won't overwrite unmanaged binaries or manuals.

For development builds from a trusted checkout, use `cargo run --locked`. The checkout also includes [Unix](../scripts/install.sh) and [Windows](../scripts/install.ps1) installers for testing native packages; they require a matching archive. v0.1.0 has no macOS or Windows archive.

### Release candidate

[**v0.2.0-rc.3**](https://github.com/sourcenetwork/lazydefra/releases/tag/v0.2.0-rc.3) is for testing, not a stable upgrade. The archives include the client, both manuals, example workspaces, optional extension tools and [license notices](../README.md#license). The matching installers put the notices in `share/lazydefra` under the install prefix. They do not install DefraDB. Live server compatibility is tested on Linux; the other platforms are client builds.

In a **new empty directory**, download `provenance.json` and the archive for your system from that release. Use a current [GitHub CLI](https://cli.github.com/) to verify the signed archive **before** extracting it. The bundle avoids a GitHub login; verification can still need network access for trust material. Stop if verification fails. For a full check against the release commit, see [provenance verification](compatibility.md#release-engineering-checks).

**Linux x86-64 (glibc) or Apple silicon macOS** — run in Bash:

```bash
(
  set -e
  tag=v0.2.0-rc.3
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    Darwin-arm64) target=aarch64-apple-darwin ;;
    *) echo 'No matching Unix archive'; exit 1 ;;
  esac
  file=lazydefra-$tag-$target.tar.gz
  gh attestation verify "$file" --bundle provenance.json --repo sourcenetwork/lazydefra \
    --signer-workflow sourcenetwork/lazydefra/.github/workflows/release.yml \
    --source-ref "refs/tags/$tag" --deny-self-hosted-runners
  tar -xzf "$file"
  mv lazydefra lazydefra-preview
  ./lazydefra-preview --version
  ./lazydefra-preview --playground examples/scenarios/star.toml
)
```

**Windows x86-64** — run in PowerShell:

```powershell
$tag = 'v0.2.0-rc.3'
$file = "lazydefra-$tag-x86_64-pc-windows-msvc.tar.gz"
gh attestation verify $file --bundle provenance.json --repo sourcenetwork/lazydefra `
  --signer-workflow sourcenetwork/lazydefra/.github/workflows/release.yml `
  --source-ref "refs/tags/$tag" --deny-self-hosted-runners
if ($LASTEXITCODE) { throw 'Release verification failed' }
tar.exe -xzf $file
if ($LASTEXITCODE) { throw 'Extraction failed' }
Rename-Item lazydefra.exe lazydefra-preview.exe -ErrorAction Stop
.\lazydefra-preview.exe --version
.\lazydefra-preview.exe --playground examples/scenarios/star.toml
```

Press **a** to review, **n** to cancel and **q** to quit. No server or DefraDB executable is needed for this review. To run the experiment, [configure a trusted DefraDB CLI](#replay-a-scenario) first. To use the rest of the guide, run `./lazydefra-preview` (Windows: `.\lazydefra-preview.exe`) from the extracted directory. Keep shared workspaces [unversioned](#workspace-upgrades) while using v0.1.0. Delete the extracted directory when finished, after saving any files you created there.

### Package managers

Use one installation method per binary. Run `command -v lazydefra` to check which copy wins on `PATH`. Both recipes install the v0.1.0 client and manuals, not DefraDB or features marked **on `main`**. They pin different inputs: Homebrew verifies the source archive, Arch verifies the prebuilt Linux archive. Neither is a submission to an external registry.

**Homebrew:** review the [formula](../Formula/lazydefra.rb) and use the [tap commands](../README.md#install). The tap points at this repository, not Homebrew Core. It uses Rust at build time and the release's `Cargo.lock`. To upgrade after a formula change:

```sh
brew update
brew upgrade sourcenetwork/lazydefra/lazydefra
brew test sourcenetwork/lazydefra/lazydefra
```

To remove it, run `brew uninstall sourcenetwork/lazydefra/lazydefra` then `brew untap sourcenetwork/lazydefra`.

**Arch Linux x86-64:** install `base-devel` and review the [AUR-format recipe](../packaging/aur/PKGBUILD) from a trusted checkout. As a regular user in `packaging/aur`, run `makepkg --verifysource` then `makepkg -si`. For upgrades use a fresh copy of the updated recipe. Remove with `sudo pacman -R lazydefra-bin`. There is no need to run the native installer as well.

Never bypass a checksum failure. Verify the tag, repository and download, then start with a clean build directory. Use only [Source Network releases](https://github.com/sourcenetwork/lazydefra/releases). Older assets on the Git mirror were built separately and are not interchangeable.

### Release notifications

On `main`, use the [preview](../README.md#try-the-preview). Ordinary startup never checks for releases. It still probes your configured nodes.

```sh
lazydefra-preview --check-update
lazydefra-preview --notify-updates -c ~/.local/share/lazydefra/sandbox/local.toml
```

- `--check-update` works alone without a terminal, workspace or DefraDB. It prints the installed package version, the latest stable version and the release page. Exit zero means the comparison succeeded, even if a newer version is available. It compares versions, not Git commits.
- `--notify-updates` checks once in the background for that interactive session. See **Node overview** or press `?` from the workspace. A failed check displays **Release check unavailable**; keep working offline. Omit the flag next time to disable it. The option cannot be set by a workspace or workflow.
- Both use the public [Source Network release endpoint](https://api.github.com/repos/sourcenetwork/lazydefra/releases/latest) with a five-second timeout. GitHub sees the request and IP address, not your node list, aliases or queries. No assets are downloaded, no state is saved and no upgrade runs automatically. Use your original installation method to upgrade.

## Connect to a running node

After [installing LazyDefra](../README.md#install), run `lazydefra`. The starter profile checks `http://127.0.0.1:9181`. LazyDefra does not start a server automatically.

1. If the starter profile points to your server, select it. Otherwise press <kbd>a</kbd> to add a profile.
2. Enter a unique name, press <kbd>Tab</kbd> and enter an HTTP(S) origin, for example `https://db.example.org`. Do not include credentials, a path or `/api/v1`.
3. Leave **Root directory** blank. This makes the node external: LazyDefra cannot start or stop it. Press <kbd>F2</kbd> for [read-only mode](#read-only-profiles), then <kbd>Enter</kbd> to save.
4. Press <kbd>r</kbd> to refresh. Select **Collections** with <kbd>2</kbd>, move with <kbd>j</kbd> / <kbd>k</kbd>, then press <kbd>Enter</kbd> for the schema or <kbd>v</kbd> to see documents.

The HTTP explorer does not send credentials or require a local CLI. A green dot indicates a successful health check, not permission to read every endpoint.

## Two-node tour

This tour uses [examples/local.toml](../examples/local.toml) from the checkout. The recordings use the Linux [DefraDB.rs v0.20.0 release](https://github.com/sourcenetwork/defradb.rs/releases/tag/v0.20.0). The animations show actual terminal sessions with keystroke captions; pauses have been shortened.

> [!WARNING]
> The example runs isolated **in-memory** databases with development mode enabled, P2P disabled and no persistent keyring. Stopping a process discards its documents. Use disposable directories, never production data.

### Start both nodes

Install the [Rust DefraDB CLI](https://github.com/sourcenetwork/defradb.rs/releases) separately. The example expects `defra` on `PATH`. If your executable is called `defradb`, change `binary` in the example or a private copy. Check that ports `19181` and `19182` are available. From the repository root:

```sh
lazydefra -c examples/local.toml --check
lazydefra -c examples/local.toml -n alpha
```

1. On `alpha`, press <kbd>s</kbd>. Wait for the green dot or press <kbd>r</kbd>. The `M` label changes to `PID` while LazyDefra owns the child process.
2. Press <kbd>j</kbd> to select `beta`, then <kbd>s</kbd> to start it. Wait for the health check.
3. Press <kbd>k</kbd> to return to `alpha`. Check that the header says `alpha` and `http://127.0.0.1:19181`.

### Run a client command

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/client.png">
  <img src="assets/client.gif" alt="Press colon, enter a collection add command for Book, review the target, confirm, refresh the list and inspect the new schema." width="100%">
</picture>

[Still image of the command prompt](assets/client.png) · [Open the animation](assets/client.gif)

Press <kbd>:</kbd> and enter the following as **one line** in LazyDefra, not in your shell:

```text
collection add 'type Book { title: String }'
```

Press <kbd>Enter</kbd> to review the target and command. Press <kbd>y</kbd> to run, <kbd>Esc</kbd> to edit or <kbd>n</kbd> to cancel. Look for `exit status: 0` in **Detail**. Press <kbd>r</kbd>, then <kbd>2</kbd>. Highlight `Book` and press <kbd>Enter</kbd> to inspect its schema.

Type arguments after `defradb client`: `collection list` and `client collection list` are equivalent. LazyDefra supplies the endpoint and, for a managed node, its data directory. Quoting works; pipelines, redirection, shell expansion and interactive stdin do not. The runner needs an HTTP IP address or `localhost`. Use HTTP exploration or GraphQL for DNS and HTTPS endpoints.

### Write and query documents

Press <kbd>g</kbd> and enter this mutation. <kbd>Enter</kbd> inserts a line break. Review with <kbd>F5</kbd> and confirm with <kbd>y</kbd>.

```graphql
mutation { add_Book(input: {title: "Dune"}) { _docID title } }
```

The response should contain `data.add_Book` with a document ID and title. Check the result for `errors` even when the HTTP request succeeds. Repeat with a second title if you like. Press <kbd>2</kbd>, select `Book`, then press <kbd>v</kbd> to preview up to ten documents with `_docID` and up to eight scalar fields.

For titles alone, press <kbd>g</kbd>, clear the previous operation with <kbd>Ctrl</kbd>+<kbd>U</kbd> and run:

```graphql
{ Book { title } }
```

Press <kbd>1</kbd> then <kbd>j</kbd> to switch to `beta`. Its collection list will be empty on a fresh run. To reproduce the [README animation](assets/demo.gif), create `Book` on `beta` using the same client command, insert `A Wizard of Earthsea` instead of `Dune`, and open its preview. Press <kbd>1</kbd> then <kbd>k</kbd> to return to `alpha`. Its query result is still there. The two nodes are not replicating.

### Stop safely

In **Nodes**, select a process marked `PID` and press <kbd>s</kbd> then <kbd>y</kbd> to stop it. To exit, press <kbd>q</kbd> and confirm if prompted. LazyDefra stops owned processes only. It never adopts a server that was already running. Forgetting a profile with <kbd>d</kbd> does not delete its files.

## Query workspace

Press <kbd>g</kbd> on a writable node. Each node keeps its own draft, variables and submission history in memory. <kbd>Esc</kbd> closes the editor without clearing the draft. Paste multiple lines using a terminal with bracketed paste enabled.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/query.png">
  <img src="assets/query.gif" width="100%" alt="Editing a GraphQL operation and JSON variables, saving it on alpha and reopening it on beta.">
</picture>

[Still image of the editor](assets/query.png) · [Open the animation](assets/query.gif)

### Find a book on both nodes

Create `Book` on both nodes as in the [two-node tour](#two-node-tour). On `alpha`, clear the operation with <kbd>Ctrl</kbd>+<kbd>U</kbd> and enter:

```graphql
query FindBook($name: String!) {
  Book(filter: {title: {_eq: $name}}) {
    _docID
    title
  }
}
```

1. Try typing `tit` inside the selection and pressing <kbd>Tab</kbd>. Repeat to cycle matches; <kbd>Shift</kbd>+<kbd>Tab</kbd> cycles back. Opening the editor fetches names from this node's GraphQL schema. If introspection is unavailable you can still type and run an operation.
2. <kbd>F2</kbd> switches panes. In **Variables** enter `{"name":"Dune"}`. Use a JSON object, not a GraphQL argument list. Empty means `{}`. <kbd>Ctrl</kbd>+<kbd>U</kbd> clears only the focused pane.
3. <kbd>F4</kbd> saves both panes. Enter `Find book` and press <kbd>Enter</kbd>. Replacing an existing name needs <kbd>y</kbd>.
4. Press <kbd>F5</kbd> to review the target, operation and variables. Scroll with `j`/`k`, pan with `h`/`l`. Press `y` to send once or `n`/`Esc` to edit. Inspect **Detail** for both `data` and `errors`; **Activity** shows elapsed time.
5. Press `1`, `j`, `g` to open `beta`'s editor. Press <kbd>F3</kbd>, select `Find book` with `j`/`k`, then <kbd>Enter</kbd> to replace the current draft. Check the header, then review and run. An empty `Book` array is expected if only `alpha` has Dune.
6. Reopen with `g` and press <kbd>F6</kbd> to review the query with `@explain`. Confirm to inspect DefraDB's plan instead of fetching rows. This does not rewrite the draft. Explain is for queries, not mutations or subscriptions.

<kbd>F7</kbd> lists recent GraphQL submissions for this node, newest first. Enter loads the operation and variables without executing them. Alternatives to F3/F4/F5/F6 are Ctrl+O/S/R/E respectively. Submit one operation per document. Each editor accepts 256 KiB; the encoded request must fit in 512 KiB.

> [!WARNING]
> Explicit saves include **plain-text variables and operation text**. Never save credentials or sensitive data. The library is shared by profiles in this workspace, not sent to a node on open. Its filename appends `.lazydefra-queries.json` to the configuration path, for example `config.toml.lazydefra-queries.json`. Keep it out of version control. The library limit is 4 MiB.

**Signed GraphQL on `main`.** Select an alias with `I i`, open `g` and press **F8**. Check **Signed CLI**, the alias, endpoint and variables at review. F5 runs a query or mutation; F6 explains a query. Signing stays on for this profile until you toggle it off or quit. Clearing the alias blocks signed submission. Loading a draft changes neither the alias nor the signing mode. Autocomplete still uses unsigned introspection.

Signed submissions use the configured DefraDB CLI and keyring. There is no unsigned retry, including for missing aliases and unsupported subscriptions. LazyDefra launches the CLI once; the CLI can retry internally. The query and compact variables are each limited to 64 KiB and appear in process arguments. Use only non-sensitive inputs on a trusted machine. Shorter OS command-line limits can apply. A failed or empty mutation result is unconfirmed: check the node before repeating it.

### Watch changes

Clear both panes and enter `subscription { Book { title } }` in the operation pane. Press <kbd>F5</kbd>, then `y`. Wait for **Subscription · live**, then add a book to that same database from another client. Detail shows the latest event and its sequence number, not a replay of existing rows.

The stream occupies this node's foreground request. You can switch nodes and keep working. Return to the streaming node and press <kbd>x</kbd> to disconnect and reopen the original draft, even while waiting for the first event. A disconnected stream is not retried. Quitting closes all streams.

## Advanced Query Studio

On `main`, press **F12** from the workspace or GraphQL editor, or search for **Advanced Query Studio** with Ctrl+P. Use writable profiles. Check the targets and requests before `y`; `n` or Escape backs out. Scroll with `j`/`k`, pan with `h`/`l`, Home resets the view. Leaving a running request does not cancel it. Results also land in the original profile's Detail panel.

### Compare two profiles

Load [Find book](#find-a-book-on-both-nodes) and its variables on `alpha`, then press **F12 → p**. Select `beta` with `j`/`k`, press Enter and review both endpoints. Both profiles must be idle, without a tracked transaction and in unsigned GraphQL mode. Use `g` then F8 to change signing deliberately. Use a single query without `@explain`.

The nodes run in parallel. Each receives the same query and variables, then a separate `@explain` request. Times measure one client POST each, not engine CPU time. The report compares objects by key and arrays by position; use an explicit order for reproducible results. Inspect the changed paths, values and both plans. Errors or warnings make that comparison unavailable, not equal. Large sections are marked `[truncated]`. There is no shared snapshot.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/advanced.png">
  <img src="assets/advanced.gif" width="100%" alt="Comparing two Book queries and ranking three stories by vector similarity and full-text score.">
</picture>

### Ranked search

On a disposable node, use `:` to review and run:

```text
collection add 'type RankStory { embedding: [Float!] @index(vector: {dimensions: 3}) body: String @fulltext }'
```

In `g`, clear both panes and submit this once with F5, then `y`:

```graphql
mutation {
  add_RankStory(input: [
    {body: "desert sand", embedding: [1,0,0]},
    {body: "dune dune dune", embedding: [0,1,0]},
    {body: "dune and sand", embedding: [0.6,0.8,0]}
  ]) { _docID body }
}
```

In unsigned mode press **F12**, then `v` or `t`. Enter two lines, press **F5** to review, then `y`. Line one is `Collection field [limit]` (1–50, default 10). Input is limited to 60 KiB.

| Key | First line | Second line | Expected result on the fresh fixture |
| :--- | :--- | :--- | :--- |
| `v` | `RankStory embedding 2` | `[1,0,0]` | COSINE scores 1 and about 0.6. Use a nonzero numeric array matching the field dimensions. |
| `t` | `RankStory body 2` | `dune` | Repeated `dune` ranks above `dune and sand`; zero scores are excluded. Requires `@fulltext`. |

Match IDs to the mutation response. Configured indexes appear separately from the execution plan. Look for `vectorIndex` for actual index selection. BM25 reports totals, not per-term contributions; inspect K1, B, language and any `docsScored` counter. Ranking and `@explain(type: execute)` are separate reads; each can scan the collection. The v0.20.0 plan may report zero matches even for positive BM25 hits.

### Explicit transactions

1. Press **F12 → b**, review the endpoint and caller, then `y`. The default is unsigned. For signed transactions first choose `I i` and enable signing with `g` then F8. This needs a CLI supporting `identity token` and HTTPS or loopback. The opening authorization lasts at most 15 minutes; changing the CLI alias does not change the transaction. v0.20.0 lacks that CLI command. There is no unsigned fallback.
2. From the result press Escape then `g`. Enter `mutation { add_Book(input: {title: "Pending"}) { title } }` with empty variables. Press **F12 → r** and review with `y`. Only `r` runs inside this transaction. Ordinary F5/F6 and GraphQL batches are blocked for the draft. Other tools, including the CLI prompt, operate independently.
3. Escape returns to the menu. `p` lists submitted mutations and variables (256 KiB total), **not** a server diff. Use `g` to replace the draft with `{ Book { title } }` and **F12 → r** to read pending data. Subscriptions are not supported. If a mutation is uncertain, inspect and discard instead of committing.
4. Review `d` to discard. Check from outside that the row is absent. Repeat with `c` to commit instead. Confirm once with `y`. Use `o` for a status read while tracking a transaction.

> [!WARNING]
> Finish before quitting or restarting a server. IDs and pending requests are session-only. Quitting does not automatically discard. If a final reply is lost, LazyDefra checks the outcome once and never resends the write. If unresolved, use `o` again; `open`, `committing`, `unknown`, `indeterminate` or an unavailable lookup are not proof of rollback. v0.20.0 returns HTTP 405 for this lookup. Verify the data independently before further writes. `f` only forgets unresolved local tracking; it cannot undo a commit.

## Schema Studio

On `main`, use **F9** or search for **Schema Studio** with Ctrl+P. The header is your target. The studio uses unsigned HTTP, not the CLI identity. The map and comparison work on read-only profiles.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/studio.png">
  <img src="assets/studio.gif" width="100%" alt="Creating two related collections on alpha, comparing beta, reviewing a field migration and checking the index.">
</picture>

[Watch the two-node session](assets/studio.gif) · [Still image](assets/studio.png)

Start both nodes in the [two-node tour](#two-node-tour) with empty stores and select `alpha`. Press **F9** before each action below. In an editor, paste the example and press **F5** to preview. Enter inserts a newline. `Ctrl+U` clears the draft. Escape backs out one level; drafts stay in memory separately for each profile and action.

| Key | Try it |
| --- | --- |
| `a` | Add collections: `type Author { name: String books: [Book] } type Book { title: String author: Author }`. Check the target and SDL, then press `y` once. Press `r` to refresh Collections. |
| `g` | Follow `Author.books` to `Book` and `Book.author` back to `Author` in the relationship map. |
| `c` | Use `j`/`k` to select `beta`, then Enter. `-` is the current profile and `+` is the comparison profile. Nothing is copied. |
| `m` | Add a nullable string: `[{"op":"add","path":"/Book/Fields/-","value":{"Name":"subtitle","Kind":11}}]`. Review, cancel with Esc, then preview again before applying. |
| `i` | Create an ordered index: `Book byTitle title`. To inspect it, press `2`, select `Book` and press `i` outside the studio. |
| `d` | Drop that index: `Book byTitle`. Check its definition before confirming. |
| `l` | Preview a Lens manifest locally: `{"SourceCollectionVersionID":"old","DestinationCollectionVersionID":"new","Lenses":[{"Path":"rename.wasm"}]}`. Use real adjacent version IDs for planning. No file is opened, uploaded or executed. |

**Preview is not a server dry run.** SDL checks include syntax, duplicate names and referenced types. DefraDB validates directives, permissions and relationship rules on submission. Destructive or unsupported field transformations and Lens/WASM are preview-only. The Lens summary shows module order, direction and paths or encoded sizes, not a simulation of transformed documents.

Check the profile, endpoint and full proposal (`j/k` scroll, `h/l` pan, Home resets). Only an actionable review offers **y Apply once**. `n` or Esc returns to editing. LazyDefra rechecks definitions before applying and reads back the result. This is not an atomic lock. If the outcome is unknown or verification fails, inspect the node before trying again. Studio reads at most 128 collections per profile, with a 2 MiB response budget for definitions and a 20-second catalog deadline.

## Data explorer

Press <kbd>2</kbd>, highlight a collection, then press <kbd>v</kbd>. The explorer opens in Detail. The title shows the page number and whether more results are available. The bottom line identifies the selected document.

| Key | Inside the explorer |
| --- | --- |
| <kbd>j</kbd> / <kbd>k</kbd> | Select a row. Press Enter to fetch that document's stored fields, including lists. Related documents are not expanded. |
| <kbd>n</kbd> / <kbd>p</kbd> | Next / previous page. Page Down and Page Up work too. |
| <kbd>/</kbd> | Search all string fields case-insensitively or enter an exact document ID. `%` matches any sequence. Enter applies the filter from page one; submit an empty search to clear it. |
| <kbd>i</kbd> | Inspect the collection's indexes and execution details. Also works in Collections. |
| <kbd>c</kbd> | Show up to 50 commit records for the selected or open document, ordered by descending height. |
| <kbd>F6</kbd> | On `main`, open [Document Time Travel](#document-time-travel) on the selected or open document. |
| <kbd>r</kbd> | Reload the current page, preserving the filter. |
| <kbd>Esc</kbd> | Return from a document or report to the page, or from the page to Collections. |

Filtering and ordering run on the server. LazyDefra asks for ten rows plus one lookahead, ordered by `_docID`, and displays up to eight scalar fields per row. On `main`, generated relation IDs appear in the full document instead of taking up space in the list. Pages are not a snapshot: concurrent inserts or removals can shift offsets. Refresh before relying on a previous position.

### Document Studio

On `main`, press **F4** on a page or an open document. You can also search for **Document Studio** with Ctrl+P. The node in the header is the target. All requests use unsigned HTTP, not the selected CLI identity.

[Watch the walkthrough](assets/documents.gif) · [Still image of a deletion review](assets/documents.png)

| Key | In Document Studio |
| --- | --- |
| `r` | Read the current row as typed fields. Move with `j` / `k` and press Enter to inspect a value. |
| `l` | List visible related documents, including inverse links. Select one and press Enter. From its fields, `l` follows another relation. Esc steps back through the same links to the original page, filter, marks and selection. |
| `a` | Create one document, even on an empty page. Omitted fields use server defaults. |
| `u` | Update the selected document or marked rows. `(mixed)` means the original values differ. Only staged fields are sent. |
| `d` | Review deleting entire documents, not individual fields. Nothing is deleted at this step. |

**Try a field edit.** On the `Book` page, press `F4` then `u`. Highlight `title` and press Enter. Press Ctrl+U to clear the old value, type `Dune Messiah` without quotes and press Enter to stage it. Numbers, booleans, arrays and JSON fields take JSON values. `n` stages null on a nullable field. Backspace removes a staged change. Counters, reserved fields and relation objects aren't editable here.

**Prefer JSON?** F2 opens the staged fields as one object. For example, replace the buffer with `{"title":"Dune Messiah"}`. F5 accepts the object into the form; Esc discards this JSON edit. From the form, press **F5** to review. The original `e` shortcut on an open document still works.

**Try a safe bulk cancellation.** On a page with two or more rows, press Space, `j`, Space. Both rows show `[x]`. Press `F4` then `d`, check the count and both IDs, and press **`n`** to cancel. Marks belong to this page only. Changing pages, searching, reloading or submitting clears them. With no marks, update and delete target the selected row. From an open document they always target that document alone. Reads and links ignore marks.

**Before applying**, check the profile, endpoint, count, each ID and the proposed values. Use `j` / `k` to scroll, `h` / `l` to pan and Home to reset. Esc goes back; only **`y`** submits. Creation gets its ID from the server. Updates and deletes re-read each document before writing. This is not an atomic lock or a transaction: another writer can still race the check. Review each result separately. A stale row can be refused while another succeeds. An unknown outcome or failed readback may mean the write committed. Inspect the node before deciding whether to retry; never resubmit an entire batch to fix one row. Esc from results reloads the filtered page.

Read-only profiles allow only reads and links here. Reviews are limited to 256 KiB and 65,535 bytes per line. Links use the visible schema catalog and reject more than 16 relation fields or ten links in one field rather than showing a partial list. Use GraphQL for larger traversals.

### Document Time Travel

On `main`, select a document in the explorer and press **F6**, or search for **Time Travel** with Ctrl+P. This is a snapshot of one node's answers, not a live feed. Esc returns to the explorer. Close and reopen to refresh.

[Watch the branch comparison](assets/history.gif) · [Still image](assets/history.png)

1. **Read the graph.** Newest heights come first. Follow the lines down to parents. A head is a current tip, a merge has multiple parents, a branch has multiple children, and genesis is the starting commit. The numbers under the graph identify exact edges even when `…` folds lanes. `j` / `k` move, `h` / `l` pan, Home / End jump to the first / last row.
2. **Compare edits.** On a `concurrent` row press Space to pin it. Select its sibling and press `d` to see changed stored fields (`-` pinned, `+` selected). Esc, select the merge, and press `d` again. Space on the pinned row unpins it.
3. **Inspect a merge.** Enter shows the linked fields and their own heights and CIDs. Scroll to see values from both parents and the result. `written here` means a direct field link, not a value inherited from a parent. For a last-write-wins (LWW) register, higher field priority wins; at equal priority the larger canonical byte sequence wins, not necessarily the last value you typed. With more than two parents, compare individual rows.
4. **Check provenance.** Press `p` to verify a shortest visible path from an observed head to this commit. LazyDefra hashes the returned blocks and detached signatures and checks the parent links, named field links, heights and collection versions. `MISMATCH` means evidence conflicts. `Unverified` means it was unavailable or unsupported; for example, REST edits on v0.20.0 can be unsigned. Neither permits restoration.
5. **Restore one field.** On a writable profile press `r`, select a field and press Enter. Review the node, document, source CID and old and proposed values. `n` cancels; **`y` submits once**. This is an ordinary update, not a rewind. Check the result and press Esc to reload the page. Reopen F6 to see the new head above the existing commits.

Only changed, non-null LWW booleans, numbers, strings and dates under the same schema version are eligible. No counters, relations, lists or whole-document replacements. Restoration rechecks the path before review and checks the heads, schema and current document before writing. These checks are not a lock. Inspect uncertain results before deciding whether to retry.

> [!IMPORTANT]
> A verified path is relative to the head **reported by this node**. It does not authenticate the signer, validate the signature or field payloads, or prove a returned value. Historical values are the node's projections through the current schema. Only restore values you trust. Missing links or a cropped window (up to 64 composite commits) disable restoration and concurrency claims. A successful path check does not establish complete history.

### Edit a document

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/explorer.png">
  <img src="assets/explorer.gif" width="100%" alt="Searching for Dune Messiah, reviewing a title change, confirming the committed result and inspecting document history on alpha.">
</picture>

[Still image of the proposed patch](assets/explorer.png) · [Open the animation](assets/explorer.gif)

1. Open a document with <kbd>Enter</kbd>. Verify its `_docID` and the node in the header.
2. Press <kbd>e</kbd> and enter a **one-line JSON object** such as `{"title":"Dune Messiah"}`. Use existing top-level, last-write-wins fields. Omit unchanged fields. Lists and JSON values are replacements, not recursive merges. Counters, reserved fields and relationship objects are not editable here.
3. Press <kbd>Enter</kbd> to review `-` previous and `+` proposed values. Use `j` / `k` to scroll and `h` / `l` to pan. Press Esc to revise, `n` to cancel or `y` to submit once.
4. LazyDefra re-reads the document and refuses a stale edit. A successful patch is followed by another read, so the result shows **actual** changes from the original. Esc reloads the page. If a filter no longer matches the edited document, clear the filter to find it again.

> [!IMPORTANT]
> The pre-write comparison is not an atomic lock. Another writer can still change the document between requests. If the write outcome is unknown, readback fails or the result differs, reload and inspect the document and its commits before deciding whether to retry.

## Import and export

On `main`, press **F7** in the workspace or search for **Import and export** with Ctrl+P. In the GraphQL editor F7 still opens history. All transfers use unsigned HTTP, not your CLI alias. Read-only profiles can export visible data and generate files. Imports and restores require a writable profile with GraphQL signing off and no tracked transaction.

| Key | What moves |
| --- | --- |
| `e` | **All** visible documents in one flat collection, not just marks or search results. Ordered pages are not a snapshot; pause other writers. |
| `g` | A deterministic `.csv` or `.json` fixture file, **not** a node write. Use a collection with String, Int, Boolean, Float or Float32 fields and give a count and unsigned 32-bit seed. Boolean-only schemas allow two rows. |
| `i` | A flat file into an existing, empty collection. Map source columns to destination fields if needed. |
| `b` | A selection and its stored dependencies into a new LazyDefra selection `.json` file. |
| `r` | A selection file into existing, compatible empty collections. Not a flat JSON array or a [whole-node backup](#restore-into-a-fresh-node). |

Use **absolute paths** in a trusted, private directory. Symlinks are refused. Exports are plaintext and never overwrite an existing file. Treat CSV as data, not a spreadsheet: untrusted strings can be formulas. **Tab** changes fields, **Enter** prepares a preview. Check the node, path and counts. Use `j/k` to scroll, `h/l` to pan and `[` / `]` to inspect ten proposed creates at a time. Press **`n`** to edit or **`y`** to apply once. Changing the input file after review does not change the proposed writes.

### Try a seeded CSV

1. On a disposable node, add `type Sample { title: String pages: Int }` with [Schema Studio](#schema-studio). Refresh collections, select `Sample` and press **F7 g**. Enter a new path ending in `sample.csv`, check the collection and use `12 42` for count and seed. Review and save.
2. Open **F7 i**, enter that path and select `Sample` by name. Leave the mapping blank. Review rows 11 and 12 with `]`, then press `y`. Expect **12/12 verified**. A second import is blocked by the visible documents.
3. To try mapping instead, create a fresh `type Copy { name: String pages: Int }`. Import the same file into `Copy` with `{"title":"name"}`. Unmapped names pass through. A missing source, duplicate target, unknown field or malformed row blocks the entire preview.

Flat files are UTF-8 with either a JSON array of objects or a CSV header and one record per document. CSV supports quoted commas, doubled quotes and quoted newlines. `\N` is null; an empty text cell is an empty string. Double the leading backslash of literal text starting with `\`. String, date and blob cells are text; other cells use JSON. Generated document IDs are omitted. Use selection backups for stored relation IDs. Only last-write-wins values are supported. Limits: 10,000 rows, 100 MiB input, staged data or output, 256 KiB per source record and 128 KiB per normalized document.

### Restore a selection

Create the same related schema on both nodes, for example `type Scribe { name: String tales: [Tale] } type Tale { title: String pages: Int scribe: Scribe }`. On the source, [browse](#data-explorer) `Tale` with `v`. Mark up to ten rows on one page with Space. No marks means the current row; an open document always selects just itself. Press **F7 b** and review the included IDs. Switch nodes, press **F7 r**, enter the saved path and check the dependencies before confirming. [Watch the walkthrough](assets/transfer.gif) · [Still image](assets/transfer.png)

Stored outgoing links pull in their targets once, before their dependents. Inverse lists do **not** pull in siblings. Unreadable dependencies, cycles, incompatible fields, more than 100 documents including dependencies or a selection file over 2 MiB block the transfer. A restore creates documents, not schemas, permissions or history. **IDs may change.** Check the old → new receipt and open the restored relation in Document Studio.

> [!IMPORTANT]
> Imports check for visible documents and tombstones before review and again before creating anything. This cannot detect hidden rows or lock out other writers. Use a fresh destination you control. The server still enforces permissions, formats and indexes. Each create is separate. A failure stops the run and reports verified, failed or uncertain and unattempted rows. Quitting can interrupt a run. Inspect the destination before retrying; there is no automatic rollback or replay.

## Network Playground

On `main`, press **F10** or search for **Network Playground** with Ctrl+P. Unlike the [replication lab](#replication-lab), this experiment never targets your workspace nodes. It uses the workspace's **trusted DefraDB executable** to launch new development nodes on loopback with temporary data and no keyring. Use a trusted machine: other local users may be able to reach those ports.

Start with **Star** for DefraDB.rs v0.20.0 or current `main`. Before starting, **t** switches the built-in scenario to **Hub**, which needs a pinc build with `hub` and `--pinc-hubs`. The preview can run either experiment without a checkout.

| Key | What to look for |
| :--- | :--- |
| `s` | Seed three Notes on `n1`. Star checks matching heads before adding each successive push target. Hub uses topic subscriptions. All five nodes must agree. |
| `p` | Unsubscribe from the topic-only hub or remove the star pushes. Disconnect the last node and check both sides for up to five seconds. Two snapshots must show isolation, 750 ms apart on v0.20.0 or 250 ms on pinc. The hub stays up but does not relay peer connections. |
| `w` | Write `west` and `east` concurrently to the first Note on opposite sides. Look for distinct new heads on `n1` and `n5`. |
| `c` | Replay the eastern branch to `n1`. After observing both tips, write `revision: 1` to create a merge and push it to all peers. Both parent IDs and every fixture head must match the expected result. Hub mode then restores subscriptions. |

Review each action with **y** to proceed or **n** to cancel. Wait for the status before the next step. **a** reviews all four steps as one replay. The table is a checkpoint, not a live monitor: it shows the first Note's head suffixes. Pan with `h`/`l` for full branch and merge IDs. Agreement covers the fixtures, not unrelated data. The partition is an observed cut in DefraDB routes, not an OS firewall.

Direct pushes share a 15-second delivery window per checkpoint. If delivery through `n3` is inconclusive, for example, the run could not verify the first three nodes together. It stops without adding further targets or repeating a write. Disposable v0.20.0 nodes use shorter replication backoff intervals (1, 2, then 4 seconds); workspace nodes are unaffected.

[Watch the hub experiment](assets/playground.gif) · [Still image](assets/playground.png)

**r** replaces this run with a fresh seeded cluster. **d** stops and removes it. Both require confirmation. **Esc** cancels a review, interrupts an executing experiment and removes its run, or leaves an empty playground. Failed experiments clean up rather than replay writes. Ctrl+C exits LazyDefra; on Unix, TERM and HUP also request cleanup. A forced kill or power loss can leave temporary data behind.

### Replay a scenario

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/replay.png">
  <img src="assets/replay.gif" width="100%" alt="Reviewing the five-node Star, cancelling the run and exporting the scenario without starting any nodes">
</picture>

[Minimum terminal](assets/replay-small.png) · [Wide replay review](assets/replay.png) · [Record this session](compatibility.md#release-engineering-checks)

Press **e** then **y** to create `lazydefra-replay.toml` in the current directory without overwriting a file. The export contains the validated recipe and replay instructions, not workspace settings, comments from the input, logs, endpoints, identities or database contents. The seed controls fixture text, not keys, ports or commit IDs.

From the same directory, using the [sandbox](../README.md#try-two-local-nodes) for a Star replay:

```sh
lazydefra-preview -c ~/.local/share/lazydefra/sandbox/local.toml --playground lazydefra-replay.toml --check
lazydefra-preview -c ~/.local/share/lazydefra/sandbox/local.toml --playground lazydefra-replay.toml
```

`--check` validates files without running the CLI. The second command opens the scenario without polling workspace profiles. Press **a** then **y** to replay. For a Hub recipe, choose a workspace with a pinc CLI instead. Without `-c`, the default workspace supplies the binary, or `defradb` on PATH if there is no workspace.

See [star.toml](../examples/scenarios/star.toml) and [hub.toml](../examples/scenarios/hub.toml). A scenario is a separate TOML file (16 KiB maximum) with six required keys: `nodes` (2–5), `topology` (`star` or `hub`), `storage` (`memory` or temporary `regolith`), `seed` (0–4294967295), `fixtures` (1–10) and `schema`. Use `type Note { text: String revision: Int }`. Optional fields `extra1` through `extra8` accept nullable `String`, `Int`, `Float` or `Boolean`. Fixtures start with `text` set to `note-<seed>-<index>` from index zero and `revision` set to zero. Both storage modes are disposable.

## Replication lab

Press <kbd>P</kbd> (uppercase) from any panel. The header identifies the node that will receive changes. The lab does not use the GraphQL subscription stream: it changes the node's own P2P configuration. Use <kbd>Tab</kbd> between fields, <kbd>Enter</kbd> to review, `y` to submit once, `n` to edit or Esc to leave. A peer field accepts a full address or `@beta` to resolve the first advertised address of the workspace profile `beta`. Check that the source can reach that address before approving it.

| In the lab | Action |
| --- | --- |
| `t` / `i` | Open the interactive workspace map / inspect one node's addresses, peers, subscriptions, replicators and synchronization diagnostics. |
| `h` | Review starting or stopping the workspace's loopback pinc hub. |
| `c` / `d` | Connect / disconnect the selected node to or from a peer. Replicators may redial: remove the relevant replicator first. |
| `s` / `u` | Subscribe / unsubscribe one collection by name. |
| `+` / `-` | Subscribe / unsubscribe one document by ID. |
| `y` | Request synchronization of a document by ID and collection name. |
| `a` / `r` | Push one collection to a replicator / remove that collection from a replicator. Removal takes `@profile` or a peer **ID**, not a full address. |
| `m` | Compare document heads across workspace endpoints. From a document or row press `m` directly to fill in the ID and collection. On `main`, enter up to ten distinct IDs separated by commas. |

### Explore the network map

Press `P`, then `t`. LazyDefra reads addresses, active peers and configured replicators from **all workspace endpoints** while the map is open. It does not join the network. The focused profile can change without changing your command target.

[Watch the map in action](assets/topology.gif) · [Still image](assets/topology.png) · Recorded with three local pinc nodes on [DefraDB.rs `7b0ecb2`](https://github.com/sourcenetwork/defradb.rs/commit/7b0ecb29738776afe9de9540415dc97756d99560). In this example `alpha` is connected to `beta` and `gamma`, but only pushes to `beta`.

- **Tab / Shift-Tab** or **← / →** cycles through profiles, including isolated or unavailable ones. Wider terminals also show a profile list.
- **j / k** selects a peer. Page Up/Down moves ten, Home/End jumps. **Enter** follows a uniquely identified profile; unknown or ambiguous peers open details instead.
- **i** freezes the evidence for inspection: full peer ID, source addresses and read errors. Scroll with `j`/`k`, then Esc to return.
- **p** pauses or resumes snapshots; **r** refreshes once, even when paused. Automatic refresh follows `refresh_seconds`, skipping overlapping requests. **Esc** closes the map and cancels outstanding reads.

**ACTIVE** means the focused node listed that peer. **PUSH** means an outbound replicator was configured, even if there is no active link. `?` means that list was unavailable, not empty. “Seen ×N” counts reporting profiles, not independent nodes. Peers with multiple advertised routes appear once. Neither an arrow nor a push target proves replication; compare document heads with `m`.

### Trace replication

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/timeline.png">
  <img src="assets/timeline.gif" width="100%" alt="Beta reports incoming merges. After gamma disconnects, only one of two sampled documents matches across three nodes. Both match after reconnection.">
</picture>

[Open the recording](assets/timeline.gif) · [Still image of divergent heads](assets/timeline.png). The initial replay can produce several events for one document. Count matching head sets, not events.

On `main`, the map also reads collection and document subscriptions. **SUB** counts the focused profile's subscriptions, not documents in sync. Press `i` for names, document IDs and any collection IDs the selected push target reports. An empty push scope is not interpreted as “all”.

1. Open `P` → `t` on the workspace. Use Tab to focus a receiver, then `t` for the timeline. It keeps the last 200 entries until the map closes. Times are local seconds since opening the map. `ACTIVE` and `PUSH` changes compare consecutive successful lists by peer ID. An unavailable list creates a gap, not a disconnect. Brief changes between polls can be missed.
2. Press `e` to open the focused node's unsigned HTTP event stream. Wait for **SSE Live**, then make a change on another node from a second terminal. A `merge-complete` event reports a merge on the receiver, not the sender, final heads or a database-wide success rate. Repeats are possible. Restricted or unsupported streams may return no events or show **Unavailable**. There is no automatic reconnect or replay.
3. Press `/`, type a case-sensitive substring such as `PUSH`, a profile name or a document ID, then Enter. `j`/`k` scroll, `h`/`l` pan and Home resets both. Use `/`, Ctrl-U, Enter to clear. `e` stops the stream. Esc returns to the map and closes the stream. To freeze the timeline, pause on the map with `p` before opening it.
4. On the map press `m` to leave it and compare heads. Enter **one to ten distinct IDs** separated by commas, Tab to the collection, then Enter. Check every destination before `y`: all receive the same sample regardless of map focus. Esc or `n` returns to editing. The result separates matches, divergence and inconclusive reads per ID. The fraction covers **only those IDs** in that collection, not total replication progress. Repeat after reconnecting.

### Three-node walkthrough

Use **one** of these isolated workspaces with its matching executable. The two transports cannot communicate. Both examples run in development mode with ephemeral keys and in-memory data. Keep these loopback ports free and use only disposable data.

- **Current DefraDB.rs:** `lazydefra -c examples/replication.toml` uses [pinc](../examples/replication.toml). Start the hub with `P`, `h`, `y`, wait for **Ready**, then Esc. It admits any local peer. The CLI manages its persistent key under the hub root. Managed nodes with `--pinc-hubs={hub}` use its advertised address when started. Stopping the hub interrupts topics, not necessarily direct peer links.
- **v0.20.0:** `lazydefra -c examples/replication-release.toml` uses [libp2p](../examples/replication-release.toml). This release has no `hub` command. Skip the hub step.

1. Start `alpha`, `beta` and `gamma` with `s` in Nodes. On **each**, run `collection add 'type Note { text: String }'` via `:`. Press `r` to refresh.
2. Select `alpha`. In `P` → `c`, enter `@beta`, review the resolved address and confirm. Repeat with `@gamma`. Check `P` → `t` for the observed links.
3. On `alpha`, run `mutation { add_Note(input: {text: "one"}) { _docID text } }` via `g`, F5, `y`. In `P` → `a`, add each destination as a replicator for `Note`. Allow time for the initial replay. Open `2`, `v`, select the row, then `m`, Enter, `y`. The comparison sends the ID and collection to **all** configured endpoints. Inspect the evidence before sharing identifiers across environments.
4. On `alpha`, use `P` → `r` to remove `Note` from `@gamma`, then `P` → `d` to disconnect `@gamma`. Edit the document on `alpha` to `{"text":"two"}` in the [explorer](#edit-a-document). Compare again. A disconnected node with a different readable head is evidence of divergence. A stopped node is not.
5. Reconnect `@gamma` and add its replicator again. Allow delivery, then repeat `m`. Check the document itself on `gamma` too. A successful configuration request alone does not prove delivery.

`Converged` applies only to the sampled document heads, not the contents of an entire database. Missing, unreadable or incomplete evidence is not agreement. The [network map](#explore-the-network-map) shows one profile's observations at a time, not guaranteed bidirectional reachability. Quitting closes only owned processes.

## Identity and operations

Press **`I`** on a writable profile. The selection is local to that profile and session. Commands run against its endpoint and use its root directory if configured; external profiles share the CLI's default keyring unless configured otherwise. Use a trusted CLI, workspace and environment. Never put a private key in a prompt, query or TOML.

| Key after `I` | Operation |
| :--- | :--- |
| `l` / `i` | Select a keyring name with `j`/`k` and Enter, or enter an alias manually. Clear the alias and press Enter to return to the CLI default. Listing may not be available with system keyrings. |
| `n` | Inspect node access control and the node's public identity. This DID is **not** the caller. |
| `p` | List visible active collection policy bindings, optionally narrowed by exact collection name or policy ID. This is not the policy definition. |
| `s` | Read storage statistics from the running node, not an offline data directory. |
| `e` / `r` | Export a backup / review and restore a snapshot. |

**Aliases do not turn on signing.** The CLI resolves the name when signing; a listed key is only a candidate. Do not combine a selection with `--identity-name`. HTTP exploration, patches and the replication lab stay unsigned. The [query workspace](#query-workspace) and [explicit transactions](#explicit-transactions) default to unsigned HTTP. The pinned v0.20.0 CLI lacks the full policy bindings and storage commands; use current DefraDB.rs for those views.

### Security Studio

On `main`, press **I** or search for **Security Studio** with Ctrl+P. Use a writable profile with a trusted DefraDB CLI, an HTTP IP address or `localhost`, and an unlocked keyring. The two-node tour disables the keyring: use a separate development node with local document ACP and named identities for this exercise. Never export key material.

**Compare signed reads.** Press `m`. On the first line enter two to four distinct aliases separated by commas. On the following lines enter one to six resources, one per line. For example:

```text
alice,bob
Users
Book
```

For the *same document*, append a space and its exact ID to the collection name. Press **F5** and check the numbered resources and actors before `y`. This uses the listed aliases, not the selected alias. Each cell requests only `_docID`, with a limit of one. The report follows review order and does not print returned IDs or values. The matrix is a sample, not a complete list of permissions or an atomic snapshot.

| Result | What the read established |
| :--- | :--- |
| `visible` | One matching row was returned. No write permission is implied. |
| `hidden/empty` | No rows. The document might be absent or filtered by policy. |
| `denied` | An explicit authorization error, not just a missing document. |
| `signing failure` / `transport failure` | The CLI reported an identity problem / failed request. |
| `unknown failure` | No reliable conclusion. Check the CLI, endpoint and schema. |

**Change access.** Select the acting identity with `I i` first. Each of these actions opens a multiline draft. Press F5 to review, `n` or Esc to edit, Esc again to discard. Scroll with `j`/`k`, pan with `h`/`l`. Check the endpoint, signer and complete change before `y`. Changes are separate writes; inspect uncertain outcomes before retrying.

- `I a` adds a document policy from JSON. Editing creates a new policy, not an in-place replacement. The CLI returns a policy ID. Bind it separately when creating a collection. For example, use this policy with `type Users @policy(id: "POLICY_ID", resource: "users") { name: String }`, substituting the returned ID.
- `I +` grants a relationship and `I -` revokes it. Enter `Users DOC_ID reader RECIPIENT_DID` with the actual ID and recipient's public `did:key:z…` value. The recipient is not the signer. Repeat the matrix after each change. A receipt is not proof of effective access.

```json
{
  "name": "doc",
  "resources": [{
    "name": "users",
    "relations": [{"name": "reader", "types": ["actor"]}],
    "permissions": [{"name": "read", "expr": "reader"}, {"name": "update"}, {"name": "delete"}]
  }]
}
```

**Inspect encryption.** `I x` takes one collection name. It compares the selected alias's document visibility with the encrypted equality indexes reported by the CLI. Profile switches are startup intentions, not proof of live encryption at rest. A visible ID does not prove a field can be decrypted. No keys are requested or displayed.

[Watch the comparison and grant](assets/security.gif) · [Still image](assets/security.png)

### Restore into a fresh node

1. Use `I e` on a disposable development node. Enter a **new absolute path** in a private directory, review and press `y`. The DefraDB build determines the format, not the extension. Neither format is encrypted. Use a filesystem supporting hard links. LazyDefra refuses symlink paths and backups over 100 MiB.
2. Use a fresh development node and a matching CLI/server pair. **v0.20.0 JSON** contains visible documents only: create matching schemas first. IDs can change. **Full CAR + zstd** on newer builds includes definitions, history, policies and relationships: start empty. LazyDefra runs `backup verify` and `backup inspect` locally. Both must agree on the trailer and any reported seal.
3. Select the target identity independently. Use `I r`, enter the absolute path, then check the target, transport, format and counts. `j`/`k` scroll; `n` edits; Esc from the input cancels. Confirm with `y` only on the intended target. The reviewed snapshot is used even if the source file changes. Check counts, values and relations afterwards. Failures can leave partial writes; inspect before retrying.

**What the seal means:** `present` does not establish that you trust the signer. `unsealed` means the CLI found no seal; `not reported` means an older CLI did not say. LazyDefra does not pin a signer or request per-block signature checks. Use the standalone CLI if you need those checks, encrypted archives or incremental chains. The backup menu refuses encrypted input and refuses export if `DEFRA_BACKUP_PASSPHRASE` is set. The `:` prompt rejects `--passphrase-file` and `--key-identity`.

Export and named import use the CLI with `--development` on the **client**; that does not change the server. LazyDefra launches it once, but v0.20.0 may retry internally. With no selected identity, restore sends one unsigned HTTP request without retries. Use only development nodes you control and grant the minimum required read or update access.

## Headless automation

On `main`, [build the preview](../README.md#try-the-preview). `run` never opens the TUI or starts workspace nodes. From the checkout, preview a [workflow](../examples/workflows/notes.toml) without installing DefraDB or opening a socket:

```sh
cfg=examples/automation.toml
lazydefra-preview -c "$cfg" run --group development --dry-run --show-data \
  workflow examples/workflows/notes.toml
```

The [example workspace](../examples/automation.toml) has two writers and a read-only alias. To try the workflow, use a private copy with the correct CLI path, point `cfg` at that copy and start both **fresh** nodes in the TUI in another terminal. Leave them running. Review the dry run again against that file, then:

```sh
lazydefra-preview -c "$cfg" run --group development --approve-writes --show-data \
  workflow examples/workflows/notes.toml
lazydefra-preview -c "$cfg" run --all --show-data collections
```

The workflow creates `Note`, inserts a note with a variable, then reads it. It isn't idempotent. Inspect each node before repeating a failed or interrupted operation. Use a trusted workspace, CLI, environment, saved queries and workflow; review changes between invocations. A dry run validates locally, not server capabilities, schema or authorization.

### Choose a task

Use an existing workspace and **one** selector: `-n alpha` before `run`, or `--group writers`, repeated `--target alpha --target beta`, or `--all` after it. There is no implicit first node. Put run flags before the task. The same 32-profile limit, workspace order and endpoint exclusions as [W](#workspace-automation) apply. A read-only alias never blocks a later writable profile for a free-form operation.

| Task | What runs |
| :--- | :--- |
| `collections` | Generated HTTP read; read-only profiles allowed. |
| `client 'collection list'` | One quoted client command per eligible target. No shell, endpoint/root override or batch identity option. Uses CLI defaults, not a TUI session alias. |
| `query 'Find books'` | The operation and variables saved with F4 in this workspace. |
| `graphql '{ Note { text } }'` | One unsigned operation. Append `--variables '{"n":1}'` for a query declaring `$n`. No subscriptions or TUI transaction. |
| `workflow FILE` | Version 1 TOML, 1–16 `[[steps]]`, 256 KiB total. Set `action` to one of the four tasks above. For `client` add `command`, for `query` add `name`, for `graphql` add `query` and an optional JSON object **string** `variables`. No nested workflows, selectors or approvals in files. |
| `replay FILE` | **No selector.** Use the workspace binary, or `defradb` if the default workspace is absent. Run a [Playground scenario](#network-playground) in a disposable cluster, verify both parents and all heads, then tear it down. |

All client commands, free-form GraphQL (including saved reads) and replay require `--approve-writes` or `--dry-run`, never both. Excluded targets are not contacted. The entire workflow is checked before step one. If any step lacks an eligible target, nothing runs. A runtime failure lets the other targets in that step finish but prevents all later steps. Up to four targets run concurrently. No rollback or automatic resubmission by LazyDefra; a CLI may retry internally. A successful response is not proof of a write: verify affected rows.

### Scripts and CI

[Watch the workflow and offline failure](assets/headless.gif) · [Still image of the per-target results](assets/headless.png). The recording uses a private copy of the example workspace with one extra offline profile outside `development`.

Stdout is JSON Lines, version `1`. Each workspace row identifies `step` (one-based), `action` (saved queries resolve to `graphql`), `name`, `url`, `readonly`, `may_write` and `status`. Status is `planned`, `ok`, `skipped`, `failed`, `blocked` or `not_run`; inspect `reason` when present. A blocked plan ends with a `blocked` summary; input errors emit `invalid`. Replay emits one record with the scenario and, on success, `verified_parents`. CLI syntax errors use stderr.

Exit **0** for a valid preview or successful execution (skips allowed), **1** on execution or output failure, **2** on invalid or refused input. Check both the exit status and any required targets. `--show-data` includes `data`: collection names, CLI stdout, the GraphQL envelope or error detail. In a dry run it shows the proposed CLI arguments or GraphQL inputs. Keep these private; even summary rows identify nodes. Don't put secrets in command lines, workflow files or CI logs.

```bash
# Require every writer to succeed, with no skipped profiles.
set -o pipefail
lazydefra-preview -c "$cfg" run --group writers collections |
  jq -se 'any(.[]; .status == "ok") and all(.[]; .status == "ok")'

# No TTY or running workspace nodes needed. Use a trusted matching CLI.
lazydefra-preview -c "$cfg" run --dry-run replay examples/scenarios/star.toml
lazydefra-preview -c "$cfg" run --approve-writes replay examples/scenarios/star.toml
```

## Extensions

On `main`, add a panel or command with **`--extensions FILE`**. No programs are discovered or enabled automatically. Manifests are separate from workspaces and cannot be used with `run`, `--init` or `--playground`.

### Try Node pulse

From a trusted checkout, [build the preview](../README.md#try-the-preview), then put the [manifest](../examples/extensions/desk.toml) beside its [example executable](../examples/node_tools.rs):

```sh
cargo build --locked --example node_tools
cp examples/extensions/desk.toml target/debug/examples/
desk=target/debug/examples/desk.toml
lazydefra-preview --extensions "$desk" --check
lazydefra-preview -c examples/local.toml --extensions "$desk"
```

The native preview archive also includes both files under `examples/extensions/`. The installer doesn't enable or install extensions. `--check` validates the manifest format, **not** the executable or its behavior. A bad manifest fails validation; interactive mode still opens the workspace and shows the error in F11.

1. Press **F11** or search for **Extensions** with Ctrl+P. Select **Node pulse** with `j`/`k`. Press Enter to review the executable, arguments and status access. Scroll with `j`/`k`, pan with `h`/`l`, reset with Home. `n` or Esc cancels.
2. Press `y` to enable, **then Enter** to open. The panel works offline. `r` takes another snapshot from the normal health timer; it doesn't send a new request. Change `"100"` in the manifest to adjust the latency budget in milliseconds and restart to reload.
3. On a writable profile with a running server, press Esc, select **Direct health check**, then Enter and `y` to enable. Press Enter again to inspect the exact JSON input. `y` runs it **once**. This example makes one unsigned `GET /health-check` with no redirects. Other commands may write. Read-only profiles block all extension commands.
4. Esc returns to the list. `d` disables the selected program. A grant covers one profile at a time; enabling it elsewhere replaces the previous grant. Restarting clears all grants.

[Watch the session](assets/extensions.gif) · [Still image](assets/extensions.png)

**Trust the whole program, not just the data request.** These are native processes with your OS user's file and network permissions, not a sandbox. Check the path, directory, executable and arguments for changes. Keep secrets out of arguments: they are displayed and may appear in process lists. LazyDefra clears the inherited environment, uses a fresh temporary working directory and does not forward credentials, CLI identities, root directories, queries, documents or logs.

### Write a v1 integration

Use a UTF-8 TOML file of at most 64 KiB. Set `version = 1` and provide 1–32 `[[extensions]]` entries. Each requires a unique `name` (1–40 ASCII letters, digits, spaces, `.`, `_` or `-`, no surrounding spaces), `kind` (`panel` or `command`), `access` and `executable`. Paths are absolute or relative to the manifest, never searched on `PATH`. Windows requires native `.exe` files; the suffix may be omitted. Optional `args` is a literal list of up to 32 single-line strings of at most 1,024 bytes each. No shell or template expansion.

Read one newline-terminated JSON object on stdin. `version` and `kind` are always present. The chosen `access` adds **only** the corresponding field:

| Access | Extra input | Allowed for |
| --- | --- | --- |
| `none` | None | Either |
| `status` | `status` with `online`, `latency_ms`, `readonly`, `managed`. Unknown health and unavailable latency are `null`. | Either |
| `endpoint` | `endpoint` with the reviewed HTTP(S) origin | Commands only |

For example, a status panel receives `{"version":1,"kind":"panel","status":{"online":true,"latency_ms":8,"readonly":false,"managed":true}}`. Return a single JSON object on stdout, for example `{"version":1,"text":"Healthy\n8 ms"}`, and exit successfully. Use nonempty plain text, LF for line breaks and no terminal controls. Output cannot trigger host actions. Each direction is capped at 64 KiB; stderr is discarded.

Finish within five seconds and don't leave background processes. Esc or Ctrl+C during a run cancels it. Cancellation, timeout, launch failure, nonzero exit or an invalid response disables that entry. LazyDefra stops the direct child, not arbitrary detached processes. It cannot undo changes. Check the target before enabling or running again.

## Workspace automation

**`W`** opens a target selector, initially marking only the current profile. Use `j`/`k` to move, Space to toggle a row, `a` for all or `n` for none. Tab replaces the selection with the next named group, in alphabetical order. Up to 32 profiles can be marked for a run.

| Key inside `W` | Review before submitting |
| :--- | :--- |
| `c` | Compare sorted visible collection names. This generated read includes read-only profiles. |
| `:` | Enter one client command. Each eligible target uses its own CLI identity, endpoint and configured root. Set aliases in `I` first, not in the batch command. |
| `g` | Run the current profile's draft and variables via unsigned HTTP. Signed drafts and subscriptions require a single node. Targets in signed mode are skipped. |
| `b` | Reopen the last results, including pending requests. |

Review **RUN** and **SKIP** lines, target URLs and the operation. Use `j`/`k` to scroll, `h`/`l` to pan, Home to reset, `n` to go back or `y` to submit. CLI and free-form GraphQL can write, so **read-only profiles are excluded**. Busy profiles and repeated endpoints (including HTTP `localhost` vs `127.0.0.1`) are skipped, not queued for later. Different DNS names or proxies may still point to one server. Only group nodes you intend to contact together.

Results stay in workspace order. **Reference** is the first successful row; **Match** or **Different** compares the displayed data, not database state. CLI comparison uses stdout, GraphQL uses the JSON response. Errors and skipped targets are never matches. Enter opens one result; Esc returns to the list or closes it. Closing the view does not cancel a run. LazyDefra runs up to four targets concurrently, once each, with no rollback or automatic resubmission. The CLI itself can retry. Check unknown outcomes individually before taking further action.

### Try a group
<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="assets/automation.png">
  <img src="assets/automation.gif" width="100%" alt="Selecting the development group, reviewing a collection command for alpha and beta, skipping the read-only observer and comparing results.">
</picture>

[Still image of the target review](assets/automation.png) · [Open the animation](assets/automation.gif)


Run `lazydefra -c examples/automation.toml` with the [v0.20.0 example](../examples/automation.toml); for a newer executable change `binary` in a private copy. Start `alpha` and `beta` with `s`. `observer` is a read-only alias for `beta`, not another server.

1. Press `W`, Tab, `:`. Enter `collection add 'type Note { text: String }'`. Check both targets and the skipped observer, then `y`.
2. Close the results with Esc. Press `W`, Tab, `c`, `y` to compare names. Open a result with Enter.
3. In this example **`G`** opens GraphQL and **`R`** refreshes. Prepare `{ Note { text } }`, press Esc, then `W`, Tab, `g` to review the same query across the group.

### Customize groups and keys

Add top-level tables to your TOML, after global settings. Group members must name existing profiles exactly, once per group. Remove a profile from its groups in the file before forgetting it in the TUI.

```toml
[groups]
development = ["alpha", "beta"]

[bindings]
query = "G"
refresh = "R"
workspace = "B"
```

The six configurable browse shortcuts are `query` (`g`), `command` (`:`), `refresh` (`r`), `lab` (`P`), `operations` (`I`) and `workspace` (`W`). Choose one uppercase ASCII letter or swap remappable defaults. Conflicts and unknown actions fail `--check`. Press `?` to see the effective keys. Menus, editors and confirmation keys do not change.

## Node monitor

[Watch the three-node monitor](assets/monitor.gif) · [Still image](assets/monitor.png). With `beta` stopped, compare its unavailable counters with the zeroes reported by `alpha`.

On `main`, press **F8** or use **Ctrl+P** → `monitor`. Move with ↑ / ↓ or Tab / Shift+Tab. The monitor header names the profile under inspection, **not a new command target**. Esc returns to the previous panel and node.

- **Health:** the last 24 completed health probes per profile, oldest first. `+` means the health check succeeded; `x` means it failed. Latency includes the optional version lookup. Offline means the probe failed, not necessarily that the process stopped. Age greater than twice `refresh_seconds` is marked stale.
  LazyDefra checks up to eight profiles at once. A slow sweep can span several refresh intervals; repeated ticks don't queue extra copies. Latency excludes time waiting for a slot. Pausing drops queued probes, not those already in flight.
- **Sync:** the focused node's `/api/v1/p2p/sync/status` supplies pending DAGs, active and queued push jobs and the cumulative push failure count. `?` means unavailable, never zero. The status and health reads are independent. No counter proves delivery. Use [head comparison](#replication-lab) for a specific document.
- **Resources:** Linux shows resident memory in KiB and cumulative user + system CPU time for the process LazyDefra started, not a percentage. External processes, other platforms and unavailable procfs readings have no resource sample.
- **Pause:** `p` suspends periodic health and monitor sampling while the monitor is open. In-flight health checks can finish; child events and logs continue. Use `r` for one sample or `p` to resume. Only the summary automatically reads sync counters.
- **Activity:** `a` shows the focused profile's most recent 300 entries. `/` filters locally by case-sensitive substring. Ctrl+U clears the filter. Enter or Esc finishes typing. Use `j`/`k` to scroll, `h`/`l` to pan and Home to reset.
- **Capabilities:** `c` makes bounded unsigned reads, runs small generated GraphQL queries and checks the configured executable's `--help` on writable profiles only. `v1` or `v0` is the working HTTP route, not necessarily the advertised version. `Listed` means found in schema or help, not permission to execute. `Unavailable` can indicate a timeout, denied access, disabled service or unexpected response. The pinned v0.20.0 CLI lacks `client storage stats` and `hub`.
- **Diagnostics:** `d` freezes a JSON preview for this profile. Review it with the scroll keys. Esc cancels; `y` saves a new timestamped file beside the workspace, never overwriting a file. Only build/platform information, timing, health outcomes, numeric samples and any inspected capability labels/results are included. Changing focus clears the capability results. The screen header and destination path are not exported. Review even these operational details before sharing.

## Command palette

[Watch a three-node session](assets/palette.gif) · [Still image of the filtered palette](assets/palette.png)

On `main`, press **Ctrl+P** in any of the five panels. Type part of an action name, for example `repl map` or `grql`. Letters match in order, ignoring case and spaces. Panel actions appear first before filtering. Use ↑ / ↓ or Tab / Shift+Tab to select, Page Up / Down for longer lists, Enter to choose and Esc to cancel. An `×` marks an unavailable action; highlight it to see why. The displayed shortcuts reflect [your bindings](#customize-groups-and-keys).

Try `replication` → **Replication: topology map and event timeline**. Press Esc from the map to return to the same panel. The palette does not replace an open editor or confirmation. Close the GraphQL editor with Esc first; reopening it restores the node's draft. A command still goes through the usual target checks and review.

## Terminal preferences

On `main`, set these optional **top-level** keys before `[groups]`, `[bindings]` or `[[nodes]]`:

```toml
theme = "light"
mouse = true
```

`default` uses terminal colors, `light` uses a light background, and `mono` uses emphasis and reverse video without color. Mouse capture is off by default. When enabled, click a panel or row to focus or select it, or use the wheel to move through the panel under the pointer. Selecting a node changes the command target. Click the footer to open the palette. Click a palette row or use the wheel to select, then press Enter. The wheel also navigates the network map. Clicks never confirm an action. Disable capture to restore normal terminal text selection.

## Keyboard map

| Key | Action |
| :--- | :--- |
| <kbd>Ctrl</kbd> + <kbd>P</kbd> | [Find an action](#command-palette) in the focused panel. |
| <kbd>F8</kbd> | [Node monitor](#node-monitor), activity filter, capabilities and sanitized diagnostics. |
| <kbd>F9</kbd> | [Schema Studio](#schema-studio): relationships, comparison, SDL, migrations and indexes. |
| <kbd>F10</kbd> | [Network Playground](#network-playground): disposable cluster, partition, concurrent edits and replay. |
| <kbd>F11</kbd> | [Extensions](#extensions): review access, open a panel or run a command. |
| <kbd>F12</kbd> | [Advanced Query Studio](#advanced-query-studio): compare plans and results, rank vectors or text, manage transactions. |
| <kbd>F4</kbd> / Space | In the explorer, open [Document Studio](#document-studio) / mark a row for bulk changes or selection backup. |
| <kbd>F7</kbd> | [Import and export](#import-and-export): CSV, JSON, fixtures and selections. |
| <kbd>F6</kbd> | In the explorer, [compare history, verify a path or restore a field](#document-time-travel). In the query editor, explain a query. |
| <kbd>1</kbd> … <kbd>5</kbd> | Focus Nodes, Collections, Peers, Detail or Activity. |
| <kbd>Tab</kbd> / <kbd>Shift</kbd> + <kbd>Tab</kbd> | Cycle panels or move between profile fields. |
| <kbd>j</kbd> / <kbd>k</kbd> or ↓ / ↑ | Move down / up. Page Down and Page Up move ten rows. |
| <kbd>Enter</kbd> / <kbd>Esc</kbd> | Inspect the selected item / return to Nodes or back out of a dialog. |
| <kbd>a</kbd> | Add a profile. F2 toggles read-only in the form. |
| <kbd>d</kbd> / <kbd>s</kbd> | In Nodes, forget a profile / start or stop an owned local process. |
| <kbd>v</kbd> / <kbd>i</kbd> | In Collections, open the [data explorer](#data-explorer) / inspect indexes. |
| <kbd>h</kbd> / <kbd>l</kbd> or ← / → | Pan long output. Home resets scrolling. |
| <kbd>:</kbd> / <kbd>g</kbd> | Open the client command (↑ / ↓ history) or [GraphQL workspace](#query-workspace) (F7 history). |
| <kbd>x</kbd> | Stop the selected node's live subscription and return to its draft. |
| <kbd>r</kbd> | Reload the current page in the explorer. Elsewhere refresh all health checks and the selected node's collections and peers. |
| <kbd>P</kbd> / <kbd>m</kbd> | [Replication lab](#replication-lab) / compare heads for an explorer document. |
| <kbd>I</kbd> | [Security Studio](#security-studio): compare access, review policies and relationships, inspect encryption, switch CLI identity or [manage backups](#restore-into-a-fresh-node). |
| <kbd>W</kbd> | [Workspace automation](#workspace-automation): choose targets, review an action or inspect results. |
| <kbd>?</kbd> / <kbd>q</kbd> | Show help / quit. |

## Workspaces

`lazydefra --init` creates `~/.config/lazydefra/config.toml`, or `$XDG_CONFIG_HOME/lazydefra/config.toml` when that directory is absolute. It never overwrites an existing file. Without a default file, interactive mode uses an in-memory `local` profile. In-app profile changes persist immediately. Close LazyDefra before editing the file externally.
On Windows, `USERPROFILE` supplies the home directory if `HOME` is unset or empty. Use a drive-qualified path or `~/` for local roots. Windows stops an owned process by force; use disposable nodes for development.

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

Keep separate files for different environments. If you saved the example above as `team.toml`, validate and select a profile with:

```sh
lazydefra --config team.toml --check
lazydefra --config team.toml --node staging
```

`--check` validates the file and optional selection. It does not run the CLI, check credentials, test ports or validate version-specific DefraDB flags.

### Workspace upgrades

On `main`, `--init` creates **format 1**. Existing workspaces without a version remain usable. Opening, checking, running a workflow or adding a node does not opt an old file into the new format. **Keep the file unversioned if you also use v0.1.0**: that client rejects the new key.

To switch, close other editors and LazyDefra sessions first:

```sh
lazydefra-preview -c team.toml --check
lazydefra-preview -c team.toml --migrate-config
lazydefra-preview -c team.toml --check
```

The offline migration creates `team.toml.v0.bak` beside the original, then adds only the top-level `format_version = 1`. Keep the backup private. No saved queries or node directories move. Repeating the command on format 1 makes no changes. Invalid files, unsupported versions, a symlinked migration target or a pre-existing backup block replacement. Don't delete a backup to bypass an error; inspect both files.

To go back, close LazyDefra, keep a separate copy of any newer edits, then restore the backup at the original path and check it with your old client. Don't simply lower a newer workspace's version number.

### Managed processes

For a managed node, supply a unique absolute `rootdir` (or a path starting with `~/`) and a loopback HTTP URL with a dedicated port. The add dialog supplies `start_args = ["--no-p2p"]`. Configure separate P2P ports before enabling networking. A persistent file keyring may require `DEFRA_KEYRING_SECRET` in the environment. See [lazydefra(5)](../man/lazydefra.5) for all fields.

Only open trusted workspaces: they choose the executable and its arguments. CLI processes inherit the environment and DefraDB configuration. Use `--identity-name` rather than pasting private keys. Commands, results and logs remain in memory; LazyDefra writes no command history file.

### Read-only profiles

`readonly = true` marks a profile `RO` and disables local process management, schema and index changes, document writes, CLI commands and all free-form GraphQL, including queries. Generated search, paging, document and relation reads, schema comparison, indexes and history still work. This is a UI guard, not a server permission. Enforce access at the node.

## Troubleshooting

| Symptom | Next step |
| :--- | :--- |
| Node offline | Check the URL and port. Press `s` only for a managed profile. Press `r` after the server starts. |
| CLI cannot launch | Check `binary` against the installed executable. Use an absolute path, not a shell command. |
| Startup fails | Press `5`, select an activity line and press Enter. Check keyring settings, port conflicts and flags for your installed release. |
| Peers says `P2P disabled` | Expected with the example. If a panel says `Unavailable`, focus it and press Enter for the underlying error. |
| Write timed out, was interrupted or returned CLI exit code 4 | The write may have committed. Inspect the node before retrying. |
| Screen asks for a resize | Use a UTF-8 terminal at least 64 columns by 18 rows. |

## Manuals

From the checkout, read the [command manual](../man/lazydefra.1) or [configuration manual](../man/lazydefra.5):

```sh
man -l man/lazydefra.1
man -l man/lazydefra.5
```

To install both for your user on Linux:

```sh
install -Dm644 man/lazydefra.1 ~/.local/share/man/man1/lazydefra.1
install -Dm644 man/lazydefra.5 ~/.local/share/man/man5/lazydefra.5
man 1 lazydefra
man 5 lazydefra
```

[Back to LazyDefra](../README.md) · [Design](design.md) · [Roadmap](roadmap.md)
