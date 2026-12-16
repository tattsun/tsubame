#!/bin/bash
# CI, on a macOS runner: installs tsubame.app for the runner's user, enables
# and selects it, and types through it, first into text-probe (a window of
# its own that writes down what it holds), then into TextEdit:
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
# Exit status 0 only if text-probe ends up with the converted text.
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
"$tools/tis" register "$installed"
"$tools/tis" list "$TSUBAME_BUNDLE_ID"
# The input method itself: its modes cannot be selected while it is
# disabled (TISSelectInputSource says -50). Enabling it does not enable
# it: macOS asks the user first, in a dialog of System Settings, which
# is answered here.
"$tools/tis" enable "$TSUBAME_BUNDLE_ID"
sleep 1
"$tools/ax" dump com.apple.systempreferences || true
shot enable-dialog
"$tools/ax" press com.apple.systempreferences Allow
sleep 1
for mode in Japanese Roman; do
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID.$mode"
done
"$tools/tis" list "$TSUBAME_BUNDLE_ID"

step "text-probe"
open -n "$probe" --args "$state"
wait_for 100 probe_has "key=true" || echo "text-probe's window did not become the key window"
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
"$tools/tis" current
if wait_for 100 running; then
  echo "the input method is running: $(pgrep -lx tsubame)"
else
  echo "the input method is not running"
fi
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
typed=$?

step "TextEdit"
document="$tools/typing.txt"
: > "$document"
open -a TextEdit "$document"
sleep 3
"$tools/tis" current
"$tools/type-keys" nihongo space return
sleep 1
shot textedit
if text=$("$tools/ax" text com.apple.TextEdit); then
  echo "TextEdit has: $text"
else
  echo "TextEdit's text could not be read"
fi

step "the host"
"$here/agent.sh" status || true

step "the log"
log show --last 5m --style compact \
  --predicate 'process == "tsubame" OR process == "tsubame-host" OR eventMessage CONTAINS "tsubame"' \
  2> /dev/null | grep -v -e com.apple.networkextension -e appinstallation | tail -n 80 || true
find "$HOME/Library/Logs/DiagnosticReports" -name 'tsubame*' -newer "$app" 2> /dev/null | head

step "result"
if [ "$typed" -eq 0 ]; then
  echo "typed nihongo, Space, Return into text-probe: it holds 日本語"
else
  echo "text-probe does not hold 日本語"
fi
exit "$typed"
