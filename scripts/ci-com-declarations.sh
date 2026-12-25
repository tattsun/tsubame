#!/usr/bin/env bash
# tsubame declares the COM interfaces it uses by hand. Microsoft's `windows`
# crate is not a dependency; its source is downloaded here, checked against
# the checksum crates.io publishes for it, and read as text by the comparison
# script. Nothing from it is built or run. checks.yml runs this on every
# change, windows.yml in a release.
set -euo pipefail
version=0.101.0
sha256=fa86febe1d5f623619e56067e9c6f84c368cf94f9f36df738875a0dc5affd752
# The reference must be the release that the windows-sys in the
# lockfile belongs to.
grep -A1 '^name = "windows-sys"$' Cargo.lock | grep -q "^version = \"$version\"$" || {
  echo "error: Cargo.lock has another windows-sys than $version; update this step" >&2
  exit 1
}
work="$RUNNER_TEMP/windows-crate"
mkdir -p "$work"
. scripts/download.sh
download "https://static.crates.io/crates/windows/windows-$version.crate" "$work/windows.crate"
echo "$sha256  $work/windows.crate" | sha256sum --check
tar -xzf "$work/windows.crate" -C "$work"
python3 -I scripts/check-com-vtables.py "$work/windows-$version" | tee -a "$GITHUB_STEP_SUMMARY"
