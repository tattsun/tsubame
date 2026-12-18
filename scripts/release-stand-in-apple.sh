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
# no untrusted identity), and exported as one .p12 with both, as the
# owner exports theirs from Keychain Access: <dir>/developer-id.p12, its
# password in <dir>/password. Their private keys exist nowhere else.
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
keychain="$work/stand-in.keychain-db"
cleanup() {
    security delete-keychain "$keychain" 2> /dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
password=$("$openssl" rand -hex 24)
security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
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
    # Imported so that `security export` may read the key (no prompt).
    security import "$work/$1.p12" -k "$keychain" -P "$password" -f pkcs12 -T /usr/bin/security > /dev/null
    sudo security add-trusted-cert -d -r trustRoot -k "$keychain" "$work/$1.pem"
}
# Apple's extended key usages: code signing, and Developer ID Installer's.
certificate application "Developer ID Application" codeSigning
certificate installer "Developer ID Installer" 1.2.840.113635.100.4.13
security export -k "$keychain" -t identities -f pkcs12 -P "$password" -o "$dir/developer-id.p12" > /dev/null
(umask 077 && printf '%s\n' "$password" > "$dir/password")
echo "stand-ins for team $team's Developer ID identities in $dir/developer-id.p12 (trusted on this runner only)"
