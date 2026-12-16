#!/bin/bash
# Signs tsubame.app, inside out, with each program's entitlements and the
# hardened runtime:
#
#   sign-bundle.sh <tsubame.app> [<identity>]
#
# Without an identity it signs ad hoc (`-`), as CI does: enough to run on
# the Mac it was built for and on CI, not to be distributed. With a
# Developer ID Application identity (its name or hash, passed here at
# signing time and never kept in the repository) the result can be
# notarized.
set -euo pipefail

[ $# -ge 1 ] || { echo "usage: sign-bundle.sh <tsubame.app> [<identity>]" >&2; exit 2; }
app=$1
identity=${2:--}
here=$(cd "$(dirname "$0")" && pwd)
if [ "$identity" = - ]; then
  timestamp=--timestamp=none
else
  timestamp=--timestamp
fi

sign() {
  codesign --force --sign "$identity" "$timestamp" --options runtime \
    --entitlements "$1" "$2"
}

for program in tsubame-infer tsubame-host; do
  if [ -f "$app/Contents/MacOS/$program" ]; then
    sign "$here/$program.entitlements" "$app/Contents/MacOS/$program"
  fi
done
# The bundle last: its signature covers the programs signed above, and its
# main program gets the input method's entitlements.
sign "$here/tsubame.entitlements" "$app"
codesign --verify --strict --verbose=2 "$app"
# A signature verifies whatever entitlements it was given: each program
# must carry exactly its own file's.
python3 -I -B "$here/check-entitlements.py" "$app"
