# Contributing to LazyDefra

LazyDefra is the terminal client for [DefraDB.rs](https://github.com/sourcenetwork/defradb.rs). Start with the [usage guide](docs/usage.md), [design](docs/design.md) and [roadmap](docs/roadmap.md). The [maintainer handbook](AGENTS.md) maps features to files and explains the safety rules.

## Propose a change

Use [Source Network issues](https://github.com/sourcenetwork/lazydefra/issues) for bugs and proposals, even if you cloned the Git mirror.

1. For a bug, include the LazyDefra revision, OS, terminal size, exact server and CLI commits, minimal steps, expected result and observed result. Use disposable data. Do not post private workspaces, keys, tokens, query histories or raw logs.
2. For a new workflow or a change to supported platforms, discuss the use case, risks and acceptance criteria in an issue first.
3. Branch from `main`. Keep the change focused. Include a regression case for changed behavior, update the guide and manuals for user-facing changes, and open a pull request against [Source Network](https://github.com/sourcenetwork/lazydefra/pulls). Maintainers handle mirroring and release tags.

## Check the result

Use the [pinned Rust toolchain](rust-toolchain.toml). From the repository root:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --locked -- -c examples/local.toml --check
```

For terminal changes, [exercise the PTY](docs/compatibility.md#release-engineering-checks) at both sizes. For server changes, follow the [upstream runbook](docs/compatibility.md) and run `bash scripts/compat.sh release` and `bash scripts/compat.sh main` on Linux x86-64. List the checks, exact tested revisions, untested platforms and remaining risks in the pull request. Do not treat a missing artifact as a passing test.

## Contribution terms

LazyDefra is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at the recipient's option. Unless explicitly stated otherwise, contributions you intentionally submit for inclusion are offered under both licenses, without additional terms. Submit only work you have the right to contribute. Identify third-party material and its license, preserve its notices, and flag any different terms for review before inclusion.
