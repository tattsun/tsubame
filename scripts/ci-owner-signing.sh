#!/bin/bash
# The scripts that sign the update manifest by hand,
# scripts/sign-update-manifest.ps1 and .sh (docs/release.md, "Owner-signed
# releases"), end to end against a stand-in for gh
# (scripts/ci-gh-stand-in.py), with keys made here and thrown away. Run by
# CI's Windows job. `powershell` and `pwsh` are for CI only: they empty
# Windows' own SSH agent (`ssh-add -D`), your keys in it too. `sh` starts an
# agent of its own.
#
#     scripts/ci-owner-signing.sh <new directory> <signer>...
#
#     sh          sign-update-manifest.sh, through an ssh-agent started here
#     powershell  the .ps1 in Windows PowerShell through Windows' own agent
#                 (Windows only)
#     pwsh        the .ps1 in PowerShell 7, the same way (Windows only)
#
# The drafts are made by release-sign-windows.sh, as windows-sign makes
# them to be signed by hand. Each signer refuses
#   - files made by a run on another branch;
#   - a draft whose manifest or installer was changed after that run;
#   - a manifest no newer than the one of the release published last;
#   - a trial's manifest;
#   - a draft that is signed already;
# and signs, with the signing key, a draft made by a run on main, with a
# release published before it and as the first release. It adds the
# signature to the draft and changes nothing else.

set -euo pipefail

