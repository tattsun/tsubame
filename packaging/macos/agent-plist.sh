#!/bin/sh
# The property list of one of tsubame's launchd agents, printed:
#
#   agent-plist.sh <tsubame-host>               the engine host's
#   agent-plist.sh --update <tsubame-update>    the updater's
#
# What agent.sh install writes (the host's) and build-pkg.sh puts into the
# installer package (both; docs/macos-frontend.md, docs/updater.md). It
# runs nothing but sed: the release's signing job makes the package again
# with it (scripts/release-sign-macos.sh).
set -eu

usage() {
  echo "usage: agent-plist.sh <tsubame-host> | --update <tsubame-update>" >&2
  exit 2
}
[ $# -eq 1 ] || { [ $# -eq 2 ] && [ "$1" = --update ]; } || usage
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

# The updater's agent: as each logged-in user, in the graphical session
# only (it opens Installer), every 20 minutes, not at login; the program
# checks once a day, at a random one of its starts once a check is due,
# and does nothing at the others (docs/updater.md, "macOS"). A background
# job: launchd holds back its processor and disk use. No KeepAlive: it
# ends after each run.
update_plist() {
  program=$(xml "$1")
  label=$(xml "$TSUBAME_UPDATE_ID")
  cat <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$label</string>
  <key>ProgramArguments</key>
  <array>
    <string>$program</string>
    <string>scheduled</string>
  </array>
  <key>StartInterval</key>
  <integer>1200</integer>
  <key>ProcessType</key>
  <string>Background</string>
  <key>LowPriorityIO</key>
  <true/>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
</dict>
</plist>
PLIST
}

if [ $# -eq 2 ]; then
  update_plist "$2"
else
  plist "$1"
fi
