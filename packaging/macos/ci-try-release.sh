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
# 3. typed through (ci-typing.sh with TSUBAME_INSTALLED=1);
# 4. removed with the uninstaller package: nothing of it is left.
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
list="$TSUBAME_LAUNCH_AGENTS/$TSUBAME_HOST_LABEL.plist"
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
if ! sudo installer -pkg "$pkg" -target / > "$work/installer.txt" 2>&1; then
  cat "$work/installer.txt"
  problem "installer refused or failed"
  exit 1
fi
cat "$work/installer.txt"
[ -d "$installed" ] || { problem "no $installed"; exit 1; }
codesign --verify --strict --deep "$installed" || problem "the installed bundle's signature does not verify"
for program in "$installed/Contents/MacOS/"* "$installed/$TSUBAME_SETTINGS_APP/Contents/MacOS/tsubame-settings"; do
  shown=$(codesign --display --verbose=2 "$program" 2>&1)
  echo "$shown" | grep -qx "TeamIdentifier=$team" || problem "$(basename "$program") is not signed by team $team"
done
gatekeeper execute "$installed" || problem "Gatekeeper does not accept the installed bundle as notarized Developer ID"
loose=$(sudo find "$installed" "$list" \( ! -user root -o -perm -g+w -o -perm -o+w \) -print)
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
TSUBAME_INSTALLED=1 "$here/ci-typing.sh" "$installed" "$evidence" || problem "the typing test through the signed bundle failed"

step "removed"
if ! sudo installer -pkg "$uninstaller" -target / > "$work/installer.txt" 2>&1; then
  cat "$work/installer.txt"
  problem "the uninstaller refused or failed"
fi
[ ! -e "$installed" ] || problem "$installed is still there"
[ ! -e "$list" ] || problem "$list is still there"
launchctl print "$domain/$TSUBAME_HOST_LABEL" > /dev/null 2>&1 && problem "the agent is still loaded"
wait_for 5 sh -c "! pgrep -f '^$host' > /dev/null" || problem "the host still runs"
pkgutil --pkg-info "$TSUBAME_PKG_ID" > /dev/null 2>&1 && problem "the receipt $TSUBAME_PKG_ID is still there"

rm -rf "$work"
if [ "$failures" -gt 0 ]; then
  echo "ci-try-release: $failures problems"
  exit 1
fi
echo "ci-try-release: the signed package of $version was accepted as downloaded, installed, typed through and removed"
