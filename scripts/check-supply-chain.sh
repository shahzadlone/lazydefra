#!/usr/bin/env bash
# Emit the all-target dependency inventory as TSV. Requires Python 3.11+.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PY'
import json
import re
import subprocess
import sys
import tomllib

# Review whole Cargo expressions, including legacy slash forms. This checks
# declared metadata, not license text, notice obligations or compatibility.
reviewed = {
    "(MIT OR Apache-2.0) AND Unicode-3.0",
    "Apache-2.0",
    "Apache-2.0 AND ISC",
    "Apache-2.0 OR BSL-1.0",
    "Apache-2.0 OR ISC OR MIT",
    "Apache-2.0 OR MIT",
    "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
    "Apache-2.0/MIT",
    "BSD-2-Clause OR Apache-2.0 OR MIT",
    "BSD-3-Clause",
    "CDLA-Permissive-2.0",
    "ISC",
    "MIT",
    "MIT OR Apache-2.0",
    "MIT OR Apache-2.0 OR LGPL-2.1-or-later",
    "MIT OR Apache-2.0 OR Zlib",
    "MIT/Apache-2.0",
    "Unicode-3.0",
    "Unlicense OR MIT",
    "Zlib",
    "Zlib OR Apache-2.0 OR MIT",
}

with open("rust-toolchain.toml", "rb") as file:
    channel = tomllib.load(file)["toolchain"]["channel"]
version = subprocess.check_output(["cargo", "--version"], text=True).split()[1]
if not re.fullmatch(r"\d+\.\d+\.\d+", channel) or version != channel:
    sys.exit(f"Expected an exact Rust pin matching Cargo {version}, got {channel}")

with open("Cargo.lock", "rb") as file:
    packages = tomllib.load(file)["package"]
locked = {}
for package in packages:
    name, version = package["name"], package["version"]
    if name == "lazydefra" and "source" not in package:
        continue
    if package.get("source") != "registry+https://github.com/rust-lang/crates.io-index":
        sys.exit(f"{name} {version}: expected a crates.io dependency")
    checksum = package.get("checksum", "")
    if not re.fullmatch(r"[0-9a-f]{64}", checksum):
        sys.exit(f"{name} {version}: missing or invalid locked SHA-256")
    locked[name, version] = checksum

# Cargo checks manifest/lock agreement and verifies crate downloads. Resolve
# every platform and feature so target-specific and optional crates count too.
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--all-features", "--format-version", "1"
]))
licenses = {
    (p["name"], p["version"]): p["license"]
    for p in metadata["packages"] if p["id"] != metadata["resolve"]["root"]
}
if licenses.keys() != locked.keys():
    sys.exit(f"Cargo metadata and lockfile differ: {sorted(licenses.keys() ^ locked.keys())}")

failed = False
print("name\tversion\tsha256\tlicense")
for (name, version), checksum in sorted(locked.items()):
    expression = licenses[name, version]
    if expression not in reviewed:
        print(f"{name} {version}: missing or unreviewed license: {expression!r}", file=sys.stderr)
        failed = True
    else:
        print(name, version, checksum, expression, sep="\t")
sys.exit(failed)
PY
