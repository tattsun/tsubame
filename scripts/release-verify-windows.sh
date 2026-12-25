#!/bin/bash
# The signed Windows files of a release, as the updaters read them:
# release.yml's windows-verify job, on Windows, holding nothing.
#
#     scripts/release-verify-windows.sh <signed dir> <tsubame-update.exe> <installed version>
#
# <installed version>: the release published last (or the oldest version
# a release updates, if there is none). The environment: MODE (rehearsal,
# trial or release), VERSION. In a rehearsal the stand-in keys' public
# halves are in ./stand-in.
#
# The release's own updater (from the package windows.yml tested) checks
# the files offline as the updater of that version would (`tsubame-update
# verify-release`): the manifest, the statement and the MSI. A trial's or a
# rehearsal's manifest is a trial's ("product": "tsubame-trial"): the
# updater must refuse to read it as a release's, and a trial's is verified
# with `verify-release --trial`. In a rehearsal the updater cannot verify,
# since it trusts only the project's keys: ssh-keygen checks the stand-in
# signatures instead. A manifest left to be signed by hand is read, not
# verified.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 3 ] || { echo "usage: $0 <signed dir> <tsubame-update.exe> <installed version>" >&2; exit 2; }
signed=$1 updater=$2 installed=$3
: "${MODE:?}" "${VERSION:?}"
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
manifest=tsubame-update-2.json
statement=tsubame-update-key.json
msi="tsubame-$VERSION-x64.msi"

(cd "$signed" && sha256sum -c SHA256SUMS)
trial=()
if [ "$MODE" = release ]; then
    "$updater" read-manifest "$signed/$manifest"
else
    # A trial's or a rehearsal's manifest: the updater must refuse it, as
    # every updater does, so that it is useless in a release.
    if "$updater" read-manifest "$signed/$manifest" > "$RUNNER_TEMP/read.txt" 2>&1; then
        fail "the updater read a $MODE's manifest: updaters would install from it"
    fi
    grep -q "product" "$RUNNER_TEMP/read.txt" || fail "the updater refused the $MODE's manifest, but not for its product: $(cat "$RUNNER_TEMP/read.txt")"
    echo "the updater refuses this $MODE's manifest: $(cat "$RUNNER_TEMP/read.txt")"
    trial=(--trial)
fi

if [ "$MODE" = rehearsal ]; then
    printf 'owner namespaces="tsubame-update-key" %s\n' "$(cat stand-in/owner.pub)" > stand-in/owner-signers
    ssh-keygen -Y verify -f stand-in/owner-signers -I owner -n tsubame-update-key \
        -s "$signed/$statement.sig" < "$signed/$statement"
    printf 'ci namespaces="tsubame-update" %s\n' "$(cat stand-in/ci.pub)" > stand-in/ci-signers
    ssh-keygen -Y verify -f stand-in/ci-signers -I ci -n tsubame-update -s "$signed/$manifest.sig" < "$signed/$manifest"
    message="A rehearsal: the manifest and the statement are signed by stand-in keys, which ssh-keygen verified. The updater trusts only the project's keys, so it took no part."
    echo "$message"
    printf '### The signed files\n\n%s\n' "$message" >> "$summary"
    exit 0
fi

if [ ! -f "$signed/$manifest.sig" ]; then
    message="The manifest is left to be signed by hand (scripts/sign-update-manifest.ps1): read, not verified."
    echo "$message"
    printf '### The signed files\n\n%s\n' "$message" >> "$summary"
    exit 0
fi

# What verify-release reads: the manifest and its signature, the statement,
# the MSI.
check="$RUNNER_TEMP/verify-release"
rm -rf "$check"
mkdir -p "$check"
cp "$signed/$manifest" "$signed/$manifest.sig" "$signed/$msi" "$check/"
[ ! -f "$signed/$statement" ] || cp "$signed/$statement" "$signed/$statement.sig" "$check/"
"$updater" verify-release "$(cygpath -w "$check")" "$installed" "${trial[@]}" | tee "$RUNNER_TEMP/verified.txt"
{
    echo "### The signed files, as the updater of $installed reads them"
    echo '```'
    cat "$RUNNER_TEMP/verified.txt"
    echo '```'
} >> "$summary"
