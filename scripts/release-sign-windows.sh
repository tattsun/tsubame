#!/bin/bash
# The update manifest of a Windows release, signed with the CI key: run by
# release.yml's `windows-sign` job after the owner's approval, and by
# `windows-sign-standin` in a rehearsal with keys made in that job
# (docs/release-ci.md, "Windows"). It builds nothing and runs no program
# that was built: Python and OpenSSH on the downloaded files.
#
#     scripts/release-sign-windows.sh --version <a.b.c> --mode <mode> --ci-signs <true|false>
#                                     --built <dir> --out <dir> [--stand-in <dir>]
#
#     --mode <mode>      on-main's: rehearsal, trial or release. Anything but
#                        a release writes a trial's manifest ("product":
#                        "tsubame-trial"), which every updater refuses, so
#                        that it is useless in a release (docs/updater.md)
#     --ci-signs         on-main's: false leaves the manifest unsigned, for
#                        the owner (scripts/sign-update-manifest.ps1)
#     --built <dir>      the files windows-package made (the MSI, the SBOM),
#                        their SHA-256 and provenance checked already
#     --out <dir>        where the release's Windows files go (new, empty)
#     --stand-in <dir>   a rehearsal: the owner's key is <dir>/owner.pub and
#                        the statement <dir>/ci-key.json, not keys.rs and
#                        packaging/update; no bridge release is fetched
#
# It writes `manifest-sha256` and `msi-sha256` to GITHUB_OUTPUT, if that is
# set.
#
# The environment: UPDATE_CI_KEY, the CI key's private half (unless
# --owner-signs), which goes into an ssh-agent started here and never onto
# the disk; MINIMUM_VERSION and SIGNING from the workflow; PUBLISHER, the
# publisher's name when signing is on; AUTHENTICODE_DIR, with signing on,
# the folder that holds the MSI as SignPath signed it, which takes the
# unsigned one's place and is what the manifest names (windows-verify
# checks its signatures, on Windows); GH_TOKEN for the bridge release.
#
# In order: the statement is verified against the owner's keys (namespace
# tsubame-update-key) and read; the manifest is written for the MSI
# (scripts/release-manifest.py) under its name tsubame-update-2.json; the
# CI key's fingerprint must be the one the statement names, and its
# signature (namespace tsubame-update) is verified with that key; the
# manifest of the updaters before the bridge, tsubame-update.json, is the
# bridge release's, checked against packaging/update/bridge.txt and the
# owner's keys, or before there is one the same bytes as the new
# manifest, left for the owner; then the statement and SHA256SUMS.

set -euo pipefail

version= mode= ci_signs= built= out= owner_signs= stand_in=
usage() { echo "usage: $0 --version <a.b.c> --mode <rehearsal|trial|release> --ci-signs <true|false> --built <dir> --out <dir> [--stand-in <dir>]" >&2; exit 2; }
fail() { echo "::error::$*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    case "$1" in
        --version) [ $# -ge 2 ] || usage; version=$2; shift ;;
        --mode) [ $# -ge 2 ] || usage; mode=$2; shift ;;
        --ci-signs) [ $# -ge 2 ] || usage; ci_signs=$2; shift ;;
        --built) [ $# -ge 2 ] || usage; built=$2; shift ;;
        --out) [ $# -ge 2 ] || usage; out=$2; shift ;;
        --stand-in) [ $# -ge 2 ] || usage; stand_in=$2; shift ;;
        *) usage ;;
    esac
    shift
