# The steps of macos.yml's jobs, for both places that run them: GitHub's
# hosted runners (macos.yml, one step at a time) and the self-hosted macOS
# runners (a whole job in a row; docs/ci.md, "The macOS checks"). Sourced
# by scripts/macos-ci/<job>.sh, which is run as:
#
#   scripts/macos-ci/<job>.sh <step>   one step, as a step of macos.yml
#   scripts/macos-ci/<job>.sh all      every step in order, each under its
#                                      condition and time limit, as GitHub
#                                      runs a job's steps
#   scripts/macos-ci/<job>.sh table    the table of steps
#
# From the repository's top folder, whatever the current folder. A job
# script sets STEPS, one step a line:
#
#   <id> <when> <minutes> <needs> <name...>
#
# <when> is GitHub's condition of the step in macos.yml, which
# check-workflows.py holds to the table:
#   success           only if every step before passed (no `if:`);
#   failure-too       unless the run was cancelled (`success() || failure()`);
#   always            even then (`always()`);
#   after:<id>        only if step <id> passed (`!cancelled() &&
#                     steps.<id>.outcome == 'success'`);
#   package-after:<id> the same, and only on the runner that makes the
#                     testers' package (`!cancelled() && matrix.runner ==
#                     env.TSUBAME_MACOS_PACKAGE_RUNNER &&
#                     steps.<id>.outcome == 'success'`); in `all`, where
#                     TSUBAME_MACOS_RUNNER is TSUBAME_MACOS_PACKAGE_RUNNER
#                     (macos-26 when that is not set).
# <minutes> is the step's time limit (`timeout-minutes:`), `-` for the
# job's. <needs> is `gui` for a step that posts keys or reads windows
# through the Accessibility API (it needs both permissions), or that uses
# what such a step left (the agent the typing test installed); `trust`
# for one that changes the administrators' certificate trust settings
# (`sudo security add-trusted-cert -d`), which a machine may allow only
# after a password in a dialog that waits for an answer (GitHub's runners
# ask for none); `-` otherwise.
# The step itself is the function step_<id> (`-` read as `_`), run in a
# shell of its own with `set -eo pipefail`, as GitHub runs a `run:` script.
#
# `all` writes each step's outcome to target/macos-ci/<job>.txt
# (`<outcome><tab><id><tab><name>`) and a table of them to the job
# summary. A step over its limit is stopped, with its processes, and
# fails. With TSUBAME_CI_MISSING_PERMISSIONS=skip, the `gui` and `trust`
# steps are skipped (outcome `no-permission`) when this machine does not
# give the job what they need; without it, they run (and fail, or wait).

macos_ci_job=$(basename "$0" .sh)
macos_ci_script=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")
cd "$(dirname "$0")/../.." || exit 1

# The outcome of a step `all` ran, by its id.
macos_ci_outcome() {
  local name="macos_ci_outcome_$(echo "$1" | tr - _)"
  eval "echo \"\${$name:-}\""
}

macos_ci_set_outcome() {
  eval "macos_ci_outcome_$(echo "$1" | tr - _)=\$2"
}

# A process and everything it started, stopped; with `root` after the pid,
# through sudo (the job may not signal sudo or what it started).
macos_ci_stop_tree() {
  local child
  for child in $(pgrep -P "$1" 2> /dev/null); do
    macos_ci_stop_tree "$child" "${2:-}"
  done
  if [ "${2:-}" = root ]; then
    sudo -n kill -TERM "$1" 2> /dev/null || true
  else
    kill -TERM "$1" 2> /dev/null || true
  fi
}

# A command run as root by sudo, which must not ask for a password, and
# stopped after <seconds>: its exit status (a stopped one fails).
macos_ci_root_within() {
  local seconds=$1 pid watchdog status=0
  shift
  sudo -n "$@" &
  pid=$!
  (
    sleep "$seconds" || exit
    echo "$1 $2: no answer in $seconds s, stopped"
    macos_ci_stop_tree "$pid" root
  ) &
  watchdog=$!
  wait "$pid" || status=$?
  macos_ci_stop_tree "$watchdog"
  wait "$watchdog" 2> /dev/null || true
  return "$status"
}

# Whether the job's processes may post events and use the Accessibility
# API: asked of the system by a program of their own.
macos_ci_permitted() {
  local work
  work=$(mktemp -d /tmp/tsubame-permitted.XXXXXX)
  cat > "$work/permitted.swift" << 'SWIFT'
import ApplicationServices
import CoreGraphics
let accessibility = AXIsProcessTrusted()
let events = CGPreflightPostEventAccess()
print("Accessibility: \(accessibility), posting events: \(events)")
exit(accessibility && events ? 0 : 1)
SWIFT
  swiftc -O "$work/permitted.swift" -o "$work/permitted" > /dev/null 2>&1 && "$work/permitted"
}

