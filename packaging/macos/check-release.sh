#!/bin/bash
# Whether a signed tsubame.app is a release, before it is notarized and
# given to anyone (docs/macos-frontend.md, "Signing"):
#
#   check-release.sh <tsubame.app> <Team ID> [--stand-in]
#
# A release is built with TSUBAME_TEAM_ID set to the team's ID, so that
# its programs check each other's signatures by the team, and every
# program in it is signed with that team's Developer ID, with the hardened
# runtime and a secure timestamp. A development build (no Team ID built in,
# signed ad hoc, as CI and the testers' package are) is refused, with each
# reason. The Team ID is given here, at checking time, and never kept in
# the repository.
#
# --stand-in: signed by a rehearsal's self-signed stand-in for the team's
# identity (scripts/release-stand-in-apple.sh), which gives no program a
# team: TeamIdentifier=not set is expected instead of the Team ID, and
# nothing else changes.
#
# It runs no program of the bundle: it reads their files, so that it can
# run where the release is signed, beside the credentials
# (scripts/release-sign-macos.sh). build-release.sh asks the host itself,
# where the bundle is built.
set -uo pipefail

if [ $# -ne 2 ] && { [ $# -ne 3 ] || [ "$3" != --stand-in ]; }; then
  echo "usage: check-release.sh <tsubame.app> <Team ID> [--stand-in]" >&2
  exit 2
fi
app=$1
team=$2
signed_by=$team
[ $# -eq 2 ] || signed_by="not set"
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
macos="$app/Contents/MacOS"
host="$macos/tsubame-host"
infer_service="$app/$TSUBAME_INFER_SERVICE"
infer="$infer_service/Contents/MacOS/tsubame-infer"
settings="$app/$TSUBAME_SETTINGS_APP"
settings_program="$settings/Contents/MacOS/tsubame-settings"
problems=0

problem() {
  echo "check-release.sh: not a release: $*" >&2
  problems=$((problems + 1))
}

case "$team" in
  [A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9]) ;;
  *) echo "check-release.sh: a Team ID is ten upper-case letters and digits" >&2; exit 2 ;;
esac
[ -x "$host" ] || { echo "check-release.sh: no engine host at $host" >&2; exit 2; }

codesign --verify --strict --verbose=2 "$app" || problem "the bundle's signature does not verify"
codesign --verify --strict --verbose=2 "$settings" || problem "the settings app's signature does not verify"
if [ -e "$infer_service" ]; then
  codesign --verify --strict --verbose=2 "$infer_service" || problem "the inference service's signature does not verify"
fi
[ ! -e "$macos/tsubame-infer" ] || problem "the inference program is in Contents/MacOS, not in its XPC service"

