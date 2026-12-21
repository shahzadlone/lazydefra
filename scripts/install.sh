#!/usr/bin/env bash
# Install or upgrade with a pinned release; never edit profiles or workspaces.
set -euo pipefail

die() { echo "lazydefra: $*" >&2; exit 1; }
usage='Usage: bash scripts/install.sh vX.Y.Z [--archive-dir DIR] | --uninstall'
tag=${1:-}
case "$tag" in
    -h|--help) echo "$usage"; exit 0 ;;
    --uninstall) [[ $# == 1 ]] || die "$usage" ;;
    *)
        [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || die "$usage"
        [[ $# == 1 || ($# == 3 && $2 == --archive-dir && -n $3) ]] || die "$usage"
        ;;
esac

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) target=x86_64-unknown-linux-gnu; sha=(sha256sum) ;;
    Darwin-arm64) target=aarch64-apple-darwin; sha=(shasum -a 256) ;;
    *) die 'Supported platforms: Linux x86-64 (glibc) and macOS arm64' ;;
esac
[[ ${HOME:-} == /* ]] || die 'Set HOME to your absolute home directory'
prefix=$HOME/.local
files=(bin/lazydefra share/man/man1/lazydefra.1 share/man/man5/lazydefra.5)
# Earlier archives and their receipts contain only the executable and manuals.
case "$tag" in
    v0.1.0|v0.2.0-rc.[12]) ;;
    *) files+=(share/lazydefra/{LICENSE-MIT,LICENSE-APACHE,THIRD-PARTY-NOTICES.txt,COPYRIGHT-library.html}) ;;
esac
receipt=$prefix/share/lazydefra/install.sha256

digest_file() {
    local result
    result=$("${sha[@]}" < "$1") || return 1
    printf '%s\n' "${result%% *}"
}

# Never take destination paths from a receipt. Only manage unchanged files.
if [[ -e $receipt || -L $receipt ]]; then
    [[ -f $receipt && ! -L $receipt ]] || die "Invalid receipt: $receipt"
    {
        for i in "${!files[@]}"; do
            if ! IFS= read -r line; then
                [[ $i == 3 && -z $line ]] && break
                die "Incomplete receipt: $receipt"
            fi
            digest=${line%% *}
            [[ $digest =~ ^[0-9a-f]{64}$ && $line == "$digest  ${files[i]}" ]] || die "Invalid receipt: $receipt"
            recorded[i]=$digest
        done
        if IFS= read -r line || [[ -n $line ]]; then die "Invalid receipt: $receipt"; fi
    } < "$receipt"
elif [[ $tag == --uninstall ]]; then
    echo 'No script installation found.'
    exit 0
fi
for i in "${!files[@]}"; do
    path=$prefix/${files[i]}
    [[ -e $path || -L $path ]] || continue
    if [[ ! -f $path || -L $path || -z ${recorded[i]:-} || $(digest_file "$path") != "${recorded[i]}" ]]; then
        [[ $tag == --uninstall ]] || die "Refusing to replace unmanaged or modified file: $path"
        echo "Keeping modified file: $path" >&2
    elif [[ $tag == --uninstall ]]; then
        rm "$path"
    fi
done
if [[ $tag == --uninstall ]]; then
    rm "$receipt"
    echo 'Removed script-managed LazyDefra files.'
    exit 0
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
archive=lazydefra-$tag-$target.tar.gz
for name in SHA256SUMS "$archive"; do
    if [[ $# == 3 ]]; then
        cp -- "$3/$name" "$work/$name"
    else
        curl -q -fsSL --proto '=https' -o "$work/$name" "https://github.com/sourcenetwork/lazydefra/releases/download/$tag/$name"
    fi
done
# Match just this asset, even when the release lists several targets.
expected=$(awk -v file="$archive" '
    { sub(/\r$/, "") }
    $0 == $1 "  " file || $0 == $1 " *" file { print tolower($1) }
' "$work/SHA256SUMS")
[[ $expected =~ ^[0-9a-f]{64}$ ]] || die "Expected one SHA256SUMS entry for $archive"
actual=$(digest_file "$work/$archive")
[[ $actual == "$expected" ]] || die "SHA256 mismatch for $archive"

# Stream only these members to private files, never unpack archive paths or links.
for file in "${files[@]}"; do
    name=${file##*/}
    member=$name
    if [[ $file == share/man/* ]]; then member=man/$name; fi
    tar -xOzf "$work/$archive" "$member" > "$work/$name"
    [[ -s $work/$name ]] || die "Missing or empty archive member: $member"
    digest=$(digest_file "$work/$name")
    printf '%s  %s\n' "$digest" "$file" >> "$work/install.sha256"
done
mkdir -p "$prefix/bin" "$prefix/share/man/man1" "$prefix/share/man/man5" "${receipt%/*}"
for file in "${files[@]}"; do
    mode=644
    if [[ $file == bin/* ]]; then mode=755; fi
    install -m "$mode" "$work/${file##*/}" "$prefix/$file"
done
install -m 644 "$work/install.sha256" "$receipt"
echo "Installed LazyDefra $tag in $prefix/bin. Ensure this directory is on PATH."
