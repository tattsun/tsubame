#!/bin/bash
# Adds the macOS files to a release's draft: release.yml's macos-attach
# job, when the owner signs (docs/release.md). The owner then signs,
# notarizes and staples them on their Mac (scripts/sign-macos.sh) before
# publishing the draft.
#
#     scripts/release-attach-macos.sh <built dir>
#
# The environment: TAG, SUMS (macos-package's SHA256SUMS, lines joined
# with ";"), GH_TOKEN (contents: write).

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 1 ] || { echo "usage: $0 <built dir>" >&2; exit 2; }
built=$1
: "${TAG:?}" "${SUMS:?}"
printf '%s' "$SUMS" | tr ';' '\n' > want.sums
(cd "$built" && sha256sum -c ../want.sums && cmp SHA256SUMS ../want.sums)
draft=$(gh release view "$TAG" --json isDraft --jq .isDraft) || fail "$TAG has no release to add the macOS files to"
[ "$draft" = true ] || fail "$TAG is published: the macOS files of a published release are added signed (scripts/sign-macos.sh)"
assets=$(gh release view "$TAG" --json assets --jq '[.assets[].name] | join(" ")')
files=()
for file in "$built"/*; do
    name=$(basename "$file")
    [ "$name" = SHA256SUMS ] && continue
    case " $assets " in *" $name "*) fail "the draft $TAG has $name already" ;; esac
    files+=("$file")
done
mkdir -p draft
gh release download "$TAG" -D draft -p SHA256SUMS
cat draft/SHA256SUMS "$built/SHA256SUMS" > merged.sums
gh release upload "$TAG" "${files[@]}"
mkdir -p merged
cp merged.sums merged/SHA256SUMS
gh release upload "$TAG" --clobber merged/SHA256SUMS
echo "added the macOS files to the draft $TAG, and their lines to its SHA256SUMS"
