#!/bin/bash
# Adds the macOS files to the release of their version: release.yml's
# macos-attach job, once they are signed, notarized, stapled and tried
# (docs/release-ci.md, "macOS"); and scripts/sign-macos.sh, by hand, when CI
# could not finish the macOS part.
#
#     scripts/release-attach-macos.sh <built dir> <signed dir>
#
# <built dir>: what macos-package made (the unsigned tar file and
# packages, the SBOM, their SHA256SUMS); <signed dir>: the two signed
# packages and their SHA256SUMS, and beside them the macOS update manifest
# and its signature, which macos-manifest made (none when a maintainer
# signs the release's manifest by hand).
# The environment: TAG, COMMIT (the commit the tag must be on), BUILT_SUMS
# and SIGNED_SUMS (the two SHA256SUMS as the jobs gave them, lines joined
# with ";"), MANIFEST_SUMS (macos-manifest's lines for the manifest and
# its signature; empty or unset without them), and gh's sign-in: GH_TOKEN
# (contents: write) in CI, your own gh otherwise; GH_REPO, if gh is not run
# in a clone of the repository.
#
# The release must exist, as a draft or published, on that commit, with
# no macOS file yet. It gets every file of both folders and
# SHA256SUMS-macos with all their lines (the manifest's included), beside
# Windows' SHA256SUMS, which is left as it is. The line of its notes that
# said the Mac files would follow (release-publish-windows.sh) is removed.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 2 ] || { echo "usage: $0 <built dir> <signed dir>" >&2; exit 2; }
built=$1
signed=$2
: "${TAG:?}" "${COMMIT:?}" "${BUILT_SUMS:?}" "${SIGNED_SUMS:?}"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
marker='<!-- tsubame: the Mac files follow -->'

# The files, as the jobs that made them said.
for part in built signed; do
    dir=${!part}
    case "$part" in built) sums=$BUILT_SUMS ;; signed) sums=$SIGNED_SUMS ;; esac
    printf '%s' "$sums" | tr ';' '\n' > "$work/$part.sums"
    (cd "$dir" && shasum -a 256 -c "$work/$part.sums") || fail "$dir does not hold the files its job made"
    cmp "$dir/SHA256SUMS" "$work/$part.sums" || fail "$dir/SHA256SUMS is not the one its job made"
done
printf '%s' "${MANIFEST_SUMS:-}" | tr ';' '\n' > "$work/manifest.sums"
if [ -s "$work/manifest.sums" ]; then
    (cd "$signed" && shasum -a 256 -c "$work/manifest.sums") || fail "$signed does not hold the manifest macos-manifest made"
fi
files=()
for dir in "$built" "$signed"; do
    for file in "$dir"/*; do
        name=$(basename "$file")
        [ "$name" = SHA256SUMS ] && continue
        grep -qE "^[0-9a-f]{64}  $name\$" "$work/built.sums" "$work/signed.sums" "$work/manifest.sums" ||
            fail "$name is in $dir but listed by none of the jobs"
        files+=("$file")
    done
done

# The release: on the commit, with no macOS file yet.
tagged=$(gh api "repos/{owner}/{repo}/commits/$TAG" --jq .sha) || fail "GitHub has no tag $TAG"
[ "$tagged" = "$COMMIT" ] || fail "the tag $TAG is on $tagged, not on $COMMIT"
state=$(gh release view "$TAG" --json isDraft,assets --jq '(.isDraft|tostring) + " " + ([.assets[].name] | join(" "))') ||
    fail "$TAG has no release to add the macOS files to"
draft=${state%% *}
assets=" ${state#* } "
for file in "${files[@]}" SHA256SUMS-macos; do
    name=$(basename "$file")
    case "$assets" in *" $name "*) fail "the release $TAG has $name already" ;; esac
done

cat "$work/built.sums" "$work/signed.sums" "$work/manifest.sums" > "$work/SHA256SUMS-macos"
gh release upload "$TAG" "${files[@]}" "$work/SHA256SUMS-macos"
gh release view "$TAG" --json body --jq .body > "$work/notes.md"
if grep -qF "$marker" "$work/notes.md"; then
    grep -vF "$marker" "$work/notes.md" > "$work/notes-now.md" || true
    gh release edit "$TAG" --notes-file "$work/notes-now.md"
    echo "removed the line of the notes that said the Mac files would follow"
fi
kind=published
[ "$draft" = false ] || kind=draft
echo "added the macOS files to the $kind release $TAG, with SHA256SUMS-macos:"
cat "$work/SHA256SUMS-macos"
printf '### The Mac files, added\n\nThe %s release %s has the signed and notarized packages, the unsigned files they were made from, the SBOM and SHA256SUMS-macos.\n' \
    "$kind" "$TAG" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
