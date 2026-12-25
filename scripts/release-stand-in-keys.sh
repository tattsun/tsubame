#!/bin/bash
# Stand-in keys for a rehearsal of release.yml (docs/release-ci.md): a main
# key (named owner here) and a CI key, RSA 4096 as the real ones, and a
# statement by the first naming the second, as scripts/sign-ci-key.sh writes
# it, with the lowest serial an updater built here accepts
# (CI_KEY_SERIAL_FLOOR in keys.rs). Made in the job that uses them and
# thrown away with its runner; nothing real is signed with them, and no
# released updater trusts them.
#
#     scripts/release-stand-in-keys.sh <private dir> <public dir>
#
# <private dir> (new): owner, ci (the private halves). <public dir> (new):
# owner.pub, ci.pub, ci-key.json and ci-key.json.sig.

set -euo pipefail
[ $# -eq 2 ] || { echo "usage: $0 <private dir> <public dir>" >&2; exit 2; }
private=$1 public=$2
keys_rs=$(cd "$(dirname "$0")/.." && pwd)/crates/tsubame-update/src/keys.rs
serial=$(sed -n 's/^pub const CI_KEY_SERIAL_FLOOR: u64 = \([0-9][0-9]*\);$/\1/p' "$keys_rs")
[ -n "$serial" ] || { echo "$0: keys.rs has no CI_KEY_SERIAL_FLOOR" >&2; exit 1; }
mkdir -p "$private" "$public"
chmod 700 "$private"
for key in owner ci; do
    ssh-keygen -q -t rsa -b 4096 -N "" -C "stand-in $key" -f "$private/$key"
    awk '{ print $1 " " $2 }' "$private/$key.pub" > "$public/$key.pub"
done
fingerprint=$(ssh-keygen -l -E sha256 -f "$private/ci.pub" | awk '{ print $2 }')
printf '{\n  "format": 1,\n  "product": "tsubame",\n  "purpose": "update-ci-key",\n  "serial": %s,\n  "key": "%s",\n  "made": %s\n}\n' \
    "$serial" "$fingerprint" "$(date -u +%s)" > "$public/ci-key.json"
ssh-keygen -q -Y sign -n tsubame-update-key -f "$private/owner" "$public/ci-key.json"
echo "stand-in main key $(ssh-keygen -l -E sha256 -f "$private/owner.pub" | awk '{ print $2 }'), CI key $fingerprint"