# Each program: the team's Developer ID, the hardened runtime, a timestamp,
# its identifier.
expected_id() {
  case "$1" in
    tsubame) echo "$TSUBAME_BUNDLE_ID" ;;
    tsubame-host) echo "$TSUBAME_HOST_ID" ;;
    tsubame-infer) echo "$TSUBAME_INFER_ID" ;;
    tsubame-settings) echo "$TSUBAME_SETTINGS_ID" ;;
    tsubame-update) echo "$TSUBAME_UPDATE_ID" ;;
    *) echo "" ;;
  esac
}
[ -x "$settings_program" ] || problem "the settings app is missing ($TSUBAME_SETTINGS_APP)"
programs=("$macos"/* "$settings_program")
[ ! -e "$infer" ] || programs+=("$infer")
for program in "${programs[@]}"; do
  [ -e "$program" ] || continue
  name=$(basename "$program")
  shown=$(codesign --display --verbose=4 "$program" 2>&1)
  want=$(expected_id "$name")
  if [ -z "$want" ]; then
    problem "$name is not a program of tsubame's bundle"
    continue
  fi
  echo "$shown" | grep -qx "Identifier=$want" || problem "$name is not signed as $want"
  echo "$shown" | grep -qx "TeamIdentifier=$signed_by" || problem "$name is not signed by team $team (TeamIdentifier=$signed_by expected)"
  echo "$shown" | grep -q '^Authority=Developer ID Application: ' ||
    problem "$name is not signed with a Developer ID Application certificate"
  echo "$shown" | grep -q '^Signature=adhoc' && problem "$name is signed ad hoc"
  echo "$shown" | grep -Eq '^CodeDirectory .*flags=.*runtime' || problem "$name lacks the hardened runtime"
  echo "$shown" | grep -q '^Timestamp=' || problem "$name has no secure timestamp"
done

# Built for the team: each program's requirement of the others names it.
#
# built_for_team <program>: whether the program's file holds both parts of
# a team build's requirement. The programs put the requirement together
# when they run (tsubame-ipc's signing.rs), so its words up to the Team ID
# and the Team ID itself are apart in the file, never one string. A
# development build has no Team ID built in.
built_for_team() {
  grep -a -F -q 'certificate leaf[subject.OU] = "' "$1" && grep -a -F -q "$team" "$1"
}
# The host's requirement of its clients, and the input method's of the host.
built_for_team "$host" || problem "the host was not built for team $team"
built_for_team "$macos/tsubame" || problem "the input method was not built for team $team"
# The settings app's requirement of the host, as the input method's.
built_for_team "$settings_program" || problem "the settings app was not built for team $team"
# The inference service's requirement of the host that asks it.
if [ -e "$infer" ]; then
  built_for_team "$infer" || problem "the inference program was not built for team $team"
fi
# The updater: the team whose Developer ID Installer must have signed a
# package it opens, whole after its own prefix (TEAM_MARK in
# crates/tsubame-update-macos/src/config.rs); and never a test build's (a
# local server, keys made for a test).
updater="$macos/tsubame-update"
if [ -e "$updater" ]; then
  grep -a -F -q "tsubame-update built for team $team" "$updater" ||
    problem "the updater was not built for team $team"
  ! grep -a -q TSUBAME_UPDATE_TEST_CONFIG "$updater" || problem "the updater is a test build"
else
  problem "the updater is missing (Contents/MacOS/tsubame-update)"
fi

# The input method's pin of the host is the host in the bundle.
pinned=$(/usr/libexec/PlistBuddy -c "Print :TsubameHostCodeHash" "$app/Contents/Info.plist" 2> /dev/null)
actual=$(codesign --display --verbose=3 "$host" 2>&1 | sed -n 's/^CDHash=//p')
[ -n "$pinned" ] && [ "$pinned" = "$actual" ] ||
  problem "the Info.plist's TsubameHostCodeHash ($pinned) is not the host's ($actual)"
# And the settings app's.
pinned=$(/usr/libexec/PlistBuddy -c "Print :TsubameHostCodeHash" "$settings/Contents/Info.plist" 2> /dev/null)
[ -n "$pinned" ] && [ "$pinned" = "$actual" ] ||
  problem "the settings app's TsubameHostCodeHash ($pinned) is not the host's ($actual)"
# The host's pin of the inference program is the one in the bundle.
if [ -e "$infer" ]; then
  pinned=$(/usr/libexec/PlistBuddy -c "Print :TsubameInferCodeHash" "$app/Contents/Info.plist" 2> /dev/null)
  actual=$(codesign --display --verbose=3 "$infer_service" 2>&1 | sed -n 's/^CDHash=//p')
  [ -n "$pinned" ] && [ "$pinned" = "$actual" ] ||
    problem "the Info.plist's TsubameInferCodeHash ($pinned) is not the inference program's ($actual)"
fi

python3 -I -B "$here/check-entitlements.py" "$app" "$team" > /dev/null ||
  problem "the entitlements are not exactly the files' (and the host's app group of team $team)"

if [ "$problems" -ne 0 ]; then
  echo "check-release.sh: $app is not a release ($problems problems)" >&2
  exit 1
fi
echo "check-release.sh: $app is a release of team $team; notarize it next"
