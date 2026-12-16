#!/bin/sh
# tsubame's engine host as a launchd agent of the current user.
#
#   agent.sh install [<tsubame.app>]   write the agent's property list and
#                                      load it [default: ~/Library/Input
#                                      Methods/tsubame.app]
#   agent.sh uninstall                 unload it and remove the list
#   agent.sh status                    what launchd and the host say
#   agent.sh plist <tsubame-host>      print the list for a host program
#                                      (what an installer would write)
#
# The agent runs `tsubame-host serve` in the user's graphical login session:
# launchd starts it at login and again whenever a program of tsubame asks
# for its Mach service while it is not running (after a crash, for
# example). It writes no log. See docs/macos-frontend.md.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"

uid=$(id -u)
domain="gui/$uid"
agents="$HOME/Library/LaunchAgents"
list="$agents/$TSUBAME_HOST_LABEL.plist"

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

loaded() {
  launchctl print "$domain/$TSUBAME_HOST_LABEL" >/dev/null 2>&1
}

case "${1:-}" in
  install)
    bundle=${2:-"$HOME/Library/Input Methods/tsubame.app"}
    bundle=$(cd "$bundle" && pwd)
    host="$bundle/Contents/MacOS/tsubame-host"
    if [ ! -x "$host" ]; then
      echo "agent.sh: no engine host at $host" >&2
      exit 1
    fi
    mkdir -p "$agents"
    if loaded; then
      launchctl bootout "$domain/$TSUBAME_HOST_LABEL" || true
    fi
    plist "$host" > "$list.new"
    plutil -lint -s "$list.new"
    mv "$list.new" "$list"
    launchctl bootstrap "$domain" "$list"
    echo "agent.sh: loaded $TSUBAME_HOST_LABEL ($list)"
    ;;
  uninstall)
    if loaded; then
      launchctl bootout "$domain/$TSUBAME_HOST_LABEL"
    fi
    rm -f "$list"
    echo "agent.sh: $TSUBAME_HOST_LABEL removed"
    ;;
  status)
    if ! loaded; then
      echo "agent.sh: $TSUBAME_HOST_LABEL is not loaded"
      exit 1
    fi
    launchctl print "$domain/$TSUBAME_HOST_LABEL" | grep -E '^[[:space:]]*(state|pid|last exit code|program) =' || true
    host=$(plutil -extract ProgramArguments.0 raw -o - "$list")
    "$host" status --mach-service "$TSUBAME_HOST_LABEL"
    ;;
  plist)
    if [ -z "${2:-}" ]; then
      echo "usage: agent.sh plist <tsubame-host>" >&2
      exit 2
    fi
    plist "$2"
    ;;
  *)
    echo "usage: agent.sh install [<tsubame.app>] | uninstall | status | plist <tsubame-host>" >&2
    exit 2
    ;;
esac
