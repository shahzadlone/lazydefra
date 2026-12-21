#!/usr/bin/env bash
# Run after package.sh on Linux x86-64. Keep the released and candidate archives
# separate: a development build may still carry the previous version number.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
candidate=target/x86_64-unknown-linux-gnu/release/lazydefra
version=$("$candidate" --version)

upgrade() {
    local tag=$1 url=$2 digest=$3 archive=${2##*/}
    local HOME="$work/upgrade home $tag"
    local XDG_CONFIG_HOME="$HOME/.config"
    export HOME XDG_CONFIG_HOME
    local config="$XDG_CONFIG_HOME/lazydefra/config.toml" bin="$HOME/.local/bin/lazydefra"
    local queries="$config.lazydefra-queries.json"
    curl -q -fsSL --proto '=https' --max-time 90 "$url" -o "$work/$archive"
    printf '%s  %s\n' "$digest" "$archive" > "$work/SHA256SUMS"
    bash scripts/install.sh "$tag" --archive-dir "$work"
    [[ $("$bin" --version) == "lazydefra ${tag#v}" ]]
    "$bin" --init
    printf '\n# Preserve my profiles\n[[nodes]]\nname = "observer"\nurl = "http://localhost:9182"\nreadonly = true\n' >> "$config"
    printf '%s\n' '{"saved":{"query":"{ Book { title } }","variables":"{}"}}' > "$queries"
    "$bin" --check -n observer
    cp "$config" "$work/config"
    cp "$queries" "$work/queries"

    bash scripts/install.sh "v${version#lazydefra }" --archive-dir target/dist
    cmp "$candidate" "$bin"
    "$bin" --check -n observer
    cmp "$config" "$work/config"
    "$bin" --migrate-config
    if [[ $tag == v0.1.0 ]]; then
        { printf 'format_version = 1\n'; cat "$work/config"; } > "$work/migrated"
        cmp "$config" "$work/migrated"
    else
        cmp "$config" "$work/config"
    fi
    "$bin" --migrate-config
    "$bin" --check -n observer
    "$bin" run --all --dry-run query saved | jq -se '
        length == 2 and .[0].status == "planned" and
        .[1].name == "observer" and .[1].status == "skipped" and .[1].reason == "read-only"'
    bash scripts/install.sh --uninstall
    [[ ! -e $bin ]]
    if [[ $tag == v0.1.0 ]]; then
        cmp "$config.v0.bak" "$work/config"
        cmp "$config" "$work/migrated"
    else
        [[ ! -e $config.v0.bak ]]
        cmp "$config" "$work/config"
    fi
    cmp "$queries" "$work/queries"
}

# v0.1.0 is the last unversioned workspace and three-file install receipt.
upgrade v0.1.0 \
    https://github.com/sourcenetwork/lazydefra/releases/download/v0.1.0/lazydefra-v0.1.0-x86_64-unknown-linux-gnu.tar.gz \
    705d37a71d1251078fc3798ab54785aca85828fd47a340fefa61ce69a60b0a09
source packaging/aur/PKGBUILD
upgrade "v$pkgver" "${source[0]}" "${sha256sums[0]}"
