#!/bin/bash
# Stand-ins for the owner's Developer ID identities, for a rehearsal and
# for CI's try of the release signing (docs/release-ci.md, "The jobs"):
#
#     scripts/release-stand-in-apple.sh <new directory> <Team ID>
#
# Two self-signed certificates named as Apple names the team's, "Developer
# ID Application: Stand-in (<Team ID>)" and "Developer ID Installer:
# Stand-in (<Team ID>)", trusted on this Mac (the administrators' trust
# settings, with sudo: productsign and `security find-identity -v` take
# no untrusted identity), and exported in both layouts the owner's may
# come in from Keychain Access (scripts/release-keychain-macos.sh takes
# either), each .p12 with a password of its own:
#
#     <dir>/developer-id.p12, <dir>/password                both identities
#     <dir>/application.p12, <dir>/application.password    the Application one
#     <dir>/installer.p12, <dir>/installer.password        the Installer one
#
# Their private keys exist nowhere else.
# Apple accepts none of it: nothing signed with them is notarized, and
# Gatekeeper refuses it. Only for a runner that is thrown away after the
# job: the trust settings stay.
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
echo "stand-ins for team $team's Developer ID identities in $dir (trusted on this runner only):" \
    "developer-id.p12 with both, application.p12 and installer.p12 with one each"
