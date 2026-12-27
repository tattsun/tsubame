#!/bin/bash
# CI, on a fresh macOS runner: the signed, notarized release package tried
# as a user would get it (release.yml's macos-try; docs/release-ci.md,
# "macOS"), holding no credential:
#
#   ci-try-release.sh <signed dir> <version> <Team ID> <evidence folder>
#
# 1. the package with a browser download's quarantine mark: stapled, and
#    accepted by Gatekeeper as notarized Developer ID, as is the
#    uninstaller package;
# 2. installed with macOS's installer, as root: the bundle in
#    /Library/Input Methods is signed by the team, accepted by Gatekeeper,
#    owned by root, and its agent runs the installed host, which answers
#    through its Mach service (the host and the input method, built for
#    the team, accept only each other's team signatures, so this is where
#    a release first runs);
# 3. typed through (ci-typing.sh with TSUBAME_INSTALLED=1), and again once
#    the package was installed over itself, as an update is, after which
#    the host has the inference program that launchd started for it, the
#    bundle's XPC service (the host and the service, too, accept only
#    each other's team signatures), and the host says that its own
#    sandbox refuses IP networking;
# 4. the installed updater (docs/updater.md, "macOS"), switched off by the
#    user's preference before the package was installed, so that its
#    agent asks GitHub nothing here: it says it is off, and checks the
#    release's own macOS manifest and package offline as it would before
#    opening them (`verify-release`: the statement in the repository, the
#    CI key's signature, the version, the size and SHA-256, pkgutil and
#    Gatekeeper, which only a package of the team's, signed by Apple's
#    Developer ID and notarized, passes, and that the package is
#    tsubame's of this version; MODE says whether the manifest is a
#    trial's);
# 5. removed with the uninstaller package: nothing of it is left.
#
# Changes the Mac's input methods and launch agents: for CI runners only.
set -uo pipefail

