#!/bin/sh
# tsubame's engine host as a launchd agent, run in each user's graphical
# login session.
#
#   agent.sh install [<tsubame.app>]   write the agent's property list into
#                                      /Library/LaunchAgents and load it for
#                                      the current user [default:
#                                      /Library/Input Methods/tsubame.app]
#   agent.sh uninstall                 unload it and remove the list
#   agent.sh status                    what launchd and the host say
#   agent.sh plist <tsubame-host>      print the list for a host program
#                                      (what an installer would write)
#
# The agent runs `tsubame-host serve` in the user's graphical login session:
# launchd starts it at login and again whenever a program of tsubame asks
# for its Mach service while it is not running (after a crash, for
# example). It writes no log. Its property list is owned by root, so that
# programs of the user cannot change what it runs; install and uninstall
# ask for an administrator's password for that (sudo). Run this script as
# the user, not with sudo: the agent is loaded into the user's own session.
# See docs/macos-frontend.md.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"

uid=$(id -u)
if [ "$uid" -eq 0 ]; then
  echo "agent.sh: run this as the user whose session the agent is for, not as root" >&2
  exit 2
fi
domain="gui/$uid"
agents=$TSUBAME_LAUNCH_AGENTS
list="$agents/$TSUBAME_HOST_LABEL.plist"
# Where an earlier tsubame put the list, in the user's own Library.
old_list="$HOME/Library/LaunchAgents/$TSUBAME_HOST_LABEL.plist"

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

# Loads the list into the user's session: as the user, or, if launchd
# wants it, as root on the user's behalf.
load() {
  if ! launchctl bootstrap "$domain" "$list" 2> /dev/null; then
    sudo launchctl bootstrap "$domain" "$list"
    echo "agent.sh: loaded as root"
  fi
}

case "${1:-}" in
  install)
    bundle=${2:-"$TSUBAME_INPUT_METHODS/tsubame.app"}
    bundle=$(cd "$bundle" && pwd)
    host="$bundle/Contents/MacOS/tsubame-host"
    if [ ! -x "$host" ]; then
      echo "agent.sh: no engine host at $host" >&2
      exit 1
    fi
    if loaded; then
      launchctl bootout "$domain/$TSUBAME_HOST_LABEL" || true
    fi
    rm -f "$old_list"
    sudo mkdir -p "$agents"
    plist "$host" | sudo tee "$list.new" > /dev/null
    sudo plutil -lint -s "$list.new"
    sudo chown root:wheel "$list.new"
    sudo chmod 644 "$list.new"
    sudo mv "$list.new" "$list"
    load
    echo "agent.sh: loaded $TSUBAME_HOST_LABEL ($list)"
    ;;
  uninstall)
    if loaded; then
      launchctl bootout "$domain/$TSUBAME_HOST_LABEL" || sudo launchctl bootout "$domain/$TSUBAME_HOST_LABEL"
    fi
    rm -f "$old_list"
    if [ -e "$list" ]; then
      sudo rm -f "$list"
    fi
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
