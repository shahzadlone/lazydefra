#!/usr/bin/env bash
# Build a Linux x86-64 release on a clean runner and test the extracted files.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "lazydefra") | .version')
tag=${1:?Usage: bash scripts/package.sh vVERSION}
[[ $tag == "v$version" ]] || { echo "Expected tag v$version" >&2; exit 1; }
[[ $(rustc -vV | sed -n 's/^host: //p') == x86_64-unknown-linux-gnu ]] || { echo 'Requires Linux x86-64 GNU' >&2; exit 1; }

cargo build --release --locked --bin lazydefra
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
archive="lazydefra-$tag-x86_64-unknown-linux-gnu.tar.gz"
mkdir -p target/dist
# Keep the paths used by the examples and the manual installation instructions.
tar -czf "target/dist/$archive" man/lazydefra.{1,5} examples/*.toml -C target/release lazydefra
(
    cd target/dist
    sha256sum "$archive" > SHA256SUMS
    sha256sum -c SHA256SUMS
    tar -xzf "$archive" -C "$work"
)
cd "$work"
export HOME="$work/home" XDG_CONFIG_HOME="$work/home/.config"
[[ $(./lazydefra --version) == "lazydefra $version" ]]
./lazydefra --init
./lazydefra --check
for workspace in examples/*.toml; do ./lazydefra -c "$workspace" --check; done
