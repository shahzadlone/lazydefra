#!/usr/bin/env bash
# Fetch an exact, verified Linux x86_64 DefraDB CLI and test the real LazyDefra adapters.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=sourcenetwork/defradb.rs
api="https://api.github.com/repos/$repo"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() { curl --fail --silent --show-error --location --max-time 120 "$@"; }
verify() { printf '%s  %s\n' "$1" "$2" | sha256sum --check; }
report() {
    echo "$1"
    if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then printf '%s\n\n' "$1" >> "$GITHUB_STEP_SUMMARY"; fi
}

case ${1:-} in
    release)
        tag=v0.20.0
        export LAZYDEFRA_TEST_COMMIT=27342659b06960e3a3f86c2c8117aa86755e0198
        report "DefraDB.rs [$tag](https://github.com/$repo/releases/tag/$tag) · $LAZYDEFRA_TEST_COMMIT"
        fetch "https://github.com/$repo/releases/download/$tag/defra_${tag}_linux_amd64.tar.gz" -o "$work/release.tar.gz"
        verify 654ecc7e48c88744a2d0bb3bd4697de95eec6b806b258c4ee2a639a871236c29 "$work/release.tar.gz"
        tar -xOzf "$work/release.tar.gz" defra > "$work/defradb"
        ;;
    main|sha)
        if [[ $1 == main ]]; then
            sha=$(fetch "$api/commits/main" | jq -er .sha)
        else
            sha=${2:?provide a full main-branch commit SHA}
        fi
        [[ $sha =~ ^[0-9a-f]{40}$ ]] || { echo 'Expected a 40-character commit SHA' >&2; exit 2; }
        export LAZYDEFRA_TEST_COMMIT=$sha
        report "DefraDB.rs main · [$sha](https://github.com/$repo/commit/$sha)"
        runs=$(fetch "$api/actions/workflows/artifacts.yml/runs?branch=main&event=push&head_sha=$sha&per_page=1")
        run=$(jq -er --arg sha "$sha" '.workflow_runs[0] | select(.head_sha == $sha) | .id' <<< "$runs") || {
            echo "No upstream Artifacts run for $sha. See docs/compatibility.md." >&2; exit 1;
        }
        report "[Upstream Artifacts run $run](https://github.com/$repo/actions/runs/$run)"
        artifact=defra-x86_64-unknown-linux-gnu
        # Public mirror for the bytes only. Trust the digest from GitHub, not the mirror.
        digest=$(fetch "$api/actions/runs/$run/artifacts" | jq -er --arg name "$artifact" '.artifacts[] | select(.name == $name and .expired == false) | .digest') || {
            echo "No unexpired Linux artifact for $sha. Check upstream build status before retrying." >&2; exit 1;
        }
        [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || { echo 'Missing GitHub SHA-256 digest' >&2; exit 1; }
        fetch "https://nightly.link/$repo/actions/runs/$run/$artifact.zip" -o "$work/main.zip"
        verify "${digest#sha256:}" "$work/main.zip"
        unzip -p "$work/main.zip" defradb > "$work/defradb"
        ;;
    *) echo 'Usage: bash scripts/compat.sh release|main|sha <commit>' >&2; exit 2 ;;
esac
chmod +x "$work/defradb"
export LAZYDEFRA_TEST_BINARY="$work/defradb"
cargo test --locked api::live::defradb_contract -- --ignored --exact --nocapture | tee "$work/test.log"
grep -q 'test result: ok. 1 passed;' "$work/test.log" || { echo 'Live contract did not run' >&2; exit 1; }
