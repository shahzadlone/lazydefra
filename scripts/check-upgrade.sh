#!/usr/bin/env bash
# Run after package.sh on Linux x86-64. Keep the released and candidate archives
# separate: a development build may still carry the previous version number.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/upgrade home" XDG_CONFIG_HOME="$work/upgrade home/.config"
config="$XDG_CONFIG_HOME/lazydefra/config.toml"
queries="$config.lazydefra-queries.json"

# Use the same stable archive and hard-coded digest as the Arch recipe.
source packaging/aur/PKGBUILD
archive=${source[0]##*/}
curl -q -fsSL --proto '=https' --max-time 90 "${source[0]}" -o "$work/$archive"
printf '%s  %s\n' "${sha256sums[0]}" "$archive" > "$work/SHA256SUMS"
bash scripts/install.sh "v$pkgver" --archive-dir "$work"
bin="$HOME/.local/bin/lazydefra"
[[ $("$bin" --version) == "lazydefra $pkgver" ]]
"$bin" --init
printf '\n# Preserve my profiles\n[[nodes]]\nname = "observer"\nurl = "http://localhost:9182"\nreadonly = true\n' >> "$config"
printf '%s\n' '{"saved":{"query":"{ Book { title } }","variables":"{}"}}' > "$queries"
"$bin" --check -n observer
cp "$config" "$work/config"
cp "$queries" "$work/queries"

candidate=target/x86_64-unknown-linux-gnu/release/lazydefra
version=$("$candidate" --version)
bash scripts/install.sh "v${version#lazydefra }" --archive-dir target/dist
cmp "$candidate" "$bin"
"$bin" --check -n observer
cmp "$config" "$work/config"
"$bin" --migrate-config
cmp "$config.v0.bak" "$work/config"
{ printf 'format_version = 1\n'; cat "$work/config"; } > "$work/migrated"
cmp "$config" "$work/migrated"
"$bin" --migrate-config
"$bin" --check -n observer
"$bin" run --all --dry-run query saved | jq -se '
    length == 2 and .[0].status == "planned" and
    .[1].name == "observer" and .[1].status == "skipped" and .[1].reason == "read-only"'
bash scripts/install.sh --uninstall
[[ ! -e $bin ]]
cmp "$config.v0.bak" "$work/config"
cmp "$config" "$work/migrated"
cmp "$queries" "$work/queries"
