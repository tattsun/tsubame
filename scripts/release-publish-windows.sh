#!/bin/bash
# Publishes the Windows part of a release: release.yml's windows-publish
# job, in a release only, after windows-verify and the manifest's
# provenance. The tag exists (windows-sign made it, or it was there).
#
#     scripts/release-publish-windows.sh <signed dir>
#
# The environment: TAG, VERSION, OWNER_SIGNS, GH_TOKEN (contents: write).
#
# The notes are packaging/release-notes/<version>.md, which the version's
# pull request adds. Published as the latest release; when the owner
# signs the manifest, a draft instead, which the owner signs
# (scripts/sign-update-manifest.ps1) and publishes (docs/release.md).

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 1 ] || { echo "usage: $0 <signed dir>" >&2; exit 2; }
signed=$1
: "${TAG:?}" "${VERSION:?}" "${OWNER_SIGNS:?}"
notes="packaging/release-notes/$VERSION.md"
[ -s "$notes" ] || fail "no release notes for $VERSION ($notes)"
if gh release view "$TAG" --json isDraft --jq .isDraft > existing.txt 2> existing.err; then
    fail "a release $TAG exists already (draft: $(cat existing.txt)): nothing is published over it"
fi
grep -qi 'not found' existing.err || fail "GitHub did not say whether $TAG has a release: $(cat existing.err)"
rm -f existing.txt existing.err
(cd "$signed" && sha256sum -c SHA256SUMS)
files=("$signed"/*)
if [ "$OWNER_SIGNS" = true ]; then
    gh release create "$TAG" --verify-tag --draft --title "tsubame $TAG" --notes-file "$notes" "${files[@]}"
    echo "made the draft $TAG: the owner signs its manifest and publishes it (docs/release.md)"
    printf '### A draft, for the owner to sign\n\nThe draft %s has the Windows files; the owner signs the update manifest and publishes it (docs/release.md).\n' "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
else
    [ -f "$signed/tsubame-update-2.json.sig" ] || fail "the manifest is not signed"
    gh release create "$TAG" --verify-tag --latest --title "tsubame $TAG" --notes-file "$notes" "${files[@]}"
    echo "published $TAG as the latest release"
    printf '### Published\n\n%s is the latest release, with the Windows files.\n' "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
fi
