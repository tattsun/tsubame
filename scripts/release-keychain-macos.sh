#!/bin/bash
# The Developer ID identities in a keychain of the signing job's own, made
# from the owner's .p12, and deleted after (docs/release-ci.md, "macOS"):
#
#     scripts/release-keychain-macos.sh create <keychain> <Team ID> <identities file>
#     scripts/release-keychain-macos.sh delete <keychain>
#
# create takes the identities from the environment, in one of two
# layouts, as Keychain Access exports them (each identity with its
# private key):
#
#   - one .p12 with both: APPLE_DEVELOPER_ID_P12, the file in base64 (the
#     Developer ID Application and Developer ID Installer identities), and
#     APPLE_DEVELOPER_ID_PASSWORD;
#   - two .p12 files, one identity each: APPLE_DEVELOPER_ID_P12 and
#     APPLE_DEVELOPER_ID_PASSWORD with the Developer ID Application
#     identity, and APPLE_DEVELOPER_ID_INSTALLER_P12 and
#     APPLE_DEVELOPER_ID_INSTALLER_PASSWORD with the Developer ID
#     Installer identity.
#
# The two installer variables go together: both set (not empty) or
# neither. It makes the keychain with a password made here and kept
# nowhere, imports each .p12 for codesign and productsign alone, and puts
# the keychain first in the search list. Then it finds the two identities
# by kind and Team ID among all it imported, valid (their chain reaches
# Apple's root; Apple's Developer ID intermediate is found in the job
# keychain, where a .p12 may put it, in the runner's System keychain or in
# the search list, or else is fetched from Apple and checked against its
# SHA-256 below), one of each, and appends their SHA-1 hashes to
# <identities file> as app-identity=<hash> and installer-identity=<hash>,
# for release-sign-macos.sh --identities. The log shows the hashes and
# the Team ID, not the certificates' names (which every signed file shows
# anyway), and where the intermediate was found.
#
# delete removes the keychain, with the identities, from the search list
# and the disk.
set -euo pipefail

fail() { echo "::error::$*" >&2; exit 1; }
usage() { echo "usage: $0 create <keychain> <Team ID> <identities file> | delete <keychain>" >&2; exit 2; }
[ $# -ge 2 ] || usage
command=$1
keychain=$2
case "$command" in
    delete)
        [ $# -eq 2 ] || usage
        if [ -e "$keychain" ]; then
            security delete-keychain "$keychain"
            echo "the keychain $keychain is deleted"
        fi
        exit 0 ;;
    create) [ $# -eq 4 ] || usage ;;
    *) usage ;;
esac
team=$3
identities=$4
[[ "$team" =~ ^[A-Z0-9]{10}$ ]] || fail "$team is not a Team ID (ten upper-case letters and digits)"
[ -n "${APPLE_DEVELOPER_ID_P12:-}" ] && [ -n "${APPLE_DEVELOPER_ID_PASSWORD:-}" ] ||
    fail "APPLE_DEVELOPER_ID_P12 and APPLE_DEVELOPER_ID_PASSWORD are needed"
# A secret that is not set reaches the step as an empty value.
installer_p12=false
if [ -n "${APPLE_DEVELOPER_ID_INSTALLER_P12:-}" ] || [ -n "${APPLE_DEVELOPER_ID_INSTALLER_PASSWORD:-}" ]; then
    [ -n "${APPLE_DEVELOPER_ID_INSTALLER_P12:-}" ] && [ -n "${APPLE_DEVELOPER_ID_INSTALLER_PASSWORD:-}" ] ||
        fail "only one of APPLE_DEVELOPER_ID_INSTALLER_P12 and APPLE_DEVELOPER_ID_INSTALLER_PASSWORD is set: set both (the Developer ID Installer identity in a .p12 of its own) or neither (both identities in APPLE_DEVELOPER_ID_P12)"
    installer_p12=true
fi
[ ! -e "$keychain" ] || fail "$keychain exists already"

# Apple's Developer ID Certification Authority (G2), valid until
# 2031-09-17, which issues the team's Developer ID certificates:
# https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer, as
# fetched on 2026-12-18. GitHub's macOS images have it in
# /Library/Keychains/System.keychain; a .p12 may bring it too
# (release-stand-in-apple.sh reads these two lines).
intermediate_url=https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
intermediate_sha256=f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
password=$(/usr/bin/openssl rand -hex 32)
security create-keychain -p "$password" "$keychain"
# Unlocked for six hours, also when the runner sleeps.
security set-keychain-settings -t 21600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
# import_p12 <variable with the .p12 in base64> <variable with its password>:
# decoded into a file only this user may read, imported for codesign and
# productsign alone, and the file deleted.
import_p12() {
    (umask 077 && printf '%s' "${!1}" | base64 --decode > "$work/$1.p12") || fail "$1 is not base64"
    security import "$work/$1.p12" -k "$keychain" -P "${!2}" -f pkcs12 \
        -T /usr/bin/codesign -T /usr/bin/productsign > /dev/null ||
        fail "the .p12 does not import ($1, $2)"
    rm -f "$work/$1.p12"
}
import_p12 APPLE_DEVELOPER_ID_P12 APPLE_DEVELOPER_ID_PASSWORD
from="the .p12"
if [ "$installer_p12" = true ]; then
    import_p12 APPLE_DEVELOPER_ID_INSTALLER_P12 APPLE_DEVELOPER_ID_INSTALLER_PASSWORD
    from="the two .p12 files"