[ $# -ge 2 ] || { echo "usage: $0 <new directory> sh|powershell|pwsh..." >&2; exit 2; }
work=$1; shift
signers=("$@")
source=$(cd "$(dirname "$0")/.." && pwd)
mkdir "$work"
work=$(cd "$work" && pwd)
fail() { echo "::error::$*" >&2; exit 1; }

windows=
command -v cygpath > /dev/null && windows=1
native() { if [ -n "$windows" ]; then cygpath -w "$1"; else printf '%s\n' "$1"; fi; }

# The stand-in gh, first on PATH: for the shell scripts a script named gh
# (and python3, which Windows' Python lacks), for PowerShell gh.cmd in a
# directory of its own (an extensionless gh is no command there).
original_path=$PATH
mkdir "$work/bin" "$work/bin-windows" "$work/gh"
if [ -n "$windows" ]; then python=$(command -v python); else python=$(command -v python3); fi
stand_in=$(native "$source/scripts/ci-gh-stand-in.py")
printf '#!/bin/sh\nexec "%s" -I -B "%s" "$@"\n' "$python" "$stand_in" > "$work/bin/gh"
chmod +x "$work/bin/gh"
if [ -n "$windows" ]; then
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$python" > "$work/bin/python3"
    chmod +x "$work/bin/python3"
    printf '@"%s" -I -B "%s" %%*\r\n' "$(cygpath -w "$python")" "$stand_in" > "$work/bin-windows/gh.cmd"
fi
export PATH="$work/bin:$original_path"
export GH_STAND_IN
GH_STAND_IN=$(native "$work/gh")
[ "$(command -v gh)" = "$work/bin/gh" ] || fail "gh is $(command -v gh), not the stand-in"

# The clone: the files the scripts read, with the project's keys made here.
clone=$work/clone
mkdir -p "$clone/scripts" "$clone/crates/tsubame-update/src" "$clone/.github/workflows"
cp "$source/.gitattributes" "$clone/"
cp "$source"/scripts/{sign-update-manifest.ps1,sign-update-manifest.sh,release-sign-windows.sh,release-manifest.py} "$clone/scripts/"
cp "$source/.github/workflows/release.yml" "$clone/.github/workflows/"
cp "$source/crates/tsubame-update/src/lib.rs" "$clone/crates/tsubame-update/src/"
for key in signing spare; do ssh-keygen -q -t rsa -b 4096 -N "" -C test -f "$work/$key"; done
fingerprint() { ssh-keygen -l -E sha256 -f "$work/$1.pub" | awk '{ print $2 }'; }
line() { awk '{ print $1 " " $2 " tsubame-update" }' "$work/$1.pub"; }
{
    echo "pub const SIGNING: &str = \"$(line signing)\";"
    echo "pub const SIGNING_FINGERPRINT: &str = \"$(fingerprint signing)\";"
    echo "pub const SPARE: &str = \"$(line spare)\";"
    echo "pub const SPARE_FINGERPRINT: &str = \"$(fingerprint spare)\";"
} > "$clone/crates/tsubame-update/src/keys.rs"
git() { command git -C "$clone" -c user.name=ci -c user.email=ci@example.invalid -c advice.detachedHead=false "$@"; }
git init -q
git add -A
git commit -qm keys
git tag v0.9.7
git commit -q --allow-empty -m v0.9.8
git tag v0.9.8
git commit -q --allow-empty -m v0.9.9
git tag v0.9.9
minimum=$(sed -n -E 's/^  MINIMUM_VERSION: "([0-9.]+)"$/\1/p' "$clone/.github/workflows/release.yml")
signing=$(sed -n -E 's/^  SIGNING: "([a-z0-9-]+)"$/\1/p' "$clone/.github/workflows/release.yml")
[ -n "$minimum" ] && [ -n "$signing" ] || fail "release.yml has no MINIMUM_VERSION or SIGNING"
publisher=
authenticode=off
[ "$signing" = off ] || { publisher="Test Publisher"; authenticode=on; }
export MINIMUM_VERSION=$minimum SIGNING=$signing PUBLISHER=$publisher
unset GITHUB_OUTPUT

# v0.9.8 as it was published, and the same with a manifest made after the
# draft's: $1 where, $2 the manifest's sequence number.
date -u +%Y-%m-%dT%H:%M:%SZ > "$work/gh/created"
mkdir -p "$work/releases" "$work/built"
published() {
    local release=$work/releases/$1
    mkdir "$release"
    head -c 4096 /dev/urandom > "$release/tsubame-0.9.8-x64.msi"
    python3 -I "$clone/scripts/release-manifest.py" --version 0.9.8 --minimum-version "$minimum" \
        --authenticode "$authenticode" --publisher "$publisher" --sequence "$2" \
        --output "$(native "$release/tsubame-update-2.json")" "$(native "$release/tsubame-0.9.8-x64.msi")" > /dev/null
    ssh-keygen -q -Y sign -n tsubame-update -f "$work/signing" "$release/tsubame-update-2.json"
}
published v0.9.8 $(($(date +%s) - 100))
published newer $(($(date +%s) + 86400))

# The stand-in's state: $1 the release published last (or "none"); $2
# the ref of the run that made the files of the release $3, attested from
# its tag's commit; then the releases, each <tag> or <tag>=<made as>, a
# copy of $work/releases/<made as> (with .draft: a draft).
state() {
    rm -rf "$work/gh/releases" "$work/gh/latest" "$work/gh/attestations" "$work/gh/calls"
    mkdir "$work/gh/releases"
    touch "$work/gh/attestations"
    local latest=$1 ref=$2 tag=$3 item commit file
    shift 3
    for item in "$@"; do
        cp -R "$work/releases/${item#*=}" "$work/gh/releases/${item%%=*}"
        [ ! -e "$work/releases/${item#*=}.draft" ] || touch "$work/gh/releases/${item%%=*}.draft"
    done
    [ "$latest" = none ] || echo "$latest" > "$work/gh/latest"
    commit=$(git rev-parse "refs/tags/$tag^{commit}")
    for file in "$work/gh/releases/$tag"/*.msi "$work/gh/releases/$tag"/tsubame-update*.json; do
        [ ! -f "$file" ] || echo "$(sha256sum "$file" | awk '{ print $1 }') $ref $commit" >> "$work/gh/attestations"
    done
}

# A draft as windows-sign leaves it to be signed by hand, in
# $work/releases/$3: $1 the version, $2 the mode, at its tag's commit.
draft() {
    local version=$1 mode=$2 name=$3
    git checkout -q "v$version"
    head -c 8192 /dev/urandom > "$work/built/tsubame-$version-x64.msi"
    echo '{}' > "$work/built/tsubame-$version-x64.cdx.json"
    "$clone/scripts/release-sign-windows.sh" --version "$version" --mode "$mode" --ci-signs false \
        --built "$work/built" --out "$work/releases/$name" > "$work/$name.txt" ||
        { cat "$work/$name.txt"; fail "release-sign-windows.sh failed for $name"; }
    touch "$work/releases/$name.draft"
    rm "$work/built"/*
}
draft 0.9.7 release v0.9.7
draft 0.9.9 release v0.9.9
draft 0.9.9 trial trial
for name in v0.9.7 v0.9.9 trial; do
    [ ! -e "$work/releases/$name/tsubame-update-2.json.sig" ] || fail "the draft $name is signed"
done
echo "ok: the drafts, as release-sign-windows.sh makes them to be signed by hand (the first release, a later one, a trial)"

# The signing key in the agents.
agent=
cleanup() {
    [ -z "$agent" ] || ssh-agent -k > /dev/null 2>&1 || true
    if [ -n "$windows" ]; then
        "$SYSTEMROOT/System32/OpenSSH/ssh-add.exe" -D > /dev/null 2>&1 || true
    fi
}
trap cleanup EXIT
if [ -n "$windows" ]; then
    # Windows' ssh-add wants a key file only this user can read.
    cat > "$work/agent.ps1" <<'EOF'
param([string]$Key)
$ErrorActionPreference = 'Continue'
Set-Service ssh-agent -StartupType Manual
Start-Service ssh-agent
icacls $Key /inheritance:r /grant:r "$($env:USERNAME):(R)" | Out-Null
& "$env:SystemRoot\System32\OpenSSH\ssh-add.exe" -D 2>&1 | Out-Null
& "$env:SystemRoot\System32\OpenSSH\ssh-add.exe" $Key
if ($LASTEXITCODE -ne 0) { exit 1 }
EOF
    cp "$work/signing" "$work/signing-windows"
    powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$work/agent.ps1")" -Key "$(cygpath -w "$work/signing-windows")"
fi
for signer in "${signers[@]}"; do
    if [ "$signer" = sh ] && [ -z "$agent" ]; then
        eval "$(ssh-agent -s)" > /dev/null
        agent=1
        ssh-add -q "$work/signing"
    fi
done

# The signer $1 on the draft $2, at its tag's commit: its output in
# $work/out.txt, its exit code returned.
sign() {
    local signer=$1 tag=$2 code=0
    git checkout -q "$tag"
    case "$signer" in
        sh)
            sh "$clone/scripts/sign-update-manifest.sh" "$tag" > "$work/out.txt" 2>&1 || code=$? ;;
        powershell | pwsh)
            env -u SSH_AUTH_SOCK -u SSH_AGENT_PID PATH="$work/bin-windows:$original_path" \
                "$signer" -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$clone/scripts/sign-update-manifest.ps1")" -Tag "$tag" \
                > "$work/out.txt" 2>&1 || code=$? ;;
    esac
    tr -d '\r' < "$work/out.txt" > "$work/out.tmp" && mv "$work/out.tmp" "$work/out.txt"
    return "$code"
}
# The signer $1 must refuse the draft $2 ($3 says what it is), saying $4.
refused() {
    if sign "$1" "$2"; then cat "$work/out.txt"; fail "$1: $3 was signed"; fi
    grep -qF -- "$4" "$work/out.txt" || { cat "$work/out.txt"; fail "$1: $3 was refused for another reason"; }
    echo "ok: $1 refuses $3 ($(grep -F -- "$4" "$work/out.txt" | head -1))"
}
# The signer $1 must sign the draft $2: the signing key's signature of the
# manifest is new in it, and everything else as it was.
signs() {
    local signed=$work/gh/releases/$2 name
    sign "$1" "$2" || { cat "$work/out.txt"; fail "$1: the draft $2 was not signed"; }
    printf 'owner namespaces="tsubame-update" %s\n' "$(cat "$work/signing.pub")" > "$work/allowed"
    ssh-keygen -Y verify -f "$work/allowed" -I owner -n tsubame-update \
        -s "$signed/tsubame-update-2.json.sig" < "$signed/tsubame-update-2.json" > /dev/null ||
        fail "$1: tsubame-update-2.json.sig is not the signing key's signature of the manifest"
    [ "$(ls "$signed" | sort)" = "$({ ls "$work/releases/$2"; echo tsubame-update-2.json.sig; } | sort)" ] ||
        fail "$1: the draft gained other files than tsubame-update-2.json.sig: $(ls "$signed")"
    for name in $(ls "$work/releases/$2"); do
        cmp -s "$signed/$name" "$work/releases/$2/$name" || fail "$1: the draft's $name changed"
    done
}

for signer in "${signers[@]}"; do
    echo "== $signer"
    case "$signer" in
        sh) ;;
        powershell | pwsh)
            [ -n "$windows" ] || fail "$signer runs on Windows only"
            found=$(PATH="$work/bin-windows:$original_path" "$signer" -NoProfile -Command '(Get-Command gh).Source' | tr -d '\r')
            [ "${found,,}" = "$(cygpath -w "$work/bin-windows/gh.cmd" | tr 'A-Z' 'a-z')" ] ||
                fail "$signer finds gh at $found, not the stand-in" ;;
        *) fail "no signer $signer" ;;
    esac
    drafted=$work/gh/releases/v0.9.9

    state v0.9.8 refs/heads/other v0.9.9 v0.9.8 v0.9.9
    refused "$signer" v0.9.9 "provenance of a run on another branch" "was not made by the release workflow"

    state v0.9.8 refs/heads/main v0.9.9 v0.9.8 v0.9.9
    printf ' ' >> "$drafted/tsubame-update-2.json"
    refused "$signer" v0.9.9 "a manifest changed after the run" "tsubame-update-2.json was not made by the release workflow"

    state v0.9.8 refs/heads/main v0.9.9 v0.9.8 v0.9.9
    printf 'changed' | dd of="$drafted/tsubame-0.9.9-x64.msi" conv=notrunc 2> /dev/null
    refused "$signer" v0.9.9 "an installer changed after the run" "tsubame-0.9.9-x64.msi has SHA-256"

    state v0.9.8 refs/heads/main v0.9.9 v0.9.8=newer v0.9.9
    refused "$signer" v0.9.9 "a manifest older than the published one" "is not above the published manifest's"

    state v0.9.8 refs/heads/main v0.9.9 v0.9.8 v0.9.9=trial
    refused "$signer" v0.9.9 "a trial's manifest" "not a tsubame manifest"

    state v0.9.8 refs/heads/main v0.9.9 v0.9.8 v0.9.9
    signs "$signer" v0.9.9
    grep -q "above the published manifest's" "$work/out.txt" || fail "$signer: no word of the published manifest"
    echo "ok: $signer signs the draft after a published release"
    refused "$signer" v0.9.9 "a draft signed already" "has a signature already"

    state none refs/heads/main v0.9.7 v0.9.7
    signs "$signer" v0.9.7
    echo "ok: $signer signs the first release"
done
echo "every case passed: ${signers[*]}"
