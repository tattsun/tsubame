#!/bin/bash
# The macOS update manifest, tsubame-update-macos.json, written for the
# signed and notarized installer package and signed with the CI key: run
# by release.yml's `macos-manifest` job once `macos-sign` has signed,
# notarized and stapled the package (scripts/release-sign-macos.sh), and
# by `macos-manifest-standin` in a rehearsal with keys made in that job
# (docs/updater.md, "macOS"; docs/release-ci.md, "macOS"). Only then are
# the package's size and SHA-256 known: notarizing and stapling change it.
# The job that runs it has the CI key and no Apple credential. It builds
# nothing and runs no program that was built: Python and OpenSSH on the
# files, on macOS or Linux.
#
#     scripts/release-sign-macos-manifest.sh --version <a.b.c> --mode <mode>
#                                            --signed <dir> --out <dir> [--stand-in <dir>]
#
#     --mode <mode>      on-main's: rehearsal, trial or release. Anything but
#                        a release writes a trial's manifest ("product":
#                        "tsubame-trial"), which every updater refuses
#     --signed <dir>     macos-sign's artifact: the signed packages and their
#                        SHA256SUMS, both left as they are
#     --out <dir>        made here: the manifest and its signature, alone
#     --stand-in <dir>   a rehearsal: the main key is <dir>/owner.pub and the
#                        statement <dir>/ci-key.json, not keys.rs and
#                        packaging/update
#
# It writes `sums` (the SHA256SUMS lines of the manifest and its signature,
# joined with ";") to GITHUB_OUTPUT, if that is set. With owner-signs the
# job does not run: the macOS updaters then offer nothing from the release.
#
# The environment: SUMS, the SHA256SUMS lines of what macos-sign signed,
# joined with ";", from that job itself and not from its artifact
# (scripts/release-wait-macos-signed.sh); UPDATE_CI_KEY, the CI key's
# private half, which goes into an ssh-agent started here and never onto
# the disk; MINIMUM_VERSION from the workflow.
#
# In order: the packages are the ones macos-sign signed, by SUMS; the
# statement is verified against the project's keys (namespace
# tsubame-update-key) and read; the manifest is written for the package
# (scripts/release-manifest.py --platform macos); the CI key's fingerprint
# must be the one the statement names, and its signature, in the macOS
# manifest's own namespace tsubame-update-macos, is verified with that key.
# The statement itself is not added: the release has it from its Windows
# part (scripts/release-sign-windows.sh), from the same commit.

set -euo pipefail

version= mode= signed= out= stand_in=
usage() { echo "usage: $0 --version <a.b.c> --mode <rehearsal|trial|release> --signed <dir> --out <dir> [--stand-in <dir>]" >&2; exit 2; }
fail() { echo "::error::$*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    case "$1" in
        --version) [ $# -ge 2 ] || usage; version=$2; shift ;;
        --mode) [ $# -ge 2 ] || usage; mode=$2; shift ;;
        --signed) [ $# -ge 2 ] || usage; signed=$2; shift ;;
        --out) [ $# -ge 2 ] || usage; out=$2; shift ;;
        --stand-in) [ $# -ge 2 ] || usage; stand_in=$2; shift ;;
        *) usage ;;
    esac
    shift
