#!/bin/bash
# Signs tsubame.app, inside out, with each program's entitlements and the
# hardened runtime, running none of its programs:
#
#   sign-programs.sh <tsubame.app> - none
#   sign-programs.sh <tsubame.app> <identity> <Team ID> [--stand-in]
#
# Ad hoc (`-`) for a development build (no Team ID built in); with a
# Developer ID Application identity (its name or SHA-1 hash, passed at
# signing time and never kept in the repository) for a release built for
# that identity's team (TSUBAME_TEAM_ID), which the programs check each
# other's signatures by (docs/macos-frontend.md, "Signing"). What kind of
# build it is was found out before: sign-bundle.sh asks the host, and the
# release's signing (scripts/release-sign-macos.sh), which runs beside the
# credentials and must run nothing that was built, reads the programs'
# files instead: each must hold the requirement's words and the Team ID,
# as check-release.sh reads them.
#
# --stand-in: the identity is a rehearsal's self-signed stand-in for the
# team's (scripts/release-stand-in-apple.sh). codesign then gives no
# program a team (TeamIdentifier=not set, since only Apple's certificates
# carry one), and that is what is checked; nothing else changes.
#
# The host of a release also claims the app group whose container keeps
# the user's data, <Team ID>.$TSUBAME_GROUP_NAME (docs/user-data.md):
# its entitlements are tsubame-host.entitlements and that group, written
# for this signing, since the Team ID is in no file of the repository. A
# development build's host claims none.
#
# The host and the inference program get the identifiers in ids.sh (the
# inference program is an XPC service, a bundle of its own whose bundle
# identifier is its identifier). Once the inference service is signed,
# the hash of its code goes into the bundle's Info.plist
# (TsubameInferCodeHash), and the host hands the model and what is typed
# to no other program. Once the host is signed, the hash of its code goes
# there too (TsubameHostCodeHash), and the input method accepts no other
# program as its host; it goes into the settings app's Info.plist too,
# for the same reason, and the settings app is signed as a bundle of its
# own before the bundle that holds it.
set -euo pipefail

usage() { echo "usage: sign-programs.sh <tsubame.app> - none | <identity> <Team ID> [--stand-in]" >&2; exit 2; }
[ $# -eq 3 ] || [ $# -eq 4 ] || usage
app=$1
identity=$2
built=$3
stand_in=
if [ $# -eq 4 ]; then
  [ "$4" = --stand-in ] && [ "$identity" != - ] || usage
  stand_in=1
fi
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
macos="$app/Contents/MacOS"
host="$macos/tsubame-host"
updater="$macos/tsubame-update"
infer_service="$app/$TSUBAME_INFER_SERVICE"
infer="$infer_service/Contents/MacOS/tsubame-infer"
plist="$app/Contents/Info.plist"
settings="$app/$TSUBAME_SETTINGS_APP"
settings_program="$settings/Contents/MacOS/tsubame-settings"
settings_plist="$settings/Contents/Info.plist"

fail() {
  echo "sign-programs.sh: $*" >&2
  exit 1
}

[ -f "$host" ] || fail "no engine host at $host"
[ -f "$updater" ] || fail "no updater at $updater"
[ -f "$settings_program" ] || fail "no settings app at $settings"
[ ! -e "$macos/tsubame-infer" ] || fail "the inference program belongs in its XPC service ($TSUBAME_INFER_SERVICE), not in Contents/MacOS"
if [ "$identity" = - ]; then
  [ "$built" = none ] || fail "ad hoc signing is for a development build (none), not one built for team $built"
  built=
  timestamp=--timestamp=none
else
  case "$built" in
    [A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9]) ;;
    *) fail "a Developer ID signs a bundle built for its team: give the Team ID, not '$built'" ;;
  esac
  # Built for the team: the requirement's words and the Team ID are apart
  # in each program's file (tsubame-ipc's signing.rs puts them together
  # when it runs), and a development build has no Team ID built in.
  team_programs=("$host" "$macos/tsubame" "$settings_program")
  [ ! -f "$infer" ] || team_programs+=("$infer")
  for program in "${team_programs[@]}"; do
    grep -a -F -q 'certificate leaf[subject.OU] = "' "$program" && grep -a -F -q "$built" "$program" ||
      fail "$(basename "$program") was not built for team $built: build the bundle again with TSUBAME_TEAM_ID=$built"
  done
  # The updater checks the package's signer by the Team ID, not by a
  # requirement: built for the team, it holds the Team ID whole after its
  # own prefix (TEAM_MARK in crates/tsubame-update-macos/src/config.rs).
  grep -a -F -q "tsubame-update built for team $built" "$updater" ||
    fail "tsubame-update was not built for team $built: build the bundle again with TSUBAME_TEAM_ID=$built"
  timestamp=--timestamp
fi