# Whether this machine lets a program change the administrators' certificate
# trust settings without a dialog: tried as release-stand-in-apple.sh does
# it, with a throwaway certificate in a throwaway keychain. The right
# com.apple.trust-settings.admin does not tell: a machine may allow the
# change where the right is not `allow`. A dialog waits for an answer, so a
# try that takes over 30 s is stopped, and fails (the steps that change the
# trust settings are then skipped: a stopped change may keep the next one
# waiting). Like the step, it leaves the trust in place: removing it can
# wait for a dialog where adding it does not.
macos_ci_trusting() {
  local work password status=0
  work=$(mktemp -d /tmp/tsubame-trusting.XXXXXX)
  password=$(/usr/bin/openssl rand -hex 24)
  printf '%s\n' "[req]" "distinguished_name = dn" "prompt = no" "x509_extensions = ext" \
    "[dn]" "CN = tsubame CI: trust settings tried" \
    "[ext]" "basicConstraints = critical,CA:false" "keyUsage = critical,digitalSignature" \
    "extendedKeyUsage = critical,codeSigning" > "$work/try.cnf"
  if /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -keyout "$work/try.key" -out "$work/try.pem" \
    -days 1 -config "$work/try.cnf" 2> /dev/null &&
    security create-keychain -p "$password" "$work/try.keychain-db" &&
    security unlock-keychain -p "$password" "$work/try.keychain-db" &&
    macos_ci_root_within 30 security add-trusted-cert -d -r trustRoot -k "$work/try.keychain-db" "$work/try.pem"; then
    echo "The certificate trust settings changed without a dialog"
  else
    status=1
  fi
  security delete-keychain "$work/try.keychain-db" 2> /dev/null || true
  rm -rf "$work"
  return "$status"
}

macos_ci_all() {
  local failed=0 missing="" results="target/macos-ci/$macos_ci_job.txt"
  local id when minutes needs name run outcome status dep start watchdog pid limit
  mkdir -p target/macos-ci
  : > "$results"
  if [ "${TSUBAME_CI_MISSING_PERMISSIONS:-}" = skip ]; then
    if echo "$STEPS" | awk '$4 == "gui"' | grep -q . && ! macos_ci_permitted; then
      missing="$missing gui"
      echo "::warning::This machine gives the job no permission to post events or use the Accessibility API: the steps that need them are skipped"
    fi
    if echo "$STEPS" | awk '$4 == "trust"' | grep -q . && ! macos_ci_trusting; then
      missing="$missing trust"
      echo "::warning::A try to change the certificate trust settings failed or waited for a dialog: the steps that change them are skipped"
    fi
  fi
  while read -r id when minutes needs name <&3; do
    [ -n "$id" ] || continue
    run=0
    case $when in
      success) [ "$failed" -eq 0 ] && run=1 ;;
      failure-too | always) run=1 ;;
      after:*) [ "$(macos_ci_outcome "${when#after:}")" = success ] && run=1 ;;
      package-after:*)
        dep=${when#package-after:}
        [ "$(macos_ci_outcome "$dep")" = success ] &&
          [ "${TSUBAME_MACOS_RUNNER:-}" = "${TSUBAME_MACOS_PACKAGE_RUNNER:-macos-26}" ] && run=1
        ;;
      *)
        echo "::error::$macos_ci_job.sh: step $id: a condition this runner does not know: $when"
        return 1
        ;;
    esac
    if [ "$run" -eq 1 ] && [ "$needs" != - ] && [[ " $missing " == *" $needs "* ]]; then
      outcome=no-permission
      echo "--- $name: skipped (this machine does not give the job what it needs: $needs)"
    elif [ "$run" -eq 1 ]; then
      echo "::group::$name"
      start=$SECONDS
      "$macos_ci_script" "$id" < /dev/null &
      pid=$!
      watchdog=""
      if [ "$minutes" != - ]; then
        limit=$((minutes * 60))
        # Stopped itself, it stops nothing.
        (
          sleep "$limit" || exit
          echo "::error::$name: over its time limit ($minutes min), stopped"
          macos_ci_stop_tree "$pid"
        ) &
        watchdog=$!
      fi
      status=0
      wait "$pid" || status=$?
      if [ -n "$watchdog" ]; then
        macos_ci_stop_tree "$watchdog"
        wait "$watchdog" 2> /dev/null || true
      fi
      echo "::endgroup::"
      if [ "$status" -eq 0 ]; then
        outcome=success
        echo "--- $name: passed in $((SECONDS - start)) s"
      else
        outcome=failure
        failed=1
        echo "::error::$name failed (exit status $status, after $((SECONDS - start)) s)"
      fi
    else
      outcome=skipped
      echo "--- $name: skipped"
    fi
    macos_ci_set_outcome "$id" "$outcome"
    printf '%s\t%s\t%s\n' "$outcome" "$id" "$name" >> "$results"
  done 3<< EOF
$STEPS
EOF
  {
    echo "### $macos_ci_job (${TSUBAME_MACOS_RUNNER:-macOS $(sw_vers -productVersion)})"
    echo ""
    echo "| Step | Outcome |"
    echo "|---|---|"
    awk -F '\t' '{ printf "| %s | %s |\n", $3, $1 }' "$results"
  } >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
  return "$failed"
}

macos_ci_main() {
  case ${1:-} in
    all)
      macos_ci_all
      exit
      ;;
    table)
      echo "$STEPS" | sed '/^[[:space:]]*$/d'
      exit 0
      ;;
  esac
  local id=${1:-}
  if [ -z "$id" ] || ! echo "$STEPS" | awk -v id="$id" '$1 == id { found = 1 } END { exit !found }'; then
    echo "usage: scripts/macos-ci/$macos_ci_job.sh <step>|all|table; steps:" >&2
    echo "$STEPS" | awk 'NF { print "  " $1 }' >&2
    exit 2
  fi
  set -eo pipefail
  "step_$(echo "$id" | tr - _)"
}
