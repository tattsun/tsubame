#!/bin/bash
# CI, on a macOS runner: the installer package and the uninstaller package
# (docs/macos-installer.md), built from a bundle and installed with macOS's
# own installer, as root, the way Installer runs them:
#
#   ci-pkg.sh <tsubame.app> <evidence folder> [<the same bundle, unsigned>]
#
# 1. installs over a copy in /Library, with files that only an earlier
#    version had, and a per-user copy in the user's own Library, all of
#    which the package must remove; nor may it install into the latter;
# 2. removes it with the uninstaller;
# 3. installs it again where only such a per-user copy is, and removes it
#    again.
#
# After each install: the bundle in /Library/Input Methods is the one built,
# owned by root and writable by nobody else, the agent's property list is
# agent.sh's, launchd runs the agent in the user's session and the host
# answers through its Mach service, and the receipt names the files. After
# each removal: none of that is left.
#
# With the bundle as it was before it was signed, also what the release's
# signing checks (compare-pkg.py, scripts/release-sign-macos.sh): the
# package made around the signed bundle is the one made from the unsigned
# bundle but for the signatures; and one made from an unsigned bundle with
# a page changed is not.
#
# Changes the Mac's input methods and launch agents: for CI runners only.
set -uo pipefail

app=$1
evidence=$2
unsigned=${3:-}
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
work=$(mktemp -d /tmp/tsubame-pkg.XXXXXX)
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
host="$installed/Contents/MacOS/tsubame-host"
list="$TSUBAME_LAUNCH_AGENTS/$TSUBAME_HOST_LABEL.plist"
updater="$installed/Contents/MacOS/tsubame-update"
update_list="$TSUBAME_LAUNCH_AGENTS/$TSUBAME_UPDATE_ID.plist"
domain="gui/$(id -u)"
failures=0

step() { echo "--- $*"; }
problem() {
  echo "ci-pkg: $*"
  failures=$((failures + 1))
}
# wait_for <seconds> <command...>
wait_for() {
  local end=$((SECONDS + $1))
  shift
  until "$@" > /dev/null 2>&1; do
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.2
  done
}

step "build the packages"
"$here/build-pkg.sh" "$app" "$work/tsubame.pkg" || exit 1
"$here/build-pkg.sh" --uninstaller "$work/tsubame-uninstall.pkg" || exit 1
pkgutil --payload-files "$work/tsubame.pkg" > "$evidence/pkg-payload.txt"
echo "the installer holds $(wc -l < "$evidence/pkg-payload.txt") paths"
for name in tsubame.pkg tsubame-uninstall.pkg; do
  installer -pkginfo -verbose -pkg "$work/$name" | sed "s/^/$name: /"
done

if [ -n "$unsigned" ]; then
  step "a package around the signed bundle, against one from the unsigned bundle"
  "$here/build-pkg.sh" "$unsigned" "$work/from-unsigned.pkg" || exit 1
  python3 -I -B "$here/compare-pkg.py" "$work/from-unsigned.pkg" "$work/tsubame.pkg" "$app" ||
    problem "compare-pkg.py refused the package made around the signed bundle"
  changed="$work/changed/tsubame.app"
  ditto "$unsigned" "$changed"
  echo '"CFBundleName" = "changed";' >> "$changed/Contents/Resources/ja.lproj/InfoPlist.strings"
  "$here/build-pkg.sh" "$changed" "$work/from-changed.pkg" > /dev/null || exit 1
  if python3 -I -B "$here/compare-pkg.py" "$work/from-changed.pkg" "$work/tsubame.pkg" "$app" 2> "$work/compare.txt"; then
    problem "compare-pkg.py accepted a package whose bundle had a page changed"
  else
    echo "refused, as it must be: $(head -n 1 "$work/compare.txt")"
  fi
  rm -rf "$work/changed" "$work/from-unsigned.pkg" "$work/from-changed.pkg"
