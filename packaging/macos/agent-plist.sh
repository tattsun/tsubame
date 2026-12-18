#!/bin/sh
# The property list of tsubame's launchd agent for a host program, printed:
#
#   agent-plist.sh <tsubame-host>
#
# What agent.sh install writes and build-pkg.sh puts into the installer
# package (docs/macos-frontend.md). It runs nothing but sed: the release's
# signing job makes the package again with it (scripts/release-sign-macos.sh).
set -eu

[ $# -eq 1 ] || { echo "usage: agent-plist.sh <tsubame-host>" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"

# Escapes text for a property list.
xml() {
  printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'
}

plist() {
  host=$(xml "$1")
  label=$(xml "$TSUBAME_HOST_LABEL")
  cat <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$label</string>
  <key>ProgramArguments</key>
  <array>
    <string>$host</string>
    <string>serve</string>
    <string>--quiet</string>
    <string>--mach-service</string>
    <string>$label</string>
  </array>
  <key>MachServices</key>
  <dict>
    <key>$label</key>
    <true/>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
PLIST
}

plist "$1"