done
[ -n "$version" ] && [ -n "$built" ] && [ -n "$out" ] || usage
case "$mode" in rehearsal | trial | release) ;; *) usage ;; esac
case "$ci_signs" in true) ;; false) owner_signs=1 ;; *) usage ;; esac
[ -z "$stand_in" ] || [ "$mode" = rehearsal ] || fail "stand-in keys are for a rehearsal only"
[ "$mode" != rehearsal ] || [ -n "$stand_in" ] || fail "a rehearsal signs with stand-in keys only"
trial=()
[ "$mode" = release ] || trial=(--trial)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$version is not a version"
: "${MINIMUM_VERSION:?}" "${SIGNING:?}"
root=$(cd "$(dirname "$0")/.." && pwd)
keys_rs="$root/crates/tsubame-update/src/keys.rs"
msi="tsubame-$version-x64.msi"
sbom="tsubame-$version-x64.cdx.json"
manifest=tsubame-update-2.json
bridge=tsubame-update.json
statement_name=tsubame-update-key.json
work=$(mktemp -d)
agent_pid=
cleanup() {
    if [ -n "$agent_pid" ]; then SSH_AGENT_PID=$agent_pid ssh-agent -k > /dev/null || true; fi
    rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$out"
[ -z "$(ls -A "$out")" ] || fail "$out is not empty"
for name in "$msi" "$sbom"; do
    [ -f "$built/$name" ] || fail "$built has no $name"
    cp "$built/$name" "$out/"
done
# Authenticode: the MSI SignPath signed, which must be another file than
# the unsigned one (a signature was added), with nothing else beside it.
authenticode_dir=${AUTHENTICODE_DIR:-}
if [ "$SIGNING" = off ]; then
    [ -z "$authenticode_dir" ] || fail "AUTHENTICODE_DIR with SIGNING off"
elif [ "$mode" = rehearsal ]; then
    # SignPath signs for the release environment only.
    [ -z "$authenticode_dir" ] || fail "AUTHENTICODE_DIR in a rehearsal"
    echo "a rehearsal: the MSI is not signed with Authenticode (SignPath signs in trials and releases)"
else
    [ -n "$authenticode_dir" ] || fail "SIGNING is $SIGNING: the MSI signed with Authenticode is needed (AUTHENTICODE_DIR)"
    [ -d "$authenticode_dir" ] || fail "$authenticode_dir is not a folder"
    [ "$(ls -A "$authenticode_dir")" = "$msi" ] || fail "$authenticode_dir holds other files than $msi: $(ls -A "$authenticode_dir" | tr '\n' ' ')"
    ! cmp -s "$built/$msi" "$authenticode_dir/$msi" || fail "the MSI from SignPath is the unsigned one"
    cp "$authenticode_dir/$msi" "$out/$msi"
    echo "the MSI, signed with Authenticode: $(sha256sum "$out/$msi" | cut -d' ' -f1)"
fi

# The owner's keys, as allowed signers for a namespace ($1).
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
named= serial=
if [ -f "$statement" ]; then
    owner_signers tsubame-update-key > "$work/owner-statement"
    ssh-keygen -Y verify -f "$work/owner-statement" -I owner -n tsubame-update-key \
        -s "$statement.sig" < "$statement" > /dev/null ||
        fail "the statement $(basename "$statement") is not signed by the owner's key"
    serial=$(sed -n 's/^  "serial": \([0-9][0-9]*\),$/\1/p' "$statement")
    named=$(sed -n 's/^  "key": "\(.*\)",$/\1/p' "$statement")
    [ -n "$serial" ] || fail "the statement has no serial"
    cp "$statement" "$out/$statement_name"
    cp "$statement.sig" "$out/$statement_name.sig"
    if [ -n "$named" ]; then
        echo "the statement, serial $serial, names the CI key $named"
    else
        echo "the statement, serial $serial, names no CI key"
    fi
else
    echo "no statement naming a CI key in the repository"
fi

# 2. The manifest, for the MSI as it is released.
authenticode=on
[ "$SIGNING" = off ] && authenticode=off
python3 -I "$root/scripts/release-manifest.py" --version "$version" --minimum-version "$MINIMUM_VERSION" \
    --authenticode "$authenticode" --publisher "${PUBLISHER:-}" "${trial[@]}" \
    --output "$out/$manifest" "$out/$msi"
[ "$mode" = release ] || echo "a $mode: the manifest is a trial's (\"product\": \"tsubame-trial\"), which every updater refuses"

# 3. Its signature with the CI key, unless the owner signs.
signed=
if [ -n "$owner_signs" ]; then
    echo "the manifest is left unsigned: the owner signs it (scripts/sign-update-manifest.ps1)"
elif [ -z "$named" ]; then
    fail "no statement names a CI key, so the CI key cannot sign: the owner signs (owner-signs)"
else
    [ -n "${UPDATE_CI_KEY:-}" ] || fail "UPDATE_CI_KEY is empty"
    eval "$(ssh-agent -s)" > /dev/null
    agent_pid=$SSH_AGENT_PID
    printf '%s\n' "$UPDATE_CI_KEY" | ssh-add -q - 2> /dev/null || fail "UPDATE_CI_KEY is not a private key ssh-add reads"
    unset UPDATE_CI_KEY
    ssh-add -L > "$work/ci.pub"
    [ "$(wc -l < "$work/ci.pub")" -eq 1 ] || fail "the agent holds more than the CI key"
    listed=$(ssh-keygen -l -E sha256 -f "$work/ci.pub")
    bits=$(echo "$listed" | awk '{ print $1 }')
    fingerprint=$(echo "$listed" | awk '{ print $2 }')
    case "$listed" in *"(RSA)") ;; *) fail "the CI key is not an RSA key" ;; esac
    [ "$bits" = 4096 ] || fail "the CI key has $bits bits, not 4096"
    [ "$fingerprint" = "$named" ] ||
        fail "the CI key is $fingerprint, the statement names $named: replace UPDATE_CI_KEY or sign a new statement"
    ssh-keygen -q -Y sign -n tsubame-update -f "$work/ci.pub" "$out/$manifest"
    printf 'ci namespaces="tsubame-update" %s\n' "$(cat "$work/ci.pub")" > "$work/ci-signers"
    ssh-keygen -Y verify -f "$work/ci-signers" -I ci -n tsubame-update -s "$out/$manifest.sig" < "$out/$manifest" > /dev/null ||
        fail "the manifest's signature does not verify"
    SSH_AGENT_PID=$agent_pid ssh-agent -k > /dev/null
    agent_pid=
    signed=1
    echo "the manifest is signed by the CI key $fingerprint (statement $serial)"
