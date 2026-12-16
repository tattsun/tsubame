#!/bin/bash
# CI, on a macOS runner: installs tsubame.app for the runner's user, enables
# and selects it, and types through it, first into TextEdit, then into
# text-probe (a window of its own that writes down what it holds, the
# marked text included):
#
#   ci-typing.sh <tsubame.app> <evidence folder>
#
# Posting keys needs the permission to post events (type-keys says if it
# lacks it); answering System Settings and reading TextEdit's text, the
# Accessibility permission (ax says if it lacks it). Nothing here sends
# Apple events: for a program without the permission to, the system asks
# the user, and on a runner nobody answers (osascript gives up after two
# minutes, error -1712).
#
# Changes the user's input methods and launch agents: for CI runners only.
# Exit status 0 only if both end up with the converted text, and the
# candidate window opens under the phrase in text-probe.
set -uo pipefail

app=$1
evidence=$2
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$HOME/Library/Input Methods/tsubame.app"
tools=$(mktemp -d /tmp/tsubame-typing.XXXXXX)
state="$tools/probe.txt"

step() { echo "--- $*"; }
# wait_for <tenths of a second> <command...>: until the command succeeds.
wait_for() {
  local tenths=$1
  shift
  for ((i = 0; i < tenths; i++)); do
    "$@" && return 0
    sleep 0.1
  done
  return 1
}
probe_has() { grep -qxF "$1" "$state" 2> /dev/null; }
running() { pgrep -x tsubame > /dev/null; }
shot() { screencapture -x "$evidence/$1.png" || true; }
show() {
  echo "    text-probe:"
  sed 's/^/      /' "$state" 2> /dev/null || echo "      (nothing written)"
}

step "install"
mkdir -p "$HOME/Library/Input Methods"
rm -rf "$installed"
cp -R "$app" "$installed"
"$here/agent.sh" install "$installed"

step "tools"
for tool in tis type-keys ax; do
  swiftc -O -swift-version 5 "$here/$tool.swift" -o "$tools/$tool"
done
probe="$tools/text-probe.app"
mkdir -p "$probe/Contents/MacOS"
swiftc -O -swift-version 5 "$here/text-probe.swift" -o "$probe/Contents/MacOS/text-probe"
cat > "$probe/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$TSUBAME_BUNDLE_ID.text-probe</string>
  <key>CFBundleExecutable</key><string>text-probe</string>
  <key>CFBundleName</key><string>text-probe</string>
  <key>CFBundlePackageType</key><string>APPL</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$probe"

step "register and enable"
began=$(date -u '+%Y-%m-%d %H:%M:%S')
"$tools/tis" register "$installed"
"$tools/tis" list "$TSUBAME_BUNDLE_ID"
# The input method itself: its modes cannot be selected while it is
# disabled (TISSelectInputSource says -50). Asking for it does not enable
# it: macOS asks the user first, in a dialog of System Settings ("Allow
# "tis" to enable "tsubame"?"), which is answered here.
enabled() { "$tools/tis" list "$TSUBAME_BUNDLE_ID" | grep -q "^$TSUBAME_BUNDLE_ID mode=- enabled=true"; }
"$tools/tis" enable "$TSUBAME_BUNDLE_ID"
sleep 1
shot enable-dialog
"$tools/ax" press com.apple.systempreferences Allow
wait_for 100 enabled || echo "the input method is still not enabled"
for mode in Japanese Roman; do
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID.$mode"
done
"$tools/tis" list "$TSUBAME_BUNDLE_ID"

step "TextEdit"
# Selected first: macOS starts the input method when an application
# becomes active after that, not in the application that is active
# (selected while TextEdit was in front, it had not started 60 s later,
# on both runners; it started when the next application was opened).
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
"$tools/tis" current
document="$tools/typing.txt"
: > "$document"
opened=$(date +%s)
open -a TextEdit "$document"
if ! wait_for 150 running; then
  echo "the input method is not running 15 s after TextEdit opened: to Finder and back"
  open -a Finder
  sleep 1
  open -a TextEdit "$document"
