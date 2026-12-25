#!/usr/bin/env bash
# Runs cargo-deny (deny.toml: licenses, advisories, duplicate versions, crate
# sources), with the arguments given:
#
#     scripts/ci-cargo-deny.sh --all-features --locked check
#
# The program is cargo-deny's own release for Linux, pinned here by version
# and SHA-256 and checked before it runs. cargo-deny-action is not used
# here: it downloads the same file without a checksum, into a container
# image it has to build first. For a new version change both lines; the
# SHA-256 is the `digest` GitHub shows for the file, compared with the file
# itself.
set -euo pipefail

version=0.22.2
sha256=9f831cfb5d03a5093c0810091a7bd3b5e4724a1288cbe5718d8ce8cef2590adf

cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
name="cargo-deny-$version-x86_64-unknown-linux-musl"
. scripts/download.sh
download "https://github.com/EmbarkStudios/cargo-deny/releases/download/$version/$name.tar.gz" \
  "$work/$name.tar.gz"
echo "$sha256  $work/$name.tar.gz" | sha256sum --check
tar -xzf "$work/$name.tar.gz" -C "$work" "$name/cargo-deny"
"$work/$name/cargo-deny" "$@"