[ $# -eq 4 ] || { echo "usage: ci-try-release.sh <signed dir> <version> <Team ID> <evidence folder>" >&2; exit 2; }
signed=$1
version=$2
team=$3
evidence=$4
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
work=$(mktemp -d /tmp/tsubame-try.XXXXXX)
pkg="$work/tsubame-$version-macos-arm64.pkg"
uninstaller="$work/tsubame-uninstall.pkg"
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
host="$installed/Contents/MacOS/tsubame-host"
updater="$installed/Contents/MacOS/tsubame-update"
list="$TSUBAME_LAUNCH_AGENTS/$TSUBAME_HOST_LABEL.plist"
update_list="$TSUBAME_LAUNCH_AGENTS/$TSUBAME_UPDATE_ID.plist"
root=$(cd "$here/../.." && pwd)
domain="gui/$(id -u)"
failures=0

step() { echo "--- $*"; }
problem() {
  echo "ci-try-release: $*"
  failures=$((failures + 1))
}
wait_for() {
  local end=$((SECONDS + $1))
  shift
  until "$@" > /dev/null 2>&1; do
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.2
  done
}
# gatekeeper <type> <path>: Gatekeeper's verdict, which must be accepted
# as notarized Developer ID.
gatekeeper() {
  spctl --assess --type "$1" --verbose=2 "$2" > "$work/spctl.txt" 2>&1
  local status=$?
  sed "s|^|    |" "$work/spctl.txt"
  [ "$status" -eq 0 ] && grep -q 'source=Notarized Developer ID' "$work/spctl.txt"
}

step "the packages, as downloaded"
cp "$signed/tsubame-$version-macos-arm64.pkg" "$pkg" || exit 1
cp "$signed/tsubame-uninstall.pkg" "$uninstaller" || exit 1
# What a browser writes on a download (flags, time, agent, id).
mark="0083;$(printf '%x' "$(date +%s)");Safari;$(uuidgen)"
for file in "$pkg" "$uninstaller"; do
  name=$(basename "$file")
  xattr -w com.apple.quarantine "$mark" "$file"
  xattr -p com.apple.quarantine "$file" | sed "s|^|$name: quarantine |"
  xcrun stapler validate "$file" || problem "$name: no valid stapled ticket"
  pkgutil --check-signature "$file" > "$work/signature.txt" 2>&1 || problem "$name: the signature does not check"
  grep -qF "($team)" "$work/signature.txt" || { cat "$work/signature.txt"; problem "$name is not signed by team $team"; }
  gatekeeper install "$file" || problem "Gatekeeper does not accept $name, downloaded, as notarized Developer ID"
done

step "installed"
# The updater's agent is loaded with the package and starts the updater 20
# minutes later: off, it asks GitHub nothing from a CI runner.
defaults write "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks -bool false
if ! sudo installer -pkg "$pkg" -target / > "$work/installer.txt" 2>&1; then
  cat "$work/installer.txt"
  problem "installer refused or failed"
  exit 1
fi
cat "$work/installer.txt"
[ -d "$installed" ] || { problem "no $installed"; exit 1; }
codesign --verify --strict --deep "$installed" || problem "the installed bundle's signature does not verify"
infer="$installed/$TSUBAME_INFER_SERVICE/Contents/MacOS/tsubame-infer"
[ -f "$infer" ] || problem "no inference program at $infer"
for program in "$installed/Contents/MacOS/"* "$installed/$TSUBAME_SETTINGS_APP/Contents/MacOS/tsubame-settings" "$infer"; do
  shown=$(codesign --display --verbose=2 "$program" 2>&1)
  echo "$shown" | grep -qx "TeamIdentifier=$team" || problem "$(basename "$program") is not signed by team $team"
done
gatekeeper execute "$installed" || problem "Gatekeeper does not accept the installed bundle as notarized Developer ID"
loose=$(sudo find "$installed" "$list" "$update_list" \( ! -user root -o -perm -g+w -o -perm -o+w \) -print)
[ -z "$loose" ] || { echo "$loose" | head; problem "files not owned by root, or writable by others"; }
[ "$(plutil -extract CFBundleShortVersionString raw -o - "$installed/Contents/Info.plist")" = "$version" ] ||
  problem "the installed bundle is not version $version"
if wait_for 10 launchctl print "$domain/$TSUBAME_HOST_LABEL"; then
  launchctl print "$domain/$TSUBAME_HOST_LABEL" | grep -qF "program = $host" || problem "the agent does not run the installed host"
else
  problem "the agent is not loaded in $domain"
fi
# sed reads to the end: head would close the pipe on the host.
if wait_for 20 "$host" status --mach-service "$TSUBAME_HOST_LABEL"; then
  "$host" status --mach-service "$TSUBAME_HOST_LABEL" | sed -n 1,5p
else
  "$host" status --mach-service "$TSUBAME_HOST_LABEL" 2>&1 | sed -n 1,5p
  problem "the installed host does not answer through its Mach service"
fi
"$host" signing | sed -n 1,3p

step "typed through"
TSUBAME_INSTALLED=1 TSUBAME_PKG="$pkg" "$here/ci-typing.sh" "$installed" "$evidence" || problem "the typing test through the signed bundle failed"

step "the inference process"
# Loading the model takes a few seconds; the host asks for the service as
# it starts.
lane=
for _ in $(seq 1 60); do
  lane=$("$host" status --mach-service "$TSUBAME_HOST_LABEL" 2>&1 | sed -n 's/^ *inference process \([0-9][0-9]*\);.*/\1/p')
  [ -n "$lane" ] && break
  sleep 1
done
"$host" status --mach-service "$TSUBAME_HOST_LABEL" > "$work/status.txt" 2>&1
grep -E 'neural lane|model|inference process|protections|did not take' "$work/status.txt"
# The host's own sandbox, which it applies as it starts: it can, because
# launchd and not the host starts the inference program.
grep -q '^  protections *no IP networking$' "$work/status.txt" && ! grep -q 'did not take' "$work/status.txt" ||
  problem "the host does not say that its sandbox refuses IP networking"
if [ -z "$lane" ]; then
  problem "the host has no inference process: the bundle's inference service was not started for it, or was refused"
else
  parent=$(ps -o ppid= -p "$lane" | tr -d ' ')
  echo "    process $lane, started by $parent"
  [ "$parent" = 1 ] || problem "the inference process was not started by launchd"
fi

step "the updater"
if wait_for 10 launchctl print "$domain/$TSUBAME_UPDATE_ID"; then
  launchctl print "$domain/$TSUBAME_UPDATE_ID" | grep -qF "program = $updater" ||
    problem "the updater's agent does not run the installed updater"
else
  problem "the updater's agent is not loaded in $domain"
fi
"$updater" scheduled > "$work/updater.txt" 2>&1
cat "$work/updater.txt"
grep -qx "automatic updates are off" "$work/updater.txt" || problem "the updater, switched off, did not say so"
if [ -f "$signed/tsubame-update-macos.json" ]; then
  # In App Sandbox, the updater reads no folder of this script's: the
  # files go to it on its standard input (crates/tsubame-update-macos,
  # stream.rs), the statement the repository's, as the release has it.
  send() { # <file> <name>
    printf '%s\n%s\n' "$2" "$(stat -f %z "$1")"
    cat "$1"
  }
  trial=
  [ "${MODE:-release}" = release ] || trial=--trial
  if {
    send "$signed/tsubame-update-macos.json" tsubame-update-macos.json
    send "$signed/tsubame-update-macos.json.sig" tsubame-update-macos.json.sig
    send "$root/packaging/update/ci-key.json" tsubame-update-key.json
    send "$root/packaging/update/ci-key.json.sig" tsubame-update-key.json.sig
    send "$signed/tsubame-$version-macos-arm64.pkg" "tsubame-$version-macos-arm64.pkg"
  } | "$updater" verify-release - 0.1.0 $trial > "$work/verify.txt" 2>&1; then
    cat "$work/verify.txt"
  else
    cat "$work/verify.txt"
    problem "the installed updater would not open the release's own package"
  fi
  cp "$work/verify.txt" "$evidence/updater-verify-release.txt"
else
  echo "    no macOS update manifest in the signed files (a maintainer signs this release by hand)"
fi
defaults delete "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null || true

step "removed"
if ! sudo installer -pkg "$uninstaller" -target / > "$work/installer.txt" 2>&1; then
  cat "$work/installer.txt"
  problem "the uninstaller refused or failed"
fi
[ ! -e "$installed" ] || problem "$installed is still there"
[ ! -e "$list" ] || problem "$list is still there"
[ ! -e "$update_list" ] || problem "$update_list is still there"
launchctl print "$domain/$TSUBAME_HOST_LABEL" > /dev/null 2>&1 && problem "the agent is still loaded"
launchctl print "$domain/$TSUBAME_UPDATE_ID" > /dev/null 2>&1 && problem "the updater's agent is still loaded"
wait_for 5 sh -c "! pgrep -f '^$host' > /dev/null" || problem "the host still runs"
pkgutil --pkg-info "$TSUBAME_PKG_ID" > /dev/null 2>&1 && problem "the receipt $TSUBAME_PKG_ID is still there"

rm -rf "$work"
if [ "$failures" -gt 0 ]; then
  echo "ci-try-release: $failures problems"
  exit 1
fi
echo "ci-try-release: the signed package of $version was accepted as downloaded, installed, typed through and removed"
