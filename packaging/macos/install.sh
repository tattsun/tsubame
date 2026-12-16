#!/bin/sh
# Installs a build of tsubame on this Mac, to try it by hand
# (docs/macos-testing.md). Run it from the folder it came in, as yourself
# (not with sudo):
#
#   ./install.sh [--verified] [<tsubame.app>]
#
# Copies tsubame.app into /Library/Input Methods and writes the engine
# host's launchd agent into /Library/LaunchAgents, both owned by root:
# programs of the user cannot change them there (security review of
# 2026-12-16, M1). It asks for an administrator's password for that. Then
# it loads the agent for the current user; other users of the Mac get it
# when they next log in. Afterwards: log out and in, then add the input
# source in System Settings.
#
# A development build (signed ad hoc, as CI's packages are) carries no
# signature macOS can trace to anyone, and macOS does not start it while
# it has the quarantine mark a download gets. Check where it came from
# first (gh attestation verify, docs/macos-testing.md), then run this with
# --verified, which removes the mark from the installed copy. A release,
# signed with a Developer ID and notarized, keeps its mark, and macOS
# checks it before it first starts it.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
verified=
source="$here/tsubame.app"
for arg in "$@"; do
  case "$arg" in
    --verified) verified=1 ;;
    -*) echo "usage: install.sh [--verified] [<tsubame.app>]" >&2; exit 2 ;;
    *) source=$arg ;;
  esac
done
target=$TSUBAME_INPUT_METHODS
installed="$target/tsubame.app"

fail() {
  echo "install.sh: $*" >&2
  exit 1
}

[ "$(id -u)" -ne 0 ] || fail "run this as yourself, not with sudo: it asks for the password when it needs it"
[ -d "$source" ] || fail "no tsubame.app at $source"
[ "$(uname -m)" = arm64 ] || fail "this build is for Macs with Apple silicon; this one is $(uname -m)"
version=$(sw_vers -productVersion)
[ "${version%%.*}" -ge 15 ] || fail "this build needs macOS 15 or later; this Mac has $version"
codesign --verify --strict "$source" || fail "the bundle's signature does not verify"

adhoc=
if codesign --display --verbose=2 "$source" 2>&1 | grep -q '^Signature=adhoc'; then
  adhoc=1
fi
quarantined=
if xattr -r "$source" 2> /dev/null | grep -q 'com.apple.quarantine'; then
  quarantined=1
fi
if [ -n "$adhoc" ]; then
  echo "install.sh: this is a development build, signed ad hoc: not a release."
  if [ -n "$quarantined" ] && [ -z "$verified" ]; then
    cat >&2 << VERIFY
install.sh: it came from a download. Check first that GitHub Actions built
it from tsubame's repository (docs/macos-testing.md, "Get the build"):

  gh attestation verify tsubame-macos.tar.gz --repo tattsun/tsubame \\
    --signer-workflow tattsun/tsubame/.github/workflows/macos.yml \\
    --source-ref refs/heads/main

Then run ./install.sh --verified, which removes the mark of the download
from the installed copy (macOS does not start a build signed ad hoc with it).
VERIFY
    exit 1
  fi
fi

# Ends the input method if it runs: the program in the installed bundle,
# not the command-line tool of the same name.
end_input_method() {
  pkill -f "$TSUBAME_IM_PROCESS" 2> /dev/null || true
}

# An earlier tsubame installed for the user alone, in the user's Library.
old="$HOME/Library/Input Methods/tsubame.app"
if [ -e "$old" ]; then
  echo "install.sh: removing the earlier tsubame.app in $HOME/Library/Input Methods"
  rm -rf "$old"
fi

echo "install.sh: copying tsubame.app into $target (as an administrator)"
sudo mkdir -p "$target"
replacing=
if [ -e "$installed" ]; then
  echo "install.sh: replacing the tsubame.app already in $target"
  sudo rm -rf "$installed"
  replacing=1
fi
sudo cp -R "$source" "$installed"
sudo chown -R root:wheel "$installed"
sudo chmod -R go-w "$installed"
if [ -n "$adhoc" ]; then
  sudo xattr -dr com.apple.quarantine "$installed" 2> /dev/null || true
fi
codesign --verify --strict "$installed" || fail "the installed copy's signature does not verify"
"$here/agent.sh" install "$installed"
if [ -n "$replacing" ]; then
  # An input method that is running keeps the old program until it ends;
  # macOS starts the new one when it is next needed.
  end_input_method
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
