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
#  2. the bundle: built for the team, signed with the Developer ID
#     Application identity (sign-bundle.sh, hardened runtime, each
#     program's entitlements), then check-release.sh;
#  3. the installer package, made again around the signed bundle
#     (build-pkg.sh), and compared with the one the workflow made: the same
#     files, scripts and pages, the bundle's files the same but for the
#     code signatures;
#  4. both packages signed with the Developer ID Installer identity
#     (productsign), notarized (notarytool submit --wait) and stapled;
#     Gatekeeper must accept them, and the bundle, as notarized;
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
macos="$root/packaging/macos"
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
# The hash signs the programs (a name can be on two certificates, an old
# and a renewed one); productsign takes the name.
app_found=$(identity "$app_identity" "Developer ID Application")
app_hash=${app_found%% *}
app_name=${app_found#* }
installer_found=$(identity "$installer_identity" "Developer ID Installer")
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

# 2. The bundle, signed. Downloads by gh carry no quarantine mark; any
# other extended attribute would stop codesign.
mkdir "$work/bundle"
tar -xzf "$work/draft/$unsigned_tar" -C "$work/bundle"
app="$work/bundle/tsubame.app"
[ -d "$app" ] || fail "$unsigned_tar holds no tsubame.app"
xattr -cr "$app"
bundled=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")
[ "$bundled" = "$version" ] || fail "the bundle is version $bundled, the tag $version"
# All of it is read: sed, not head, which closes the pipe on the host.
first=$("$app/Contents/MacOS/tsubame-host" signing | sed -n 1p)
[ "$first" = "team      $team" ] || fail "the bundle was not built for team $team (its host says: $first)"
ok "the bundle is $version, built for team $team"
"$macos/sign-bundle.sh" "$app" "$app_hash"
"$macos/check-release.sh" "$app" "$team"

# 3. The installer package around the signed bundle, compared with the one
# the release workflow made.
"$macos/build-pkg.sh" "$app" "$work/rebuilt.pkg"
python3 -I -B "$macos/compare-pkg.py" "$work/draft/$unsigned_pkg" "$work/rebuilt.pkg" "$app" ||
    fail "the package made here is not the workflow's but for the signatures"
ok "the package made here holds the signed bundle, and is the workflow's but for the signatures"

# 4. Signed, notarized, stapled, accepted.
mkdir "$work/out"
productsign --sign "$installer_name" --timestamp "$work/rebuilt.pkg" "$work/out/$signed_pkg"
productsign --sign "$installer_name" --timestamp "$work/draft/$unsigned_uninstaller" "$work/out/$signed_uninstaller"
for name in "$signed_pkg" "$signed_uninstaller"; do
    pkg="$work/out/$name"
    pkgutil --check-signature "$pkg" > "$work/$name.signature" || { cat "$work/$name.signature"; fail "$name: the signature does not check"; }
    grep -qF "Developer ID Installer: " "$work/$name.signature" && grep -qF "($team)" "$work/$name.signature" ||
        { cat "$work/$name.signature"; fail "$name is not signed with the team's Developer ID Installer"; }
    echo "notarizing $name (this takes a few minutes)"
    xcrun notarytool submit "$pkg" --keychain-profile "$profile" --wait --output-format json > "$work/$name.notary.json" ||
        true
    submission=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("id", ""))' "$work/$name.notary.json" 2> /dev/null || true)
    status=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("status", ""))' "$work/$name.notary.json" 2> /dev/null || true)
    if [ -n "$submission" ]; then
        xcrun notarytool log "$submission" --keychain-profile "$profile" "$work/$name.notary-log.json" > /dev/null || true
    fi
    if [ "$status" != Accepted ]; then
        cat "$work/$name.notary.json" >&2
        [ -f "$work/$name.notary-log.json" ] && cat "$work/$name.notary-log.json" >&2
        fail "$name was not notarized (status: ${status:-none})"
    fi
    issues=$(python3 -I -c 'import json, sys; print(len(json.load(open(sys.argv[1])).get("issues") or []))' "$work/$name.notary-log.json" 2> /dev/null || echo "?")
    ok "$name notarized (submission $submission, $issues issues in Apple's log)"
    xcrun stapler staple "$pkg"
    xcrun stapler validate "$pkg"
    spctl --assess --type install --verbose=2 "$pkg" > "$work/$name.gatekeeper" 2>&1 ||
        { cat "$work/$name.gatekeeper"; fail "Gatekeeper does not accept $name"; }
    grep -q 'source=Notarized Developer ID' "$work/$name.gatekeeper" ||
        { cat "$work/$name.gatekeeper"; fail "Gatekeeper does not see $name as notarized"; }
    ok "Gatekeeper accepts $name as notarized"
done
# The bundle's code is in the installer's ticket.
spctl --assess --type execute --verbose=2 "$app" > "$work/bundle.gatekeeper" 2>&1 ||
    { cat "$work/bundle.gatekeeper"; fail "Gatekeeper does not accept the bundle"; }
grep -q 'source=Notarized Developer ID' "$work/bundle.gatekeeper" ||
    { cat "$work/bundle.gatekeeper"; fail "Gatekeeper does not see the bundle as notarized"; }
ok "Gatekeeper accepts the bundle as notarized"

# 5. Upload, with their lines in SHA256SUMS.
(cd "$work/out" && shasum -a 256 "$signed_pkg" "$signed_uninstaller") > "$work/signed.sums"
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