fi

# run_pkg <package> <what it is called in the log>
run_pkg() {
  step "install: $2"
  if ! sudo installer -pkg "$1" -target / > "$work/installer.txt" 2>&1; then
    cat "$work/installer.txt"
    problem "installer refused or failed: $2"
    return 1
  fi
  cat "$work/installer.txt"
}

check_installed() {
  step "check: installed"
  [ -d "$installed" ] || { problem "no $installed"; return; }
  # The package ends only when its host answers, so that the input method
  # that starts next is not left without one.
  "$host" status --mach-service "$TSUBAME_HOST_LABEL" > /dev/null 2>&1 ||
    problem "the host was not ready when the installer ended"
  # The bundle built, not a copy elsewhere (Installer moves a bundle to
  # another copy of the same identifier unless told not to).
  diff -r "$app" "$installed" > "$work/diff.txt" 2>&1 ||
    { sed -n 1,20p "$work/diff.txt"; problem "the installed bundle is not the one built"; }
  codesign --verify --strict "$installed" || problem "the installed bundle's signature does not verify"
  local loose
  loose=$(sudo find "$installed" "$list" "$update_list" \( ! -user root -o -perm -g+w -o -perm -o+w \) -print)
  [ -z "$loose" ] || { echo "$loose" | head; problem "files not owned by root, or writable by others"; }
  stat -f '%Su:%Sg %Sp %N' "$installed" "$host" "$list" "$update_list"
  "$here/agent.sh" plist "$host" | diff - "$list" || problem "the agent's property list is not agent.sh's"
  # The updater's agent, loaded; a development build's updater asks
  # nothing of the network (docs/updater.md, "macOS").
  "$here/agent-plist.sh" --update "$updater" | diff - "$update_list" ||
    problem "the updater's property list is not agent-plist.sh's"
  if wait_for 10 launchctl print "$domain/$TSUBAME_UPDATE_ID"; then
    launchctl print "$domain/$TSUBAME_UPDATE_ID" | grep -qF "program = $updater" ||
      problem "the updater's agent does not run the installed updater"
  else
    problem "the updater's agent is not loaded in $domain"
  fi
  "$updater" scheduled | grep -qxF "a development build does not check for updates" ||
    problem "the development build's updater did not say it checks nothing"
  # The per-user copies are gone (removed as the user).
  [ ! -e "$HOME/Library/Input Methods/tsubame.app" ] || problem "the per-user copy in ~/Library/Input Methods is still there"
  [ ! -e "$HOME/Library/LaunchAgents/$TSUBAME_HOST_LABEL.plist" ] || problem "the per-user agent list is still there"
  if wait_for 10 launchctl print "$domain/$TSUBAME_HOST_LABEL"; then
    launchctl print "$domain/$TSUBAME_HOST_LABEL" | grep -E '^[[:space:]]*(state|program|pid) =' || true
    launchctl print "$domain/$TSUBAME_HOST_LABEL" | grep -qF "program = $host" ||
      problem "the agent does not run the installed host"
  else
    problem "the agent is not loaded in $domain"
  fi
  # sed reads to the end: head would close the pipe on the host.
  if wait_for 20 "$host" status --mach-service "$TSUBAME_HOST_LABEL"; then
    "$host" status --mach-service "$TSUBAME_HOST_LABEL" | sed -n 1,5p
  else
    "$host" status --mach-service "$TSUBAME_HOST_LABEL" 2>&1 | sed -n 1,5p
    problem "the host does not answer through its Mach service"
  fi
  pkgutil --pkg-info "$TSUBAME_PKG_ID" || problem "no receipt $TSUBAME_PKG_ID"
  pkgutil --files "$TSUBAME_PKG_ID" | grep -qxF "${host#/}" || problem "the receipt does not name the host"
}