fi

# 4. The manifest of the updaters before the bridge release.
pinned="$root/packaging/update/bridge.txt"
if [ -z "$stand_in" ] && [ -f "$pinned" ]; then
    tag=$(sed -n 's/^tag \(v[0-9.]*\)$/\1/p' "$pinned")
    [ -n "$tag" ] || fail "bridge.txt names no tag"
    gh release download "$tag" -R "${GITHUB_REPOSITORY:-tattsun/tsubame}" -D "$work/bridge" -p "$bridge" -p "$bridge.sig"
    for name in "$bridge" "$bridge.sig"; do
        want=$(sed -n "s/^sha256 \\([0-9a-f]\\{64\\}\\) $name\$/\\1/p" "$pinned")
        [ -n "$want" ] || fail "bridge.txt has no SHA-256 for $name"
        got=$(sha256sum "$work/bridge/$name" | awk '{ print $1 }')
        [ "$got" = "$want" ] || fail "$name of $tag has SHA-256 $got, bridge.txt $want"
    done
    owner_signers tsubame-update > "$work/owner-manifest"
    ssh-keygen -Y verify -f "$work/owner-manifest" -I owner -n tsubame-update \
        -s "$work/bridge/$bridge.sig" < "$work/bridge/$bridge" > /dev/null ||
        fail "$bridge of $tag is not signed by the owner's key"
    cp "$work/bridge/$bridge" "$work/bridge/$bridge.sig" "$out/"
    echo "$bridge: the bridge release's ($tag), as bridge.txt pins it"
else
    cp "$out/$manifest" "$out/$bridge"
    if [ -n "$signed" ] && [ -n "$stand_in" ]; then
        echo "$bridge: a copy of the new manifest (a rehearsal fetches no bridge release)"
    else
        echo "$bridge: the same bytes as $manifest, for the owner to sign (no bridge release yet)"
    fi
fi

# 5. SHA256SUMS: every file but the signatures, which verify themselves.
(
    cd "$out"
    files=("$msi" "$sbom" "$bridge" "$manifest")
    [ -f "$statement_name" ] && files+=("$statement_name")
    sha256sum -- "${files[@]}" > SHA256SUMS
    cat SHA256SUMS
)
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "manifest-sha256=$(sha256sum "$out/$manifest" | cut -d' ' -f1)" >> "$GITHUB_OUTPUT"
    echo "msi-sha256=$(sha256sum "$out/$msi" | cut -d' ' -f1)" >> "$GITHUB_OUTPUT"
fi
