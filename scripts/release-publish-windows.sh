#!/bin/bash
# Publishes the Windows part of a release: release.yml's windows-publish
# job, in a release only, after windows-verify and the manifest's
# provenance. The tag exists (windows-sign made it, or it was there).
#
#     scripts/release-publish-windows.sh <signed dir>
#
# The environment: TAG, VERSION, OWNER_SIGNS, MACOS_FOLLOWS (whether this
# run makes the Mac files too), GH_TOKEN (contents: write).
#
# The notes are packaging/release-notes/<version>.md, which the version's
# pull request adds. While the Mac files are to follow, the notes end with
# a line that says so; macos-attach (scripts/release-attach-macos.sh)
# removes it when it adds them. Published as the latest release; with
# OWNER_SIGNS a draft instead, whose manifest a maintainer signs
# (scripts/sign-update-manifest.ps1) before publishing it (docs/release.md,
# "Owner-signed releases").

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 1 ] || { echo "usage: $0 <signed dir>" >&2; exit 2; }
signed=$1
: "${TAG:?}" "${VERSION:?}" "${OWNER_SIGNS:?}" "${MACOS_FOLLOWS:?}"
notes="packaging/release-notes/$VERSION.md"
[ -s "$notes" ] || fail "no release notes for $VERSION ($notes)"
if [ "$MACOS_FOLLOWS" = true ]; then
    # The marker, an HTML comment GitHub does not show, finds the line again.
    cp "$notes" notes.md
    printf '\n%s<!-- tsubame: the Mac files follow -->\n' "Mac 版のファイルは、準備ができしだい、このページに追加します。" >> notes.md
    notes=notes.md
fi
if gh release view "$TAG" --json isDraft --jq .isDraft > existing.txt 2> existing.err; then
    fail "a release $TAG exists already (draft: $(cat existing.txt)): nothing is published over it"
fi
grep -qi 'not found' existing.err || fail "GitHub did not say whether $TAG has a release: $(cat existing.err)"
rm -f existing.txt existing.err
(cd "$signed" && sha256sum -c SHA256SUMS)
files=("$signed"/*)
if [ "$OWNER_SIGNS" = true ]; then
    gh release create "$TAG" --verify-tag --draft --title "tsubame $TAG" --notes-file "$notes" "${files[@]}"
    echo "made the draft $TAG: a maintainer signs its manifest and publishes it (docs/release.md)"
    printf '### A draft, to be signed by hand\n\nThe draft %s has the Windows files; a maintainer signs the update manifest and publishes it (docs/release.md).\n' "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
else
    [ -f "$signed/tsubame-update-2.json.sig" ] || fail "the manifest is not signed"
    gh release create "$TAG" --verify-tag --latest --title "tsubame $TAG" --notes-file "$notes" "${files[@]}"
    echo "published $TAG as the latest release"
    printf '### Published\n\n%s is the latest release, with the Windows files.\n' "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
fi
if [ "$MACOS_FOLLOWS" = true ]; then
    printf '\nThe Mac part of this run is still on its way: when it is done, `macos-attach` adds the Mac files to %s. Usually it needs no other approval. GitHub asks again only when each part asked for its own (this run then has a warning, *More than one approval*) or when jobs are run again.\n' "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
fi
