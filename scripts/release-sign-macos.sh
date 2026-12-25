#!/bin/bash
# The macOS release files, signed, notarized and stapled from the unsigned
# ones: what release.yml's `macos-sign` job runs after the approval of the
# `release` environment, and scripts/sign-macos.sh on a maintainer's Mac
# (docs/release-ci.md, "macOS"; docs/release.md, "macOS"). It runs Apple's
# tools and the repository's scripts on the files, and none of the
# bundle's programs: they are signed and checked, never run, since this
# runs beside the credentials.
#
#     scripts/release-sign-macos.sh --version <a.b.c> --team <Team ID> --built <dir> --out <dir>
#         (--app-identity <SHA-1> --installer-identity <SHA-1> | --identities <file>)
#         (--notary-profile <name> | --notary-api | --stand-in)
#
#     --built <dir>           the unsigned files, their SHA-256 and provenance
#                             checked already: tsubame-<version>-macos-arm64-
#                             unsigned.tar.gz and -unsigned.pkg,
#                             tsubame-uninstall-unsigned.pkg
#     --out <dir>             where the signed packages go (new, or empty)
#     --app-identity          the Developer ID Application identity, by its
#                             SHA-1 hash (`security find-identity`)
#     --installer-identity    the Developer ID Installer identity, likewise
#     --identities <file>     both, from the lines app-identity=<SHA-1> and
#                             installer-identity=<SHA-1> of a file
#                             (what scripts/release-keychain-macos.sh writes)
#     --notary-profile <name> notarytool's profile in the keychain (by hand:
#                             xcrun notarytool store-credentials)
#     --notary-api            the App Store Connect API key, from the
#                             environment (CI): APPLE_NOTARY_KEY (the .p8's
#                             text), APPLE_NOTARY_KEY_ID, APPLE_NOTARY_ISSUER
#     --stand-in              a rehearsal's identities, self-signed stand-ins:
#                             signed and checked as a release is, but not
#                             notarized, stapled or put to Gatekeeper, which
#                             accept only Apple's
#
# In order, stopping at the first problem:
#  1. the bundle: built for the team (its programs' files say so), signed
#     with the Developer ID Application identity, inside out, with the
#     hardened runtime and each program's entitlements
#     (packaging/macos/sign-programs.sh), then check-release.sh;
#  2. the installer package made again around the signed bundle
#     (build-pkg.sh) and compared with the unsigned one (compare-pkg.py):
#     the same files, scripts and pages, the bundle's files the same but
#     for the code signatures;
#  3. both packages signed with the Developer ID Installer identity
#     (productsign), notarized (notarytool submit --wait, Apple's log
#     fetched either way) and stapled; Gatekeeper must accept them, and
#     the bundle, as notarized.
# It writes tsubame-<version>-macos-arm64.pkg and tsubame-uninstall.pkg
# into <out>, and their SHA-256 into <out>/SHA256SUMS; in a GitHub Actions
# step also as the step's output `sums` (the lines joined with ";"). Its last
# line, "signed packages: " and the same, is what macos-manifest reads in
# this job's log (scripts/release-wait-macos-signed.sh).
set -euo pipefail

version= team= built= out= app_identity= installer_identity= identities= notary=
usage() {
    echo "usage: $0 --version <a.b.c> --team <Team ID> --built <dir> --out <dir>" \
        "(--app-identity <SHA-1> --installer-identity <SHA-1> | --identities <file>)" \
        "(--notary-profile <name> | --notary-api | --stand-in)" >&2
    exit 2
}
fail() { echo "::error::$*" >&2; exit 1; }
ok() { echo "ok: $*"; }
while [ $# -gt 0 ]; do
    case "$1" in
        --version) [ $# -ge 2 ] || usage; version=$2; shift ;;
        --team) [ $# -ge 2 ] || usage; team=$2; shift ;;
        --built) [ $# -ge 2 ] || usage; built=$2; shift ;;
        --out) [ $# -ge 2 ] || usage; out=$2; shift ;;
        --app-identity) [ $# -ge 2 ] || usage; app_identity=$2; shift ;;
        --installer-identity) [ $# -ge 2 ] || usage; installer_identity=$2; shift ;;
        --identities) [ $# -ge 2 ] || usage; identities=$2; shift ;;
        --notary-profile) [ $# -ge 2 ] || usage; notary=profile; profile=$2; shift ;;
        --notary-api) notary=api ;;
        --stand-in) notary=stand-in ;;
        *) usage ;;
    esac
    shift
done
[ -n "$version" ] && [ -n "$team" ] && [ -n "$built" ] && [ -n "$out" ] && [ -n "$notary" ] || usage
if [ -n "$identities" ]; then
    [ -z "$app_identity" ] && [ -z "$installer_identity" ] || usage
    [ -f "$identities" ] || fail "no file $identities"
    app_identity=$(sed -n 's/^app-identity=//p' "$identities")
    installer_identity=$(sed -n 's/^installer-identity=//p' "$identities")
fi
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$version is not a version"
[[ "$team" =~ ^[A-Z0-9]{10}$ ]] || fail "$team is not a Team ID (ten upper-case letters and digits)"
[[ "$app_identity" =~ ^[0-9A-F]{40}$ ]] || fail "--app-identity is an identity's SHA-1 hash (40 hexadecimal digits)"
[[ "$installer_identity" =~ ^[0-9A-F]{40}$ ]] || fail "--installer-identity is an identity's SHA-1 hash (40 hexadecimal digits)"
[ "$(uname -s)" = Darwin ] || fail "this runs on a Mac"
root=$(cd "$(dirname "$0")/.." && pwd)
stem="tsubame-$version-macos-arm64"
unsigned_tar="$stem-unsigned.tar.gz"
unsigned_pkg="$stem-unsigned.pkg"
unsigned_uninstaller=tsubame-uninstall-unsigned.pkg
signed_pkg="$stem.pkg"
signed_uninstaller=tsubame-uninstall.pkg
for name in "$unsigned_tar" "$unsigned_pkg" "$unsigned_uninstaller"; do
    [ -f "$built/$name" ] || fail "$built has no $name"