fi
if wait_for 450 running; then
  echo "the input method is running, $(($(date +%s) - opened)) s after TextEdit was opened: $(pgrep -lx tsubame)"
else
  echo "the input method is not running, 60 s after TextEdit was opened"
fi
sleep 1
textedit() {
  "$tools/ax" text com.apple.TextEdit || echo "(TextEdit's text could not be read)"
}
"$tools/type-keys" nihongo
sleep 0.5
echo "    after nihongo: $(textedit)"
shot textedit-marked
"$tools/type-keys" space
sleep 0.5
echo "    after Space: $(textedit)"
"$tools/type-keys" return
sleep 0.5
text=$(textedit)
echo "    after Return: $text"
shot textedit
[ "$text" = "日本語" ]
in_textedit=$?

step "text-probe"
open -n "$probe" --args "$state"
wait_for 100 probe_has "key=true" || echo "text-probe's window did not become the key window"
sleep 0.5
show
shot probe-start
step "type nihongo"
"$tools/type-keys" nihongo
wait_for 30 probe_has "marked=にほんご"
show
shot probe-marked
step "Space"
"$tools/type-keys" space
wait_for 30 probe_has "marked=日本語"
show
shot probe-converted
step "Return"
"$tools/type-keys" return
wait_for 30 probe_has "marked="
show
shot probe-committed
probe_has "text=日本語" && probe_has "marked="
in_probe=$?

step "the candidate window: neko, Space, Space, Return"
# The second Space opens the candidate window with the second candidate
# selected (猫, ネコ in the test dictionary); Return commits it.
candidate_shown() { grep -q '^candidate=[0-9-]' "$state"; }
"$tools/type-keys" neko space
wait_for 30 probe_has "marked=猫"
"$tools/type-keys" space
wait_for 30 candidate_shown
wait_for 30 probe_has "marked=ネコ"
show
shot candidate-window
# Under the phrase (AppKit's coordinates: y grows upwards): the window's
# top at most a few points above the phrase's bottom, and its left edge
# near the phrase's.
placed=1
if candidate_shown; then
  read -r cx cy cw ch <<< "$(sed -n 's/^candidate=//p' "$state")"
  read -r px py pw ph <<< "$(sed -n 's/^caret=//p' "$state")"
  echo "    the window: x $cx, y $cy, $cw x $ch; the phrase: x $px, y $py, $pw x $ph"
  if [ -n "${py:-}" ] && [ $((cy + ch)) -le $((py + 2)) ] && [ "$cx" -ge $((px - 20)) ] && [ "$cx" -le $((px + 40)) ]; then
    echo "    it is under the phrase"
    placed=0
  else
    echo "    it is not under the phrase"
  fi
else
  echo "    no window of the input method is on screen"
fi
"$tools/type-keys" return
wait_for 30 probe_has "candidate="
show
probe_has "text=日本語ネコ" && probe_has "candidate=" && [ "$placed" -eq 0 ]
in_window=$?

step "the host"
"$here/agent.sh" status || true

step "the log"
# Of tsubame's own processes, from the start of this script, kept with the
# evidence; the input method's part here.
log show --start "$began" --style compact \
  --predicate 'process == "tsubame" OR process == "tsubame-host"' \
  > "$evidence/log.txt" 2> /dev/null || true
grep -v 'tsubame-host\[' "$evidence/log.txt" | tail -n 40
find "$HOME/Library/Logs/DiagnosticReports" -name 'tsubame*' -newer "$app" 2> /dev/null | head

step "result"
[ "$in_textedit" -eq 0 ] && echo "TextEdit: typed nihongo, Space, Return; it holds 日本語" ||
  echo "TextEdit does not hold 日本語"
[ "$in_probe" -eq 0 ] && echo "text-probe: typed nihongo, Space, Return; it holds 日本語" ||
  echo "text-probe does not hold 日本語"
[ "$in_window" -eq 0 ] && echo "the candidate window opened under the phrase, and Return chose ネコ from it" ||
  echo "the candidate window was not as expected"
[ "$in_textedit" -eq 0 ] && [ "$in_probe" -eq 0 ] && [ "$in_window" -eq 0 ]
