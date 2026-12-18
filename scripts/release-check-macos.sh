#!/bin/bash
# The macOS files macos-package made, before they are signed: each one's
# SHA-256 as that job gave it, and, in a trial or a release, GitHub's
# provenance of the three the signing reads (made by release.yml from this
# commit, in this run: scripts/release-provenance.sh). release.yml's
# macos-sign, and its rehearsal's stand-in without --provenance (a
# rehearsal attests nothing).
#
#     scripts/release-check-macos.sh <built dir> [--provenance]
#
# The environment: VERSION, SUMS (macos-package's SHA256SUMS, its lines
# joined with ";"), and for --provenance GH_TOKEN (attestations: read) and
# what release-provenance.sh reads.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
usage() { echo "usage: $0 <built dir> [--provenance]" >&2; exit 2; }
[ $# -ge 1 ] && [ $# -le 2 ] || usage
built=$1
provenance=
if [ $# -eq 2 ]; then
    [ "$2" = --provenance ] || usage
    provenance=1
fi
: "${VERSION:?}" "${SUMS:?}"
here=$(cd "$(dirname "$0")" && pwd)
stem="tsubame-$VERSION-macos-arm64"
want=$(mktemp)
trap 'rm -f "$want"' EXIT
printf '%s' "$SUMS" | tr ';' '\n' > "$want"
# Exactly the files the job made, each with its SHA-256, and its own
# SHA256SUMS the same lines.
(cd "$built" && shasum -a 256 -c "$want") || fail "the files are not the ones macos-package made"
cmp "$built/SHA256SUMS" "$want" || fail "SHA256SUMS is not the one macos-package made"
for name in "$stem-unsigned.tar.gz" "$stem-unsigned.pkg" tsubame-uninstall-unsigned.pkg "$stem.cdx.json"; do
    grep -qE "^[0-9a-f]{64}  $name\$" "$want" || fail "macos-package made no $name"
done
listed=$(wc -l < "$want" | tr -d ' ')
present=$(find "$built" -type f ! -name SHA256SUMS | wc -l | tr -d ' ')
[ "$listed" = "$present" ] || fail "$built has $present files, SHA256SUMS lists $listed"
if [ -n "$provenance" ]; then
    "$here/release-provenance.sh" "$built/$stem-unsigned.tar.gz" "$built/$stem-unsigned.pkg" \
        "$built/tsubame-uninstall-unsigned.pkg"
fi
echo "ok: the files macos-package made${provenance:+, made by release.yml in this run}"