# sign <entitlements> <path> [<identifier>]
sign() {
  if [ $# -ge 3 ]; then
    codesign --force --sign "$identity" "$timestamp" --options runtime \
      --identifier "$3" --entitlements "$1" "$2"
  else
    codesign --force --sign "$identity" "$timestamp" --options runtime \
      --entitlements "$1" "$2"
  fi
}

cdhash() {
  codesign --display --verbose=3 "$1" 2>&1 | sed -n 's/^CDHash=//p'
}

# pin <key> <hash> <Info.plist>...: writes the hash of a program's code.
pin() {
  local key=$1 hash=$2 file
  shift 2
  case "$hash" in
    [0-9a-f]*) [ ${#hash} -eq 40 ] || fail "the code hash for $key is not 40 digits: $hash" ;;
    *) fail "codesign shows no code hash for $key" ;;
  esac
  for file in "$@"; do
    /usr/libexec/PlistBuddy -c "Delete :$key" "$file" 2> /dev/null || true
    /usr/libexec/PlistBuddy -c "Add :$key string $hash" "$file"
    plutil -lint -s "$file"
  done
}

host_entitlements="$here/tsubame-host.entitlements"
if [ -n "$built" ]; then
  written=$(mktemp -d /tmp/tsubame-sign.XXXXXX)
  trap 'rm -rf "$written"' EXIT
  host_entitlements="$written/tsubame-host.entitlements"
  cp "$here/tsubame-host.entitlements" "$host_entitlements"
  /usr/libexec/PlistBuddy -c "Add :com.apple.security.application-groups array" \
    -c "Add :com.apple.security.application-groups:0 string $built.$TSUBAME_GROUP_NAME" "$host_entitlements"
  plutil -lint -s "$host_entitlements"
fi

infer_hash=
/usr/libexec/PlistBuddy -c "Delete :TsubameInferCodeHash" "$plist" 2> /dev/null || true
if [ -f "$infer" ]; then
  # A bundle: its identifier is its bundle identifier.
  [ "$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$infer_service/Contents/Info.plist")" = "$TSUBAME_INFER_ID" ] ||
    fail "the inference service's bundle identifier is not $TSUBAME_INFER_ID"
  sign "$here/tsubame-infer.entitlements" "$infer_service"
  infer_hash=$(cdhash "$infer_service")
  pin TsubameInferCodeHash "$infer_hash" "$plist"
fi
sign "$host_entitlements" "$host" "$TSUBAME_HOST_ID"
hash=$(cdhash "$host")
# The updater, under its own identifier, with its entitlements: App
# Sandbox and what it may reach from it.
sign "$here/tsubame-update.entitlements" "$updater" "$TSUBAME_UPDATE_ID"
pin TsubameHostCodeHash "$hash" "$plist" "$settings_plist"
# The settings app: its bundle identifier is its signing identifier
# (TSUBAME_SETTINGS_ID), which the host requires of its clients.
sign "$here/tsubame-settings.entitlements" "$settings"
codesign --verify --strict "$settings"
# The bundle last: its signature covers the programs signed above and the
# Info.plist with the host's hash, and its main program gets the input
# method's entitlements and its bundle identifier.
sign "$here/tsubame.entitlements" "$app"
codesign --verify --strict --verbose=2 "$app"
[ "$(cdhash "$host")" = "$hash" ] || fail "the host's code changed after its hash was written"
for file in "$plist" "$settings_plist"; do
  [ "$(/usr/libexec/PlistBuddy -c "Print :TsubameHostCodeHash" "$file")" = "$hash" ] ||
    fail "$file does not hold the host's code hash"
done
programs=("$macos"/* "$settings_program")
if [ -n "$infer_hash" ]; then
  [ "$(cdhash "$infer_service")" = "$infer_hash" ] || fail "the inference program's code changed after its hash was written"
  [ "$(/usr/libexec/PlistBuddy -c "Print :TsubameInferCodeHash" "$plist")" = "$infer_hash" ] ||
    fail "$plist does not hold the inference program's code hash"
  programs+=("$infer")
fi
for program in "${programs[@]}"; do
  codesign --display --verbose=2 "$program" 2>&1 |
    sed -n -e "s|^Identifier=|$(basename "$program"): identifier |p" -e 's/^TeamIdentifier=/  team /p'
done
if [ -n "$built" ]; then
  signed_by=$built
  [ -z "$stand_in" ] || signed_by="not set"
  for program in "${programs[@]}"; do
    team=$(codesign --display --verbose=2 "$program" 2>&1 | sed -n 's/^TeamIdentifier=//p')
    [ "$team" = "$signed_by" ] || fail "$program is signed by team '$team', and was built for team $built${stand_in:+ (a stand-in signs for no team)}"
  done
else
  echo "sign-programs.sh: a development build, signed ad hoc: not for release"
fi
# A signature verifies whatever entitlements it was given: each program
# must carry exactly its own file's (and the host of a release its group).
python3 -I -B "$here/check-entitlements.py" "$app" ${built:+"$built"}
