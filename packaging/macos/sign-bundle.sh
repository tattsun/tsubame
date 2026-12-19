#!/bin/bash
# Signs tsubame.app, inside out, with each program's entitlements and the
# hardened runtime (sign-programs.sh), after asking its host what kind of
# build it is:
#
#   sign-bundle.sh <tsubame.app> [<identity>]
#
# Without an identity it signs ad hoc (`-`), as CI does: a development
# build, enough to run on the Mac it was built for and on CI, not to be
# distributed. With a Developer ID Application identity (its name or hash,
# passed here at signing time and never kept in the repository) the result
# can be notarized; the bundle must then have been built with
# TSUBAME_TEAM_ID set to that identity's Team ID, which the programs check
# each other's signatures by (docs/macos-frontend.md, "Signing"). Each
# kind of build refuses the other kind of signing.
#
# It runs the bundle's host (`tsubame-host signing`), so it is for builds
# of one's own. A release is signed by scripts/release-sign-macos.sh,
# which runs sign-programs.sh directly and nothing that was built.
set -euo pipefail

[ $# -ge 1 ] || { echo "usage: sign-bundle.sh <tsubame.app> [<identity>]" >&2; exit 2; }
app=$1
identity=${2:--}
here=$(cd "$(dirname "$0")" && pwd)
host="$app/Contents/MacOS/tsubame-host"

fail() {
  echo "sign-bundle.sh: $*" >&2
  exit 1
}

[ -x "$host" ] || fail "no engine host at $host"
# The Team ID the programs were built with, if any (`tsubame-host signing`).
built=$("$host" signing | sed -n 's/^team  *//p')
case "$built" in
  none*) built= ;;
esac
if [ "$identity" = - ] && [ -n "$built" ]; then
  fail "this bundle was built for team $built: sign it with that team's Developer ID; signed ad hoc, its host would not meet its own input method's requirement"
fi
if [ "$identity" != - ] && [ -z "$built" ]; then
  fail "this is a development build (no TSUBAME_TEAM_ID when it was built), which is not for release: build it again with TSUBAME_TEAM_ID set to the identity's Team ID"
fi
exec "$here/sign-programs.sh" "$app" "$identity" "${built:-none}"
