#!/usr/bin/env bash
# Runs several commands at the same time and passes only if all of them did:
#
#     scripts/ci-side-by-side.sh <name>=<command> [<name>=<command>...]
#
# Each command is a line for bash. What a command printed is shown when it
# has ended, in one piece, with how long it took; the others go on when one
# fails. For builds that wait for each other more than they compute: a
# linker, or the one crate that is left (windows.yml).
set -uo pipefail

if [ $# -eq 0 ]; then
  echo "error: no command given" >&2
  exit 2
fi
logs="$(mktemp -d)"
trap 'rm -rf "$logs"' EXIT

one() {
  local name="$1" command="$2" started=$SECONDS code=0
  bash -c "set -euo pipefail; $command" > "$logs/$name" 2>&1 < /dev/null || code=$?
  # One write for each, so that two that end together do not mix.
  {
    echo "::group::$name: $([ "$code" -eq 0 ] && echo ok || echo "FAILED (exit code $code)"), $((SECONDS - started)) s"
    cat "$logs/$name"
    echo "::endgroup::"
    [ "$code" -eq 0 ] || echo "::error::$name failed (exit code $code)"
  } > "$logs/$name.shown"
  cat "$logs/$name.shown"
  return "$code"
}

running=()
for argument in "$@"; do
  name="${argument%%=*}"
  if [ "$name" = "$argument" ] || [ -z "$name" ] || [[ "$name" == */* ]]; then
    echo "error: not <name>=<command>: $argument" >&2
    exit 2
  fi
  one "$name" "${argument#*=}" &
  running+=("$!")
done
failed=0
for process in "${running[@]}"; do
  wait "$process" || failed=1
done
exit "$failed"
