#!/bin/sh
# Removes what install.sh or the installer package installed
# (docs/macos-testing.md, docs/macos-installer.md). Run it as
# yourself (not with sudo); it asks for an administrator's password:
#
#   ./uninstall.sh
#
# Unloads the engine host's launchd agent for the current user and deletes
# its property list, deletes /Library/Input Methods/tsubame.app (and a
# tsubame.app an earlier version put in ~/Library/Input Methods), and ends
# the input method if it is running. Other users who are logged in keep
# the agent until they log out. Keeps the user's own words and what was
# learned, in ~/Library/Application Support/tsubame; delete that folder to
# remove them too.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"

[ "$(id -u)" -ne 0 ] || { echo "uninstall.sh: run this as yourself, not with sudo" >&2; exit 1; }
"$here/agent.sh" uninstall || true
if [ -e "$TSUBAME_INPUT_METHODS/tsubame.app" ]; then
  sudo rm -rf "$TSUBAME_INPUT_METHODS/tsubame.app"
fi
rm -rf "$HOME/Library/Input Methods/tsubame.app"
# The installer package's receipt, if the copy came from it
# (docs/macos-installer.md).
if pkgutil --pkg-info "$TSUBAME_PKG_ID" > /dev/null 2>&1; then
  sudo pkgutil --forget "$TSUBAME_PKG_ID" > /dev/null
fi
# The program in the bundle, not the command-line tool of the same name.
pkill -f "$TSUBAME_IM_PROCESS" 2> /dev/null || true

cat << DONE

Removed the input method and the engine host's agent.
Kept: ~/Library/Application Support/tsubame (your words and what was learned).

If tsubame's modes are still listed in System Settings > Keyboard >
Text Input > Input Sources, remove them there, then log out and in.
DONE
