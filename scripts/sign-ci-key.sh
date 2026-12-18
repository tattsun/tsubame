#!/bin/sh
# Makes and signs the statement that names the CI key of the update
# manifest, by hand, on the owner's own machine: the same as
# sign-ci-key.ps1, for macOS and Linux (docs/updater.md, "The CI key").
#
#     scripts/sign-ci-key.sh [--spare] <ci-key.pub>
#     scripts/sign-ci-key.sh [--spare] --revoke
#
#     <ci-key.pub>  the public half of the new CI key (RSA 4096)
#     --revoke      name no CI key: updaters that read the statement then
#                   accept only manifests signed by the owner's keys
#     --spare       sign with the spare key instead of the main key
#
# Run it in your own clone, at main (git switch main && git pull). It
# writes packaging/update/ci-key.json and ci-key.json.sig there, with the
# serial after the one committed. Both are public: hand them to Home,
# which commits them and sets CI_KEY_SERIAL_FLOOR in keys.rs to the new
# serial in the same pull request. Needs git, ssh-keygen of OpenSSH 8.1
# or later, and the SSH agent that holds the owner's key (SSH_AUTH_SOCK;
# the password manager's, which asks before every use). No private key
# passes through here.
#
# Stops at the first problem; the steps are those of the .ps1 (see there).

set -eu

namespace=tsubame-update-key
key=SIGNING
revoke=
public=
usage() { echo "usage: $0 [--spare] <ci-key.pub> | [--spare] --revoke" >&2; exit 2; }
fail() { echo "error: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --spare) key=SPARE ;;
        --revoke) revoke=1 ;;
        -*) echo "error: unknown option $1" >&2; exit 2 ;;
        *) [ -z "$public" ] || usage; public=$1 ;;
    esac
    shift
done
if [ -n "$revoke" ]; then [ -z "$public" ] || usage; else [ -n "$public" ] || usage; fi
here=$(cd "$(dirname "$0")" && pwd)

# 0. This clone, at the commit checked out: keys.rs and the statement
# committed are read from it.
root=$(git -C "$here" rev-parse --show-toplevel)
head=$(git -C "$root" rev-parse --verify HEAD)
work=$(mktemp -d)
git -C "$root" show "HEAD:crates/tsubame-update/src/keys.rs" > "$work/keys.rs"
constant() {
    sed -n "s/^pub const $1: &str = \"\\([^\"]*\\)\";\$/\\1/p" "$work/keys.rs" | grep . ||
        fail "no $1 in keys.rs at $head"
}
signing=$(constant SIGNING_FINGERPRINT)
spare=$(constant SPARE_FINGERPRINT)

# 1. The serial: one more than the statement committed, if there is one.
previous=0
if git -C "$root" cat-file -e "HEAD:packaging/update/ci-key.json" 2> /dev/null; then
    git -C "$root" show "HEAD:packaging/update/ci-key.json" > "$work/previous.json"
    previous=$(sed -n 's/^  "serial": \([0-9][0-9]*\),$/\1/p' "$work/previous.json")
    [ -n "$previous" ] || fail "packaging/update/ci-key.json at $head has no serial"
fi
serial=$((previous + 1))

# 2. The CI key: RSA 4096, not one of the owner's two.
named=
if [ -z "$revoke" ]; then
    [ -f "$public" ] || fail "no file $public"
    case "$(head -c 8 "$public")" in "ssh-rsa "*) ;; *) fail "$public is not an RSA public key (ssh-rsa)" ;; esac
    listed=$(ssh-keygen -l -E sha256 -f "$public") || fail "ssh-keygen cannot read $public"
    bits=$(echo "$listed" | awk '{ print $1 }')
    named=$(echo "$listed" | awk '{ print $2 }')
    [ "$bits" = 4096 ] || fail "$public has $bits bits; the CI key is RSA 4096"
    case "$named" in SHA256:*) ;; *) fail "no SHA-256 fingerprint for $public" ;; esac
    if [ "$named" = "$signing" ] || [ "$named" = "$spare" ]; then
        fail "$public is one of the owner's keys; the CI key is a key of its own"
    fi
fi

# 3. The statement, in the form the updater reads (statement.rs, render).
made=$(date -u +%s)
statement="$work/ci-key.json"
printf '{\n  "format": 1,\n  "product": "tsubame",\n  "purpose": "update-ci-key",\n  "serial": %s,\n  "key": "%s",\n  "made": %s\n}\n' \
    "$serial" "$named" "$made" > "$statement"

# 4. Sign and verify.
fingerprint=$(constant "${key}_FINGERPRINT")
constant "$key" > "$work/key.pub"
ssh-keygen -l -E sha256 -f "$work/key.pub" | grep -qF " $fingerprint " ||
    fail "the key's fingerprint is not $fingerprint"
echo "the statement, serial $serial (the one committed: $previous):"
cat "$statement"
echo "signing with the $(echo "$key" | tr 'A-Z' 'a-z') key $fingerprint, from keys.rs at $head; the agent asks for approval"
ssh-keygen -Y sign -n "$namespace" -f "$work/key.pub" "$statement"
printf '%s namespaces="%s" %s\n' owner "$namespace" "$(constant "$key")" > "$work/allowed_signers"
ssh-keygen -Y verify -f "$work/allowed_signers" -I owner -n "$namespace" -s "$statement.sig" < "$statement"

# 5. Into the clone.
mkdir -p "$root/packaging/update"
cp "$statement" "$root/packaging/update/ci-key.json"
cp "$statement.sig" "$root/packaging/update/ci-key.json.sig"
rm -rf "$work"
echo "wrote packaging/update/ci-key.json and ci-key.json.sig (serial $serial)."
echo "Next: hand both files to Home, which commits them with CI_KEY_SERIAL_FLOOR = $serial in keys.rs."
