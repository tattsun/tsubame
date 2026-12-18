#!/bin/sh
# Signs, notarizes and staples the macOS packages of a draft release, by
# hand, on the owner's own Mac (docs/release.md, "macOS"):
#
#     scripts/sign-macos.sh [--force] v0.4.0
#
#     --force    replace signed packages the draft has already
#
# Run it in your own clone, with the tag you reviewed checked out
# (git checkout v0.4.0): the entitlements, the scripts that sign and
# package, and the checks come from that commit. The names that say who
# signs come from the environment, never from the repository:
#
#     TSUBAME_TEAM_ID              the Team ID (ten upper-case letters and
#                                  digits), as in the repository variable
#                                  APPLE_TEAM_ID the bundle was built with
#     TSUBAME_APP_IDENTITY         the Developer ID Application identity:
#                                  its name as `security find-identity`
#                                  shows it, or its SHA-1 hash
#     TSUBAME_INSTALLER_IDENTITY   the Developer ID Installer identity,
#                                  likewise
#     TSUBAME_NOTARY_PROFILE       the name of the notarytool profile in
#                                  your keychain (xcrun notarytool
#                                  store-credentials)
#
# Needs Xcode (codesign, productsign, notarytool, stapler), gh (signed in,
# with access to the repository; one whose `gh attestation verify` has
# --source-digest), git and python3.
#
# In order, stopping at the first problem, before anything is uploaded:
#  0. this clone, the tools, the identities (of the team) and the profile;
#  1. the draft and its unsigned macOS files, against SHA256SUMS and
#     GitHub's provenance: made by this repository's release workflow, as
#     it is at this commit, from this commit, in a run on this tag or on
#     main, on GitHub's runners (as scripts/sign-update-manifest.sh checks
#     the manifest);
#  2. to 4., as the release workflow's macos-sign job does them
#     (scripts/release-sign-macos.sh): the bundle signed with the Developer
#     ID Application identity, inside out, and checked (check-release.sh);
#     the installer package made again around it and compared with the
#     workflow's; both packages signed with the Developer ID Installer
#     identity, notarized and stapled, and accepted by Gatekeeper, as is
#     the bundle. None of the bundle's programs runs here: their files
#     say which team they were built for;
#  5. uploads tsubame-<version>-macos-arm64.pkg and tsubame-uninstall.pkg
#     to the draft, and their lines to its SHA256SUMS.
set -eu

repository=tattsun/tsubame
force=
usage() { echo "usage: $0 [--force] v1.2.3" >&2; exit 2; }
fail() { echo "error: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }

while [ $# -gt 1 ]; do
    case "$1" in
        --force) force=1 ;;
        *) echo "error: unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
[ $# -eq 1 ] || usage
tag=$1
case "$tag" in
    v[0-9]*.[0-9]*.[0-9]*) version=${tag#v} ;;
    *) echo "error: $tag is not a tag of the form v1.2.3" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "$0")" && pwd)

# 0. This Mac, this clone, the names.
[ "$(uname -s)" = Darwin ] || fail "this runs on a Mac"
root=$(git -C "$here" rev-parse --show-toplevel)
commit=$(git -C "$root" rev-parse --verify --quiet "refs/tags/$tag^{commit}") ||
    fail "this clone has no tag $tag (fetch it, or tag the commit you reviewed)"
head=$(git -C "$root" rev-parse --verify HEAD)
[ "$head" = "$commit" ] || fail "HEAD is $head, the tag $tag is $commit: check the tag out first (git checkout $tag)"
[ -z "$(git -C "$root" status --porcelain --untracked-files=no)" ] ||
    fail "this clone has changes to tracked files: what signs must be the tag's"
for tool in codesign productsign pkgutil spctl security python3 gh; do
    command -v "$tool" > /dev/null || fail "no $tool"
done
xcrun --find notarytool > /dev/null 2>&1 || fail "no notarytool (Xcode 13 or later)"
xcrun --find stapler > /dev/null 2>&1 || fail "no stapler (Xcode)"
gh attestation verify --help 2>&1 | grep -q -- '--source-digest' ||
    fail "this gh cannot check which commit built a file (no --source-digest): update gh"

team=${TSUBAME_TEAM_ID:-}
app_identity=${TSUBAME_APP_IDENTITY:-}
installer_identity=${TSUBAME_INSTALLER_IDENTITY:-}
profile=${TSUBAME_NOTARY_PROFILE:-}
[ -n "$team" ] && [ -n "$app_identity" ] && [ -n "$installer_identity" ] && [ -n "$profile" ] ||
    fail "set TSUBAME_TEAM_ID, TSUBAME_APP_IDENTITY, TSUBAME_INSTALLER_IDENTITY and TSUBAME_NOTARY_PROFILE (see the top of this script)"
echo "$team" | grep -Eqx '[A-Z0-9]{10}' || fail "TSUBAME_TEAM_ID is not a Team ID (ten upper-case letters and digits)"

