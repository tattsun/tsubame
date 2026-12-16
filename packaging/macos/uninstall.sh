#!/bin/sh
# Removes what install.sh installed (docs/macos-testing.md):
#
#   ./uninstall.sh
#
# Unloads the engine host's launchd agent and deletes its property list,
# deletes ~/Library/Input Methods/tsubame.app, and ends the input method if
# it is running. Keeps the user's own words and what was learned, in
# ~/Library/Application Support/tsubame; delete that folder to remove them
# too.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"

"$here/agent.sh" uninstall || true
rm -rf "$HOME/Library/Input Methods/tsubame.app"
pkill -x tsubame 2> /dev/null || true

cat << DONE

Removed the input method and the engine host's agent.
Kept: ~/Library/Application Support/tsubame (your words and what was learned).

If tsubame's modes are still listed in System Settings > Keyboard >
Text Input > Input Sources, remove them there, then log out and in.
DONE
