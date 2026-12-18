#!/usr/bin/env bash
# Fetch an exact, verified Linux x86_64 DefraDB CLI and test the real LazyDefra adapters.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=sourcenetwork/defradb.rs
api="https://api.github.com/repos/$repo"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() { curl --fail --silent --show-error --location --max-time 120 "$@"; }
# Use the CI job's read-only allowance for metadata, never for downloads or
# the server under test. Local public API requests need no credentials.
metadata() {
    local path=$1
    local -a headers=()
    if [[ -n ${LAZYDEFRA_API_TOKEN:-} ]]; then
        headers=(--header "Authorization: Bearer $LAZYDEFRA_API_TOKEN")
    fi
    curl --fail --silent --show-error --max-time 120 "${headers[@]}" "$api/$path" || {
        echo "Could not read GitHub metadata: $path" >&2
        return 1
    }
}
verify() { printf '%s  %s\n' "$1" "$2" | sha256sum --check; }
report() {
    echo "$1"
    if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then printf '%s\n\n' "$1" >> "$GITHUB_STEP_SUMMARY"; fi
}

# An upstream run can be queued behind another build with no jobs yet.
# Once the Linux job finishes, never wait for macOS or another revision.
linux_digest() {
    local run=$1 artifact=$2 jobs status digest deadline=$((SECONDS + 2700))
    while :; do
        digest=$(metadata "actions/runs/$run/artifacts" |
            jq -r --arg name "$artifact" '.artifacts[] | select(.name == $name and .expired == false) | .digest') || return 1
        if [[ -n $digest ]]; then
            printf '%s\n' "$digest"
            return
        fi
        if [[ ${GITHUB_ACTIONS:-} != true || $SECONDS -ge $deadline ]]; then
            break
        fi
        jobs=$(metadata "actions/runs/$run/jobs") || return 1
        status=$(jq -er '[.jobs[] | select(.name | contains("x86_64-unknown-linux-gnu"))][0].status // "unassigned"' <<< "$jobs") || return 1
        if [[ $status == unassigned ]]; then
            status=$(metadata "actions/runs/$run" | jq -er '.status') || return 1
        fi
        if [[ $status == completed ]]; then
            # The upload may have finished between the artifact and job reads.
            deadline=0
            continue
        fi
        echo "Waiting for Linux artifact from upstream run $run ($status, up to 45 minutes)..." >&2
        sleep 120
    done
    echo "No unexpired Linux artifact for $LAZYDEFRA_TEST_COMMIT. Check upstream build status before retrying." >&2
    return 1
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
            ref=$(git ls-remote --exit-code --refs "https://github.com/$repo.git" refs/heads/main) || {
                echo "Cannot resolve $repo refs/heads/main via Git." >&2
                exit 1
            }
            sha=${ref%%$'\t'*}
        else
            sha=${2:?provide a full main-branch commit SHA}
        fi
        [[ $sha =~ ^[0-9a-f]{40}$ ]] || { echo 'Expected a 40-character commit SHA' >&2; exit 2; }
        export LAZYDEFRA_TEST_COMMIT=$sha
        report "DefraDB.rs main · [$sha](https://github.com/$repo/commit/$sha)"
        runs=$(metadata "actions/workflows/artifacts.yml/runs?branch=main&event=push&head_sha=$sha&per_page=1")
        run=$(jq -er --arg sha "$sha" '.workflow_runs[0] | select(.head_sha == $sha) | .id' <<< "$runs") || {
            echo "No upstream Artifacts run for $sha. See docs/compatibility.md." >&2; exit 1;
        }
        report "[Upstream Artifacts run $run](https://github.com/$repo/actions/runs/$run)"
        artifact=defra-x86_64-unknown-linux-gnu
        # Public mirror for the bytes only. Trust the digest from GitHub, not the mirror.
        digest=$(linux_digest "$run" "$artifact")
        unset LAZYDEFRA_API_TOKEN
        [[ $digest =~ ^sha256:[0-9a-f]{64}$ ]] || { echo 'Missing GitHub SHA-256 digest' >&2; exit 1; }
        fetch "https://nightly.link/$repo/actions/runs/$run/$artifact.zip" -o "$work/main.zip"
        verify "${digest#sha256:}" "$work/main.zip"
        unzip -p "$work/main.zip" defradb > "$work/defradb"
        ;;
    *) echo 'Usage: bash scripts/compat.sh release|main|sha <commit>' >&2; exit 2 ;;
esac
chmod +x "$work/defradb"
export LAZYDEFRA_TEST_BINARY="$work/defradb"
contract() {
    # Keep source locations for this crate only. Never expose raw responses,
    # child logs or command arguments in public check annotations.
    local log="$work/test.log" status location path line
    if RUST_BACKTRACE=1 cargo test --locked --bin lazydefra \
        --config 'profile.test.package.lazydefra.debug="line-tables-only"' \
        api::live::defradb_contract -- --ignored --exact --nocapture 2>&1 | tee "$log"; then
        grep -q 'test result: ok. 1 passed;' "$log" || { echo 'Live contract did not run' >&2; return 1; }
    else
        status=$?
        if [[ ${GITHUB_ACTIONS:-} == true ]]; then
            location=$(awk '
                $1 == "at" && $2 ~ "^([.]/)?src/[a-zA-Z0-9_/]+[.]rs:[0-9]+:[0-9]+$" {
                    print substr($2, index($2, "src/"))
                    exit
                }' "$log")
            if [[ -n $location ]]; then
                IFS=: read -r path line _ <<< "$location"
                echo "::error file=$path,line=$line::DefraDB.rs $LAZYDEFRA_TEST_COMMIT failed at $location"
            fi
        fi
        return "$status"
    fi
}
contract