done
mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || fail "$out is not empty"
work=$(mktemp -d "${TMPDIR:-/tmp}/tsubame-sign-$version.XXXXXX")
key=
cleanup() {
    [ -z "$key" ] || rm -f "$key"
    rm -rf "$work"
}
trap cleanup EXIT

# notarytool's sign-in: the profile, or the API key in a file of this
# user's alone, deleted at the end.
notary_args=()
case "$notary" in
    profile) notary_args=(--keychain-profile "$profile") ;;
    api)
        [ -n "${APPLE_NOTARY_KEY:-}" ] && [ -n "${APPLE_NOTARY_KEY_ID:-}" ] && [ -n "${APPLE_NOTARY_ISSUER:-}" ] ||
            fail "--notary-api needs APPLE_NOTARY_KEY, APPLE_NOTARY_KEY_ID and APPLE_NOTARY_ISSUER"
        key="$work/notary-key.p8"
        (umask 077 && printf '%s\n' "$APPLE_NOTARY_KEY" > "$key")
        unset APPLE_NOTARY_KEY
        notary_args=(--key "$key" --key-id "$APPLE_NOTARY_KEY_ID" --issuer "$APPLE_NOTARY_ISSUER") ;;
esac

# 1. The bundle, signed. A file from a download may carry a quarantine
# mark; any extended attribute would stop codesign.
mkdir "$work/bundle"
tar -xzf "$built/$unsigned_tar" -C "$work/bundle"
app="$work/bundle/tsubame.app"
[ -d "$app" ] || fail "$unsigned_tar holds no tsubame.app"
xattr -cr "$app"
bundled=$(plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist")
[ "$bundled" = "$version" ] || fail "the bundle is version $bundled, not $version"
stand_in=()
[ "$notary" != stand-in ] || stand_in=(--stand-in)
"$root/packaging/macos/sign-programs.sh" "$app" "$app_identity" "$team" ${stand_in[@]+"${stand_in[@]}"}
"$root/packaging/macos/check-release.sh" "$app" "$team" ${stand_in[@]+"${stand_in[@]}"}
ok "the bundle is $version, built for team $team and signed for it"

# 2. The installer package around the signed bundle, compared with the
# unsigned one.
"$root/packaging/macos/build-pkg.sh" "$app" "$work/rebuilt.pkg"
python3 -I -B "$root/packaging/macos/compare-pkg.py" "$built/$unsigned_pkg" "$work/rebuilt.pkg" "$app" ||
    fail "the package made here is not the unsigned one but for the signatures"
ok "the package made here holds the signed bundle, and is the unsigned one but for the signatures"

# 3. Signed, notarized, stapled, accepted.
productsign --sign "$installer_identity" --timestamp "$work/rebuilt.pkg" "$out/$signed_pkg"
productsign --sign "$installer_identity" --timestamp "$built/$unsigned_uninstaller" "$out/$signed_uninstaller"
for name in "$signed_pkg" "$signed_uninstaller"; do
    pkg="$out/$name"
    pkgutil --check-signature "$pkg" > "$work/$name.signature" || { cat "$work/$name.signature"; fail "$name: the signature does not check"; }
    grep -qF "Developer ID Installer: " "$work/$name.signature" && grep -qF "($team)" "$work/$name.signature" ||
        { cat "$work/$name.signature"; fail "$name is not signed with the team's Developer ID Installer"; }
    if [ "$notary" = stand-in ]; then
        ok "$name signed with the stand-in installer identity (a rehearsal: not notarized)"
        continue
    fi
    echo "notarizing $name (this takes a few minutes)"
    xcrun notarytool submit "$pkg" "${notary_args[@]}" --wait --output-format json > "$work/$name.notary.json" || true
    submission=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("id", ""))' "$work/$name.notary.json" 2> /dev/null || true)
    status=$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1])).get("status", ""))' "$work/$name.notary.json" 2> /dev/null || true)
    if [ -n "$submission" ]; then
        xcrun notarytool log "$submission" "${notary_args[@]}" "$work/$name.notary-log.json" > /dev/null || true
    fi
    if [ "$status" != Accepted ]; then
        cat "$work/$name.notary.json" >&2
        [ ! -f "$work/$name.notary-log.json" ] || cat "$work/$name.notary-log.json" >&2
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
if [ "$notary" != stand-in ]; then
    # The bundle's code is in the installer's ticket.
    spctl --assess --type execute --verbose=2 "$app" > "$work/bundle.gatekeeper" 2>&1 ||
        { cat "$work/bundle.gatekeeper"; fail "Gatekeeper does not accept the bundle"; }
    grep -q 'source=Notarized Developer ID' "$work/bundle.gatekeeper" ||
        { cat "$work/bundle.gatekeeper"; fail "Gatekeeper does not see the bundle as notarized"; }
    ok "Gatekeeper accepts the bundle as notarized"
fi
(cd "$out" && shasum -a 256 "$signed_pkg" "$signed_uninstaller" > SHA256SUMS && cat SHA256SUMS)
sums=$(tr '\n' ';' < "$out/SHA256SUMS")
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "sums=$sums" >> "$GITHUB_OUTPUT"
fi
echo "signed packages: $sums"