check_removed() {
  step "check: removed"
  [ ! -e "$installed" ] || problem "$installed is still there"
  [ ! -e "$list" ] || problem "$list is still there"
  [ ! -e "$update_list" ] || problem "$update_list is still there"
  launchctl print "$domain/$TSUBAME_HOST_LABEL" > /dev/null 2>&1 && problem "the agent is still loaded"
  launchctl print "$domain/$TSUBAME_UPDATE_ID" > /dev/null 2>&1 && problem "the updater's agent is still loaded"
  wait_for 5 sh -c "! pgrep -f '^$host' > /dev/null" || problem "the host still runs"
  pkgutil --pkg-info "$TSUBAME_PKG_ID" > /dev/null 2>&1 && problem "the receipt $TSUBAME_PKG_ID is still there"
  pkgutil --pkg-info "$TSUBAME_UNINSTALL_PKG_ID" > /dev/null 2>&1 &&
    echo "note: the uninstaller left a receipt of its own ($TSUBAME_UNINSTALL_PKG_ID)"
  return 0
}

# A per-user install in the user's own Library: a copy of the bundle with
# the same identifier, and an agent list that is not loaded. Installer
# would put the new bundle there instead, if the package let it; the
# package's script removes both.
plant_old_copy() {
  mkdir -p "$HOME/Library/Input Methods" "$HOME/Library/LaunchAgents"
  [ -e "$HOME/Library/Input Methods/tsubame.app" ] ||
    ditto "$app" "$HOME/Library/Input Methods/tsubame.app"
  "$here/agent.sh" plist "$HOME/Library/Input Methods/tsubame.app/Contents/MacOS/tsubame-host" \
    > "$HOME/Library/LaunchAgents/$TSUBAME_HOST_LABEL.plist"
}

step "before"
ls -ld "$installed" "$list" 2>&1 || true
plant_old_copy
# An installed tsubame (the steps before may have removed theirs) with what
# only an earlier version had: a program, and a bundle of its own. If the
# package leaves it, the bundle's signature does not verify. Installer puts
# its files into these folders: they must be root's afterwards, whoever's
# they were, and nothing may be put where a link among them points.
[ -d "$installed" ] || sudo ditto "$app" "$installed"
sudo mkdir -p "$installed/Contents/Helpers/Earlier.app/Contents/_CodeSignature"
sudo touch "$installed/Contents/MacOS/tsubame-earlier" "$installed/Contents/Helpers/Earlier.app/Contents/Info.plist" \
  "$installed/Contents/Helpers/Earlier.app/Contents/_CodeSignature/CodeResources"
mkdir "$work/elsewhere"
sudo rm -rf "$installed/Contents/XPCServices"
sudo ln -s "$work/elsewhere" "$installed/Contents/XPCServices"
sudo chown -R "$(id -u)" "$installed"
sudo chmod -R g+w "$installed"
run_pkg "$work/tsubame.pkg" "over the copies already there" && check_installed
[ -z "$(ls -A "$work/elsewhere")" ] || problem "files were put where a link in the installed folder pointed"
run_pkg "$work/tsubame-uninstall.pkg" "the uninstaller" && check_removed
# Now with nothing in /Library: a bundle put anywhere else is missed there.
plant_old_copy
run_pkg "$work/tsubame.pkg" "where only a per-user copy is" && check_installed
run_pkg "$work/tsubame-uninstall.pkg" "the uninstaller, again" && check_removed

# What the packages' scripts said (Installer writes it to its log).
sudo grep -a -E 'tsubame( preinstall| uninstall)?: ' /var/log/install.log |
  tail -n 40 > "$evidence/pkg-scripts.txt" || true
step "what the scripts said"
cat "$evidence/pkg-scripts.txt"

step "result"
if [ "$failures" -ne 0 ]; then
  echo "ci-pkg: $failures problems"
  exit 1
fi
echo "the installer installed over earlier copies and on a Mac without tsubame; the uninstaller removed it both times"
