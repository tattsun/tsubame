#!/bin/bash
# Signs tsubame.app, inside out, with each program's entitlements and the
# hardened runtime:
#
#   sign-bundle.sh <tsubame.app> [<identity>]
#
# Without an identity it signs ad hoc (`-`), as CI does: a development
# build, enough to run on the Mac it was built for and on CI, not to be
# distributed. With a Developer ID Application identity (its name or hash,
# passed here at signing time and never kept in the repository) the result
# can be notarized; the bundle must then have been built with
# TSUBAME_TEAM_ID set to that identity's Team ID, which the programs check
# each other's signatures by (docs/macos-frontend.md, "Signing"). Each
# kind of build refuses the other kind of signing.
#
# The host and the inference program get the identifiers in ids.sh. Once
# the host is signed, the hash of its code goes into the bundle's
# Info.plist (TsubameHostCodeHash), and the input method accepts no other
# program as its host; it goes into the settings app's Info.plist too,
# for the same reason, and the settings app is signed as a bundle of its
# own before the bundle that holds it.
set -euo pipefail

[ $# -ge 1 ] || { echo "usage: sign-bundle.sh <tsubame.app> [<identity>]" >&2; exit 2; }
app=$1
identity=${2:--}
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
if [ "$identity" = - ]; then
  timestamp=--timestamp=none
else
  timestamp=--timestamp
fi
macos="$app/Contents/MacOS"
host="$macos/tsubame-host"
plist="$app/Contents/Info.plist"
settings="$app/$TSUBAME_SETTINGS_APP"
settings_plist="$settings/Contents/Info.plist"

fail() {
  echo "sign-bundle.sh: $*" >&2
  exit 1
}

[ -x "$host" ] || fail "no engine host at $host"
[ -x "$settings/Contents/MacOS/tsubame-settings" ] || fail "no settings app at $settings"
# The Team ID the programs were built with, if any (`tsubame-host signing`).
built=$("$host" signing | sed -n 's/^team  *//p')
case "$built" in
  none*) built= ;;
esac
if [ "$identity" = - ] && [ -n "$built" ]; then
  fail "this bundle was built for team $built: sign it with that team's Developer ID; signed ad hoc, its host would not meet its own input method's requirement"
fi
if [ "$identity" != - ] && [ -z "$built" ]; then
  fail "this is a development build (no TSUBAME_TEAM_ID when it was built), which is not for release: build it again with TSUBAME_TEAM_ID set to the identity's Team ID"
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

if [ -f "$macos/tsubame-infer" ]; then
  sign "$here/tsubame-infer.entitlements" "$macos/tsubame-infer" "$TSUBAME_INFER_ID"
fi
sign "$here/tsubame-host.entitlements" "$host" "$TSUBAME_HOST_ID"
hash=$(cdhash "$host")
case "$hash" in
  [0-9a-f]*) [ ${#hash} -eq 40 ] || fail "the host's code hash is not 40 digits: $hash" ;;
  *) fail "codesign shows no code hash for $host" ;;
esac
for file in "$plist" "$settings_plist"; do
  /usr/libexec/PlistBuddy -c "Delete :TsubameHostCodeHash" "$file" 2> /dev/null || true
  /usr/libexec/PlistBuddy -c "Add :TsubameHostCodeHash string $hash" "$file"
  plutil -lint -s "$file"
done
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
programs=("$macos"/* "$settings/Contents/MacOS/tsubame-settings")
for program in "${programs[@]}"; do
  codesign --display --verbose=2 "$program" 2>&1 |
    sed -n -e "s|^Identifier=|$(basename "$program"): identifier |p" -e 's/^TeamIdentifier=/  team /p'
done
if [ -n "$built" ]; then
  for program in "${programs[@]}"; do
    team=$(codesign --display --verbose=2 "$program" 2>&1 | sed -n 's/^TeamIdentifier=//p')
    [ "$team" = "$built" ] || fail "$program is signed by team '$team', and was built for team $built"
  done
else
  echo "sign-bundle.sh: a development build, signed ad hoc: not for release"
fi
# A signature verifies whatever entitlements it was given: each program
# must carry exactly its own file's.
python3 -I -B "$here/check-entitlements.py" "$app"
