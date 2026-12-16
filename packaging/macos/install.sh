#!/bin/sh
# Installs a CI build of tsubame for the current user, to try it by hand
# (docs/macos-testing.md). Run it from the folder it came in:
#
#   ./install.sh
#
# Copies tsubame.app into ~/Library/Input Methods, removes the quarantine
# mark a download carries (the build is signed ad hoc, not with a
# Developer ID, and macOS does not start it with the mark), and loads the
# engine host as a launchd agent of the user. Needs no administrator
# rights and changes nothing outside the user's Library. Afterwards: log
# out and in, then add the input source in System Settings.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
target="$HOME/Library/Input Methods"
installed="$target/tsubame.app"

fail() {
  echo "install.sh: $*" >&2
  exit 1
}

[ -d "$here/tsubame.app" ] || fail "no tsubame.app next to this script"
[ "$(uname -m)" = arm64 ] || fail "this build is for Macs with Apple silicon; this one is $(uname -m)"
version=$(sw_vers -productVersion)
[ "${version%%.*}" -ge 15 ] || fail "this build needs macOS 15 or later; this Mac has $version"

mkdir -p "$target"
replacing=
if [ -e "$installed" ]; then
  echo "install.sh: replacing the tsubame.app already in $target"
  rm -rf "$installed"
  replacing=1
fi
cp -R "$here/tsubame.app" "$target/"
xattr -dr com.apple.quarantine "$installed" 2> /dev/null || true
codesign --verify --strict "$installed" || fail "the copy's signature does not verify"
"$here/agent.sh" install "$installed"
if [ -n "$replacing" ]; then
  # An input method that is running keeps the old program until it ends;
  # macOS starts the new one when it is next needed.
  pkill -x tsubame 2> /dev/null || true
fi

cat << DONE

Installed: $installed
The engine host runs as $TSUBAME_HOST_LABEL.

Next:
  1. Log out and in.
  2. System Settings > Keyboard > Text Input > Input Sources: Edit...
     Click +, choose Japanese, then tsubame, and click Add.
  3. Choose Hiragana (tsubame) in the input menu in the menu bar.

To remove it: ./uninstall.sh
DONE
