#!/bin/bash
# Stand-ins for the team's Developer ID identities, for a rehearsal and for
# CI's try of the release signing (docs/release-ci.md, "The jobs"):
#
#     scripts/release-stand-in-apple.sh <new directory> <Team ID>
#
# Two self-signed certificates named as Apple names the team's, "Developer
# ID Application: Stand-in (<Team ID>)" and "Developer ID Installer:
# Stand-in (<Team ID>)", trusted on this Mac (the administrators' trust
# settings, with sudo: productsign and `security find-identity -v` take
# no untrusted identity), and exported in both layouts the real ones may
# come in from Keychain Access (scripts/release-keychain-macos.sh takes
# either), each .p12 with a password of its own:
#
#     <dir>/developer-id.p12, <dir>/password                both identities
#     <dir>/application.p12, <dir>/application.password    the Application one
#     <dir>/installer.p12, <dir>/installer.password        the Installer one
#
# and one for each again, as openssl re-exports them, with every
# certificate of its input: each also brings Apple's Developer ID
# intermediate certificate (G2), the one release-keychain-macos.sh would
# otherwise fetch and import (fetched here from Apple and checked against
# that script's pinned SHA-256):
#
#     <dir>/application-with-intermediate.p12, .password
#     <dir>/installer-with-intermediate.p12, .password
#
# Their private keys exist nowhere else. Apple accepts none of it: nothing
# signed with them is notarized, and Gatekeeper refuses it. This Mac goes on
# trusting the two certificates after the script (they are valid for two
# days): do not run it on a Mac you use for anything else.
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: $0 <new directory> <Team ID>" >&2; exit 2; }
dir=$1
team=$2
[[ "$team" =~ ^[A-Z0-9]{10}$ ]] || { echo "::error::$team is not a Team ID" >&2; exit 2; }
openssl=/usr/bin/openssl
mkdir "$dir"
work=$(mktemp -d)
# One keychain with both identities, and one with each alone: `security
# export` exports every identity of a keychain.
cleanup() {
    for keychain in both application installer; do
        security delete-keychain "$work/$keychain.keychain-db" 2> /dev/null || true
    done
    rm -rf "$work"
}
trap cleanup EXIT
password=$("$openssl" rand -hex 24)
for keychain in both application installer; do
    security create-keychain -p "$password" "$work/$keychain.keychain-db"
    security unlock-keychain -p "$password" "$work/$keychain.keychain-db"
done
# certificate <name> <kind> <extended key usage>
certificate() {
    printf '%s\n' "[req]" "distinguished_name = dn" "prompt = no" "x509_extensions = ext" \
        "[dn]" "CN = $2: Stand-in ($team)" "OU = $team" "O = Stand-in" \
        "[ext]" "basicConstraints = critical,CA:false" "keyUsage = critical,digitalSignature" \
        "extendedKeyUsage = critical,$3" > "$work/$1.cnf"
    "$openssl" req -x509 -newkey rsa:2048 -nodes -keyout "$work/$1.key" -out "$work/$1.pem" -days 2 \
        -config "$work/$1.cnf" 2> /dev/null
    "$openssl" pkcs12 -export -inkey "$work/$1.key" -in "$work/$1.pem" -out "$work/$1.p12" \
        -passout "pass:$password" -name "$1"
    # Imported so that `security export` may read the key (no prompt):
    # beside the other identity, and alone.
    for keychain in both "$1"; do
        security import "$work/$1.p12" -k "$work/$keychain.keychain-db" -P "$password" -f pkcs12 \
            -T /usr/bin/security > /dev/null
    done
    sudo security add-trusted-cert -d -r trustRoot -k "$work/both.keychain-db" "$work/$1.pem"
}
# Apple's extended key usages: code signing, and Developer ID Installer's.
certificate application "Developer ID Application" codeSigning
certificate installer "Developer ID Installer" 1.2.840.113635.100.4.13
# Apple's intermediate, from where release-keychain-macos.sh takes it,
# checked as that script checks it.
here=$(cd "$(dirname "$0")" && pwd)
pinned() { sed -n "s/^$1=//p" "$here/release-keychain-macos.sh"; }
intermediate_url=$(pinned intermediate_url)
intermediate_sha256=$(pinned intermediate_sha256)
[[ "$intermediate_url" =~ ^https:// ]] && [[ "$intermediate_sha256" =~ ^[0-9a-f]{64}$ ]] ||
    { echo "::error::release-keychain-macos.sh pins no intermediate certificate" >&2; exit 1; }
. "$here/download.sh"
download "$intermediate_url" "$work/intermediate.cer"
echo "$intermediate_sha256  $work/intermediate.cer" | shasum -a 256 -c - > /dev/null ||
    { echo "::error::$intermediate_url is not the certificate release-keychain-macos.sh pins" >&2; exit 1; }
"$openssl" x509 -inform der -in "$work/intermediate.cer" -out "$work/intermediate.pem"
# export_p12 <keychain> <.p12 name> <password file name>
export_p12() {
    local secret
    secret=$("$openssl" rand -hex 24)
    security export -k "$work/$1.keychain-db" -t identities -f pkcs12 -P "$secret" -o "$dir/$2.p12" > /dev/null
    (umask 077 && printf '%s\n' "$secret" > "$dir/$3")
}
export_p12 both developer-id password
export_p12 application application application.password
export_p12 installer installer installer.password
# with_intermediate <name>: the identity and Apple's intermediate, in one
# .p12 made by openssl.
with_intermediate() {
    local secret
    secret=$("$openssl" rand -hex 24)
    (umask 077 && "$openssl" pkcs12 -export -inkey "$work/$1.key" -in "$work/$1.pem" \
        -certfile "$work/intermediate.pem" -name "$1" -passout "pass:$secret" \
        -out "$dir/$1-with-intermediate.p12" &&
        printf '%s\n' "$secret" > "$dir/$1-with-intermediate.password")
}
with_intermediate application
with_intermediate installer
echo "stand-ins for team $team's Developer ID identities in $dir (trusted on this Mac only):" \
    "developer-id.p12 with both, application.p12 and installer.p12 with one each," \
    "and application-with-intermediate.p12 and installer-with-intermediate.p12 with Apple's intermediate too"