done
[ -n "$version" ] && [ -n "$signed" ] && [ -n "$out" ] || usage
case "$mode" in rehearsal | trial | release) ;; *) usage ;; esac
[ -z "$stand_in" ] || [ "$mode" = rehearsal ] || fail "stand-in keys are for a rehearsal only"
[ "$mode" != rehearsal ] || [ -n "$stand_in" ] || fail "a rehearsal signs with stand-in keys only"
trial=()
[ "$mode" = release ] || trial=(--trial)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$version is not a version"
: "${MINIMUM_VERSION:?}" "${SUMS:?}"
root=$(cd "$(dirname "$0")/.." && pwd)
keys_rs="$root/crates/tsubame-update/src/keys.rs"
package="tsubame-$version-macos-arm64.pkg"
manifest=tsubame-update-macos.json
namespace=tsubame-update-macos
work=$(mktemp -d)
agent_pid=
cleanup() {
    if [ -n "$agent_pid" ]; then SSH_AGENT_PID=$agent_pid ssh-agent -k > /dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT

# 0. The package release-sign-macos.sh signed, notarized and listed: the
# list beside it is the one macos-sign gave, and so are the files.
[ -f "$signed/SHA256SUMS" ] || fail "$signed has no SHA256SUMS"
[ -f "$signed/$package" ] || fail "$signed has no $package"
for name in "$manifest" "$manifest.sig"; do
    [ ! -e "$signed/$name" ] || fail "$signed has $name"
done
printf '%s' "$SUMS" | tr ';' '\n' > "$work/signed-sums"
cmp "$work/signed-sums" "$signed/SHA256SUMS" || fail "$signed is not what macos-sign signed: its SHA256SUMS is another"
grep -qE "^[0-9a-f]{64}  $package\$" "$signed/SHA256SUMS" || fail "SHA256SUMS does not list $package"
(cd "$signed" && shasum -a 256 -c SHA256SUMS > /dev/null) || fail "$signed does not hold the files its SHA256SUMS lists"
echo "$package is the one macos-sign signed"
[ ! -e "$out" ] || fail "$out is there already"
mkdir -p "$out"

# The project's keys, as allowed signers for a namespace ($1).
owner_signers() {
    if [ -n "$stand_in" ]; then
        printf 'owner namespaces="%s" %s\n' "$1" "$(cat "$stand_in/owner.pub")"
        return
    fi
    for constant in SIGNING SPARE; do
        line=$(sed -n "s/^pub const $constant: &str = \"\\([^\"]*\\)\";\$/\\1/p" "$keys_rs")
        [ -n "$line" ] || fail "no $constant in keys.rs"
        printf 'owner namespaces="%s" %s\n' "$1" "$line"
    done
}

# 1. The statement naming the CI key, verified before it is read.
if [ -n "$stand_in" ]; then statement="$stand_in/ci-key.json"; else statement="$root/packaging/update/ci-key.json"; fi
[ -f "$statement" ] || fail "no statement naming a CI key ($statement): the CI key cannot sign"
owner_signers tsubame-update-key > "$work/owner-statement"
ssh-keygen -Y verify -f "$work/owner-statement" -I owner -n tsubame-update-key \
    -s "$statement.sig" < "$statement" > /dev/null ||
    fail "the statement $(basename "$statement") is not signed by one of the project's keys"
serial=$(sed -n 's/^  "serial": \([0-9][0-9]*\),$/\1/p' "$statement")
named=$(sed -n 's/^  "key": "\(.*\)",$/\1/p' "$statement")
[ -n "$serial" ] || fail "the statement has no serial"
[ -n "$named" ] || fail "the statement, serial $serial, names no CI key, so the CI key cannot sign"
echo "the statement, serial $serial, names the CI key $named"

# 2. The manifest, for the package as it is released.
python3 -I -B "$root/scripts/release-manifest.py" --version "$version" --minimum-version "$MINIMUM_VERSION" \
    --authenticode off --platform macos ${trial[@]+"${trial[@]}"} \
    --output "$out/$manifest" "$signed/$package"
[ "$mode" = release ] || echo "a $mode: the manifest is a trial's (\"product\": \"tsubame-trial\"), which every updater refuses"

# 3. Its signature with the CI key, in the macOS manifest's namespace.
[ -n "${UPDATE_CI_KEY:-}" ] || fail "UPDATE_CI_KEY is empty"
eval "$(ssh-agent -s)" > /dev/null
agent_pid=$SSH_AGENT_PID
printf '%s\n' "$UPDATE_CI_KEY" | ssh-add -q - 2> /dev/null || fail "UPDATE_CI_KEY is not a private key ssh-add reads"
unset UPDATE_CI_KEY
ssh-add -L > "$work/ci.pub"
[ "$(wc -l < "$work/ci.pub" | tr -d ' ')" -eq 1 ] || fail "the agent holds more than the CI key"
listed=$(ssh-keygen -l -E sha256 -f "$work/ci.pub")
bits=$(echo "$listed" | awk '{ print $1 }')
fingerprint=$(echo "$listed" | awk '{ print $2 }')
case "$listed" in *"(RSA)") ;; *) fail "the CI key is not an RSA key" ;; esac
[ "$bits" = 4096 ] || fail "the CI key has $bits bits, not 4096"
[ "$fingerprint" = "$named" ] ||
    fail "the CI key is $fingerprint, the statement names $named: replace UPDATE_CI_KEY or sign a new statement"
ssh-keygen -q -Y sign -n "$namespace" -f "$work/ci.pub" "$out/$manifest"
printf 'ci namespaces="%s" %s\n' "$namespace" "$(cat "$work/ci.pub")" > "$work/ci-signers"
ssh-keygen -Y verify -f "$work/ci-signers" -I ci -n "$namespace" -s "$out/$manifest.sig" < "$out/$manifest" > /dev/null ||
    fail "the manifest's signature does not verify"
# A Windows manifest's namespace must not take it.
printf 'ci namespaces="tsubame-update" %s\n' "$(cat "$work/ci.pub")" > "$work/ci-windows"
if ssh-keygen -Y verify -f "$work/ci-windows" -I ci -n tsubame-update -s "$out/$manifest.sig" \
    < "$out/$manifest" > /dev/null 2>&1; then
    fail "the macOS manifest's signature verifies as a Windows manifest's"
fi
SSH_AGENT_PID=$agent_pid ssh-agent -k > /dev/null
agent_pid=
echo "the macOS manifest is signed by the CI key $fingerprint (statement $serial), namespace $namespace"

# 4. Their SHA256SUMS lines, for the jobs after this one
# (scripts/release-attach-macos.sh lists every file it adds).
(cd "$out" && shasum -a 256 "$manifest" "$manifest.sig") > "$work/sums"
cat "$work/sums"
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "sums=$(tr '\n' ';' < "$work/sums")" >> "$GITHUB_OUTPUT"
fi
