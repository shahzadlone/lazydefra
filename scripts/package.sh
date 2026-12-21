#!/usr/bin/env bash
# Build locally, or exercise already attested release files without rebuilding.
set -euo pipefail
if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    trap 'echo "::error file=scripts/package.sh,line=$LINENO::Native package check failed"' ERR
fi
cd "$(dirname "$0")/.."
version=$(cargo metadata --locked --no-deps --format-version 1 | jq -erj '.packages[] | select(.name == "lazydefra") | .version')
tag=${1-v$version}
[[ $tag == "v$version" ]] || { echo "Expected tag v$version" >&2; exit 1; }
target=$(rustc -vV | tr -d '\r' | sed -n 's/^host: //p')
binary=lazydefra
sha=(sha256sum)
case "$target" in
    x86_64-unknown-linux-gnu) ;;
    aarch64-apple-darwin) sha=(shasum -a 256) ;;
    x86_64-pc-windows-msvc) binary=lazydefra.exe ;;
    *) echo "Unsupported host: $target" >&2; exit 1 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
archive="lazydefra-$tag-$target.tar.gz"
tool="node_tools${binary#lazydefra}"
if [[ $# -le 1 ]]; then
    cargo build --release --locked --bin lazydefra --example node_tools --target "$target" --target-dir target
    mkdir -p "$work/examples/extensions"
    cp "target/$target/release/examples/$tool" "$work/examples/extensions/"
    python scripts/notices.py "$target" "$work"
    COPYFILE_DISABLE=1 tar -czf "$work/$archive" LICENSE-MIT LICENSE-APACHE man/lazydefra.{1,5} examples/*.toml examples/scenarios/*.toml examples/workflows/*.toml \
        examples/node_tools.rs examples/extensions/desk.toml -C "target/$target/release" "$binary" \
        -C "$work" "examples/extensions/$tool" THIRD-PARTY-NOTICES.txt COPYRIGHT-library.html
    rm "$work/examples/extensions/$tool" "$work/THIRD-PARTY-NOTICES.txt" "$work/COPYRIGHT-library.html"
    (cd "$work" && "${sha[@]}" "$archive" > SHA256SUMS)
elif [[ $# == 3 && $2 == --archive-dir && -n $3 ]]; then
    cp "$3/$archive" "$3/SHA256SUMS" "$work/"
else
    echo 'Usage: bash scripts/package.sh [TAG [--archive-dir DIR]]' >&2
    exit 2
fi
# Check the native entry before extracting. Keep the original multi-host manifest
# for the installer, including during the repair test.
(
    cd "$work"
    # Linux publishes two spaces; Git Bash can emit a binary '*' marker instead.
    expected=$(awk -v file="$archive" '
        { sub(/\r$/, "") }
        $0 == $1 "  " file || $0 == $1 " *" file { print tolower($1) }
    ' SHA256SUMS)
    actual=$("${sha[@]}" "$archive")
    [[ $expected =~ ^[0-9a-f]{64}$ && $expected == "${actual%% *}" ]] || {
        echo "Bad checksum for $archive" >&2
        exit 1
    }
)

# Native Windows programs need drive-qualified absolute paths, not Git Bash's /c/...
home="$work/test home"
if [[ $target == x86_64-pc-windows-msvc ]]; then
    home=$(cygpath -m "$home")
    export LOCALAPPDATA="$home/AppData/Local"
    prefix="$LOCALAPPDATA/Programs/LazyDefra"
    installer=(pwsh -NoProfile -File scripts/install.ps1)
    install_args=(-Tag "$tag" -ArchiveDir "$(cygpath -m "$work")")
    uninstall_args=(-Uninstall)
else
    prefix="$home/.local"
    installer=(bash scripts/install.sh)
    install_args=("$tag" --archive-dir "$work")
    uninstall_args=(--uninstall)
fi
notices=(LICENSE-MIT LICENSE-APACHE THIRD-PARTY-NOTICES.txt COPYRIGHT-library.html)
tool_home=$HOME
export HOME="$home" XDG_CONFIG_HOME="$home/.config"
(
    cd "$work"
    tar -xzf "$archive"
    [[ $(./"$binary" --version | tr -d '\r') == "lazydefra $version" ]]
    ./"$binary" --init
    ./"$binary" --check
    for workspace in examples/*.toml; do ./"$binary" -c "$workspace" --check; done
    ./"$binary" --extensions examples/extensions/desk.toml --check
    echo '{"version":1,"kind":"panel","status":{"online":true,"latency_ms":130,"readonly":true,"managed":false}}' |
        "./examples/extensions/$tool" pulse 100 |
        jq -e '.version == 1 and (.text | contains("over budget") and contains("Read only"))'
    for scenario in examples/scenarios/*.toml; do ./"$binary" --playground "$scenario" --check; done
    for workflow in examples/workflows/*.toml; do
        ./"$binary" -c examples/automation.toml run --group development --dry-run workflow "$workflow"
    done
)
config="$XDG_CONFIG_HOME/lazydefra/config.toml"
echo '# Keep user settings' >> "$config"
cp "$config" "$work/original.toml"

# A valid archive with a mismatched digest must not be installed.
mv "$work/SHA256SUMS" "$work/good"
printf '%064d  %s\n' 0 "$archive" > "$work/SHA256SUMS"
if "${installer[@]}" "${install_args[@]}"; then
    echo 'Installer accepted a bad checksum' >&2
    exit 1
fi
[[ ! -e "$prefix/bin/$binary" ]]
mv "$work/good" "$work/SHA256SUMS"

"${installer[@]}" "${install_args[@]}"
"$prefix/bin/$binary" --check
cmp "$work/$binary" "$prefix/bin/$binary"
for file in "${notices[@]}"; do
    [[ -s $work/$file ]]
    cmp "$work/$file" "$prefix/share/lazydefra/$file"
done
cmp LICENSE-MIT "$work/LICENSE-MIT"
cmp LICENSE-APACHE "$work/LICENSE-APACHE"
grep -Fq "LazyDefra Cargo dependencies for $target," "$work/THIRD-PARTY-NOTICES.txt"
if [[ $# == 3 ]]; then
    # The harness provides its own home. rustup needs the original one for rustc.
    HOME="$tool_home" python scripts/check-terminal.py "$prefix/bin/$binary"
fi
# A failed upgrade must leave a working installation, its receipt and settings intact.
mv "$work/SHA256SUMS" "$work/good"
printf '%064d  %s\n' 0 "$archive" > "$work/SHA256SUMS"
if "${installer[@]}" "${install_args[@]}"; then
    echo 'Upgrade accepted a bad checksum' >&2
    exit 1
fi
cmp "$work/$binary" "$prefix/bin/$binary"
cmp "$config" "$work/original.toml"
mv "$work/good" "$work/SHA256SUMS"
# Repair with this same build and a missing manual.
rm "$prefix/share/man/man5/lazydefra.5"
"${installer[@]}" "${install_args[@]}"
"$prefix/bin/$binary" --check
for section in 1 5; do
    cmp "man/lazydefra.$section" "$prefix/share/man/man$section/lazydefra.$section"
done
cmp "$config" "$work/original.toml"
"${installer[@]}" "${uninstall_args[@]}"
[[ ! -e "$prefix/bin/$binary" && ! -e "$prefix/share/man/man1/lazydefra.1" && ! -e "$prefix/share/man/man5/lazydefra.5" ]]
for file in "${notices[@]}"; do [[ ! -e $prefix/share/lazydefra/$file ]]; done
cmp "$config" "$work/original.toml"

if [[ $# -le 1 ]]; then
    mkdir -p target/dist
    mv "$work/$archive" "$work/SHA256SUMS" target/dist/
fi
