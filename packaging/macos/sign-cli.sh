#!/bin/bash
# Signs the command-line tool (target/release/tsubame) as tsubame's, so
# that the engine host of a development build answers it through its Mach
# service, the way the tool reaches the user's host on macOS
# (docs/ipc-security.md, "Unix: macOS and Linux"):
#
#   sign-cli.sh <tsubame>
#
# Ad hoc, with the identifier in ids.sh (TSUBAME_CLI_ID), which is what a
# development build's host requires of a client. Without it the tool has
# the linker's signature, whose identifier is the program's file name and
# a hash, and the host refuses it.
#
# A release's host requires the team's signature as well, and no
# command-line tool is ever signed by the team: whoever runs a program
# can make it print what it reads, so a tool signed so would hand the
# user's input history and learning to every program of the user, which
# a release keeps them from (docs/user-data.md, "Who can read it"). With
# a release, the settings app is the way to the user's data.
#
# It runs nothing it signs.
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: sign-cli.sh <tsubame>" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
[ -f "$1" ] || { echo "sign-cli.sh: no program at $1" >&2; exit 1; }
codesign --force --sign - --timestamp=none --identifier "$TSUBAME_CLI_ID" "$1"
shown=$(codesign --display --verbose=2 "$1" 2>&1)
echo "$shown" | grep -qx "Identifier=$TSUBAME_CLI_ID" || {
  echo "$shown" >&2
  echo "sign-cli.sh: $1 is not signed as $TSUBAME_CLI_ID" >&2
  exit 1
}
echo "sign-cli.sh: $1 signed ad hoc as $TSUBAME_CLI_ID"