# identity <name or hash> <kind>: the identity's name, if the keychain has
# it, valid, of that kind and of the team.
identity() {
    found=$(security find-identity -v | python3 -I -c '
import re, sys
wanted, kind, team = sys.argv[1:]
for line in sys.stdin:
    match = re.match(r"^\s*\d+\) ([0-9A-F]{40}) \"(.*)\"$", line)
    if match and wanted in (match[1], match[2]):
        name = match[2]
        if not name.startswith(kind + ": ") or not name.endswith(f" ({team})"):
            sys.exit(f"{wanted!r} is {name!r}, not a {kind} identity of team {team}")
        print(match[1], name)
        break
else:
    sys.exit(f"the keychain has no valid identity {wanted!r}")
' "$1" "$2" "$team" 2>&1) || fail "$found"
    echo "$found"
}
# By their hashes: a name can be on two certificates, an old and a renewed
# one.
app_found=$(identity "$app_identity" "Developer ID Application")
app_hash=${app_found%% *}
app_name=${app_found#* }
installer_found=$(identity "$installer_identity" "Developer ID Installer")
installer_hash=${installer_found%% *}
installer_name=${installer_found#* }
ok "signing as \"$app_name\" and \"$installer_name\""
xcrun notarytool history --keychain-profile "$profile" > /dev/null ||
    fail "notarytool cannot use the profile $profile (xcrun notarytool store-credentials)"
ok "the notarytool profile $profile works"

work=$(mktemp -d "${TMPDIR:-/tmp}/tsubame-sign-$version.XXXXXX")
echo "working in $work (delete it when you are done)"
stem="tsubame-$version-macos-arm64"
unsigned_tar="$stem-unsigned.tar.gz"
unsigned_pkg="$stem-unsigned.pkg"
unsigned_uninstaller=tsubame-uninstall-unsigned.pkg
signed_pkg="$stem.pkg"
signed_uninstaller=tsubame-uninstall.pkg

# 1. The draft and its unsigned files.
assets=$(gh release view "$tag" -R "$repository" --json isDraft,assets \
    --jq '(.isDraft|tostring) + " " + ([.assets[].name] | join(" "))')
case "$assets" in
    "true "*) ;;
    *) fail "$tag is not a draft: a published release is not signed afterwards" ;;
esac
for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller" SHA256SUMS; do
    case " $assets " in *" $name "*) ;; *) fail "the draft $tag has no $name" ;; esac
done
for name in "$signed_pkg" "$signed_uninstaller"; do
    case " $assets " in
        *" $name "*) [ -n "$force" ] || fail "the draft $tag has $name already (--force replaces it)" ;;
    esac
done
mkdir "$work/draft"
gh release download "$tag" -R "$repository" -D "$work/draft" \
    -p "$unsigned_tar" -p "$unsigned_pkg" -p "$unsigned_uninstaller" -p SHA256SUMS
(
    cd "$work/draft"
    for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller"; do
        grep -E "^[0-9a-f]{64}  $name\$" SHA256SUMS > "$name.sum" || fail "$name is not in SHA256SUMS"
        shasum -a 256 -c "$name.sum" > /dev/null || fail "$name does not have its SHA-256 in SHA256SUMS"
    done
)
# In a run on the tag, or on main (a release started on main makes the
# tag itself; docs/release-ci.md).
for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller"; do
    attested=
    for ref in "refs/tags/$tag" refs/heads/main; do
        if gh attestation verify "$work/draft/$name" --repo "$repository" \
            --signer-workflow "$repository/.github/workflows/release.yml" --source-ref "$ref" \
            --source-digest "$commit" --signer-digest "$commit" --deny-self-hosted-runners > /dev/null 2>&1; then
            attested=1
            break
        fi
    done
    [ -n "$attested" ] || fail "$name was not made by the release workflow of commit $commit, in a run on $tag or main"
    ok "$name is in SHA256SUMS, built by the release workflow from $commit"
done

# 2. to 4. Signed, notarized, stapled, accepted.
"$here/release-sign-macos.sh" --version "$version" --team "$team" --built "$work/draft" --out "$work/out" \
    --app-identity "$app_hash" --installer-identity "$installer_hash" --notary-profile "$profile"

# 5. Upload, with their lines in SHA256SUMS.
cp "$work/out/SHA256SUMS" "$work/signed.sums"
grep -v -E "  ($signed_pkg|$signed_uninstaller)\$" "$work/draft/SHA256SUMS" > "$work/SHA256SUMS" || true
cat "$work/signed.sums" >> "$work/SHA256SUMS"
if [ -n "$force" ]; then
    gh release upload "$tag" -R "$repository" --clobber "$work/out/$signed_pkg" "$work/out/$signed_uninstaller"
else
    gh release upload "$tag" -R "$repository" "$work/out/$signed_pkg" "$work/out/$signed_uninstaller"
fi
gh release upload "$tag" -R "$repository" --clobber "$work/SHA256SUMS"
echo
cat "$work/signed.sums"
echo "uploaded $signed_pkg and $signed_uninstaller to the draft $tag, and their lines to SHA256SUMS."
echo "Next: try them on this Mac as a user would (docs/release.md, \"macOS\"), then publish."
echo "The signed files are also in $work/out."