fi
unset APPLE_DEVELOPER_ID_P12 APPLE_DEVELOPER_ID_PASSWORD APPLE_DEVELOPER_ID_INSTALLER_P12 APPLE_DEVELOPER_ID_INSTALLER_PASSWORD
# codesign and productsign may use the keys without asking.
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" > /dev/null
others=()
while IFS= read -r line; do
    line=${line#*\"}
    others+=("${line%\"}")
done < <(security list-keychains -d user)
security list-keychains -d user -s "$keychain" ${others[@]+"${others[@]}"}

# Apple's intermediate: in the job keychain already (a .p12 may bring it:
# one re-exported with openssl keeps every certificate of its input), the
# runner's (in its System keychain), or in another keychain of the search
# list; fetched and imported only when it is in none of them. An import
# that says it is there already is believed only when the pinned
# certificate is then found; the identity check below decides the rest.
# has_intermediate [<keychain>]: whether the keychain, or with none the
# search list, holds the pinned certificate, by SHA-256 alone, whatever
# its label: the hex of each "SHA-256 hash:" line, compared without case.
# The listing is read whole before the comparison (no `grep -q` in the
# pipe, whose early exit would fail it under pipefail), as bytes
# (LC_ALL=C: a label is not always text); no certificate at all is an
# error of find-certificate, read as "not there".
has_intermediate() {
    local hashes
    hashes=$(security find-certificate -a -Z ${1+"$1"} 2> /dev/null | LC_ALL=C tr 'A-Z' 'a-z' |
        LC_ALL=C sed -n 's/^[[:space:]]*sha-256 hash:[[:space:]]*\([0-9a-f]\{64\}\).*$/\1/p') || hashes=
    grep -qxF "$intermediate_sha256" <<< "$hashes"
}
# where_intermediate: where the pinned certificate is; nothing if nowhere.
where_intermediate() {
    if has_intermediate "$keychain"; then
        echo "in the job keychain"
    elif has_intermediate /Library/Keychains/System.keychain; then
        echo "in the runner's System keychain"
    elif has_intermediate; then
        echo "in the keychain search list"
    fi
}
intermediate="Apple's Developer ID intermediate certificate (G2)"
where=$(where_intermediate)
if [ -n "$where" ]; then
    echo "$intermediate is $where"
else
    echo "$intermediate is not in the job keychain, the System keychain or the search list: fetching it from Apple"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 -o "$work/intermediate.cer" "$intermediate_url"
    echo "$intermediate_sha256  $work/intermediate.cer" | shasum -a 256 -c - > /dev/null ||
        fail "$intermediate_url is not the certificate this script pins"
    if ! security import "$work/intermediate.cer" -k "$keychain" > /dev/null 2> "$work/import.txt"; then
        cat "$work/import.txt" >&2
        grep -qF "already exists" "$work/import.txt" || fail "$intermediate does not import into $keychain"
        where=$(where_intermediate)
        [ -n "$where" ] ||
            fail "security import says $intermediate is in $keychain already, but neither that keychain, the System keychain nor the search list holds the pinned certificate"
        echo "security import says $intermediate is there already, and it is $where"
    fi
fi

# The valid identities of the team: one of each kind.
security find-identity -v "$keychain" > "$work/identities.txt"
found() {
    sed -n -E "s/^ *[0-9]+\) ([0-9A-F]{40}) \"$1: .* \($team\)\"\$/\1/p" "$work/identities.txt" | sort -u
}
application=$(found "Developer ID Application")
installer=$(found "Developer ID Installer")
[ "$(printf '%s' "$application" | grep -c .)" -eq 1 ] ||
    fail "$from gave $(printf '%s' "$application" | grep -c .) valid Developer ID Application identities of team $team, not one"
[ "$(printf '%s' "$installer" | grep -c .)" -eq 1 ] ||
    fail "$from gave $(printf '%s' "$installer" | grep -c .) valid Developer ID Installer identities of team $team, not one"
{
    echo "app-identity=$application"
    echo "installer-identity=$installer"
} >> "$identities"
echo "team $team: Developer ID Application $application, Developer ID Installer $installer, from $from, in $keychain"
