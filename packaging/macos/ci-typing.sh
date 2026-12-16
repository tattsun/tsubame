#!/bin/bash
# CI, on a macOS runner: installs tsubame.app for the runner's user, enables
# and selects it, and types into TextEdit through it, as far as the runner
# allows (posting keys needs the Accessibility permission, reading
# TextEdit's text the permission to send it Apple events):
#
#   ci-typing.sh <tsubame.app> <evidence folder>
#
# Changes the user's input methods and launch agents: for CI runners only.
# Exit status 0 only if TextEdit ends up with the converted text.
set -uo pipefail

app=$1
evidence=$2
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$HOME/Library/Input Methods/tsubame.app"

step() { echo "--- $*"; }

step "install"
mkdir -p "$HOME/Library/Input Methods"
rm -rf "$installed"
cp -R "$app" "$installed"
"$here/agent.sh" install "$installed"

tools=$(mktemp -d)
swiftc -O -swift-version 5 "$here/tis.swift" -o "$tools/tis"
swiftc -O -swift-version 5 "$here/type-keys.swift" -o "$tools/type-keys"

step "register and enable"
"$tools/tis" register "$installed"
"$tools/tis" list "$TSUBAME_BUNDLE_ID"
for mode in Japanese Roman; do
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID.$mode"
done
"$tools/tis" list "$TSUBAME_BUNDLE_ID"

step "TextEdit"
osascript -e 'tell application "TextEdit" to activate' \
  -e 'tell application "TextEdit" to make new document'
sleep 2
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
sleep 2
"$tools/tis" current
pgrep -fl 'tsubame.app/Contents/MacOS/tsubame' || echo "the input method is not running"
"$here/agent.sh" status || true

step "type nihongo, Space, Return"
"$tools/type-keys" nihongo space return
sleep 1
screencapture -x "$evidence/textedit.png" || true
text=$(osascript -e 'tell application "TextEdit" to get text of front document')
echo "TextEdit has: $text"

step "the log"
log show --last 3m --style compact \
  --predicate 'process == "tsubame" OR process == "tsubame-host" OR eventMessage CONTAINS "tsubame"' \
  2>/dev/null | tail -n 80 || true
find "$HOME/Library/Logs/DiagnosticReports" -name 'tsubame*' -newer "$app" 2>/dev/null | head

[ "$text" = "日本語" ]
