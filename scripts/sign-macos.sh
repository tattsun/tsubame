#!/bin/sh
# The fallback for a Mac part that CI could not finish (docs/release.md,
# "The fallback: signing on your own Mac"): signs, notarizes and staples
# the macOS packages of a release, by hand, on a maintainer's Mac, from the
# unsigned files a run of the release workflow made, and adds them to the
# release of their version, published or a draft, as release.yml's
# macos-attach does:
#
#     scripts/sign-macos.sh v1.2.3 <run id>
#
# <run id>: the run of release.yml whose macos-package made the files
# (its artifact macos-built, kept 14 days; a run of the macOS part alone,
# `-f part=macos` on the tag, makes them again).
#
# Run it in your own clone, with the tag you reviewed checked out
# (git checkout v1.2.3): the entitlements, the scripts that sign and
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
#  1. the release: there, on the tag's commit, with no macOS file yet;
#  2. the run's unsigned macOS files, against their SHA256SUMS and
#     GitHub's provenance: made by this repository's release workflow, as
#     it is at this commit, from this commit, in a run on this tag or on
#     main, on GitHub's runners (as scripts/sign-update-manifest.sh checks
#     the manifest);
#  3. as the release workflow's macos-sign job does it
#     (scripts/release-sign-macos.sh): the bundle signed with the Developer
#     ID Application identity, inside out, and checked (check-release.sh);
#     the installer package made again around it and compared with the
#     workflow's; both packages signed with the Developer ID Installer
#     identity, notarized and stapled, and accepted by Gatekeeper, as is
#     the bundle. None of the bundle's programs runs here: their files
#     say which team they were built for;
#  4. adds them to the release as macos-attach does
#     (scripts/release-attach-macos.sh): the signed packages, the unsigned
#     files, the SBOM and SHA256SUMS-macos, and the line of the notes that
#     said the Mac files would follow is removed.
set -eu

repository=tattsun/tsubame
usage() { echo "usage: $0 v1.2.3 <run id>" >&2; exit 2; }
fail() { echo "error: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }

[ $# -eq 2 ] || usage
tag=$1
run=$2
case "$tag" in
    v[0-9]*.[0-9]*.[0-9]*) version=${tag#v} ;;
    *) echo "error: $tag is not a tag of the form v1.2.3" >&2; exit 2 ;;
esac
case "$run" in
    *[!0-9]* | "") echo "error: $run is not a run id" >&2; exit 2 ;;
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

# 1. The release, before anything is notarized for it.
assets=$(gh release view "$tag" -R "$repository" --json assets --jq '[.assets[].name] | join(" ")') ||
    fail "$tag has no release: the Windows part makes it (a release of the macOS part alone adds to it)"
case " $assets " in
    *-macos-* | *" tsubame-uninstall"* | *" SHA256SUMS-macos "*)
        fail "the release $tag has macOS files already ($assets)" ;;
esac
tagged=$(gh api "repos/$repository/commits/$tag" --jq .sha)
[ "$tagged" = "$commit" ] || fail "GitHub's tag $tag is on $tagged, this clone's on $commit"
ok "the release $tag is on $commit and has no macOS file yet"

# 2. The run's unsigned files.
made=$(gh api "repos/$repository/actions/runs/$run" --jq '.path + " " + .head_sha')
[ "$made" = ".github/workflows/release.yml $commit" ] ||
    fail "run $run is not one of release.yml on $commit ($made)"
gh run download "$run" -R "$repository" -n macos-built -D "$work/built" ||
    fail "run $run has no artifact macos-built (kept 14 days: a run of the macOS part alone, on the tag, makes it again)"
(
    cd "$work/built"
    for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller" "$stem.cdx.json"; do
        grep -E "^[0-9a-f]{64}  $name\$" SHA256SUMS > "$work/$name.sum" || fail "$name is not in SHA256SUMS"
    done
    shasum -a 256 -c SHA256SUMS > /dev/null || fail "the files do not have their SHA-256 in SHA256SUMS"
    [ "$(find . -type f ! -name SHA256SUMS | wc -l | tr -d ' ')" = "$(wc -l < SHA256SUMS | tr -d ' ')" ] ||
        fail "the artifact holds files SHA256SUMS does not list"
)
# In a run on the tag, or on main (a release started on main makes the
# tag itself; docs/release-ci.md).
for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller"; do
    attested=
    for ref in "refs/tags/$tag" refs/heads/main; do
        if gh attestation verify "$work/built/$name" --repo "$repository" \
            --signer-workflow "$repository/.github/workflows/release.yml" --source-ref "$ref" \
            --source-digest "$commit" --signer-digest "$commit" --deny-self-hosted-runners > /dev/null 2>&1; then
            attested=1
            break
        fi
    done
    [ -n "$attested" ] || fail "$name was not made by the release workflow of commit $commit, in a run on $tag or main"
    ok "$name is in SHA256SUMS, built by the release workflow from $commit"
done

# 3. Signed, notarized, stapled, accepted.
"$here/release-sign-macos.sh" --version "$version" --team "$team" --built "$work/built" --out "$work/out" \
    --app-identity "$app_hash" --installer-identity "$installer_hash" --notary-profile "$profile"

# 4. Added to the release.
TAG=$tag COMMIT=$commit GH_REPO=$repository \
    BUILT_SUMS=$(tr '\n' ';' < "$work/built/SHA256SUMS") SIGNED_SUMS=$(tr '\n' ';' < "$work/out/SHA256SUMS") \
    "$here/release-attach-macos.sh" "$work/built" "$work/out"
echo
echo "Next: try the package as a user would (docs/release.md, \"The fallback: signing on your own Mac\")."
echo "The signed files are also in $work/out."
