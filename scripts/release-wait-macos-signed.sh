#!/bin/bash
# Waits for the job of this run that signs the macOS packages to end, and
# for its artifact, and reads the packages' SHA-256 from that job's log:
# release.yml's macos-manifest, and its stand-in in a rehearsal
# (docs/release-ci.md, "macOS"). macos-manifest and macos-sign wait for the
# approval at the same time, so that one approval covers both; this one then
# waits here, and only the step after it gets the CI key.
#
#     scripts/release-wait-macos-signed.sh <job name> <artifact>
#
# <job name>: the job's name as GitHub shows it, or its beginning (a name
# may end in a note); <artifact>: the artifact the job uploads. The
# environment: GH_TOKEN (actions: read), GITHUB_REPOSITORY and
# GITHUB_RUN_ID, which GitHub sets. Every 30 seconds, for at most 95
# minutes (macos-sign's 75, and its wait for a runner), it reads the job's
# state in the run's latest attempt: once it has succeeded, its artifact
# must be there; a job that failed, was cancelled or skipped, or is not in
# the run, stops this one.
#
# It writes `sha256sums` to GITHUB_OUTPUT, if that is set: the SHA256SUMS
# lines of the signed packages, joined with ";", as the job printed them
# (scripts/release-sign-macos.sh, "signed packages: "). A job sees another
# job's outputs only when it needs that job, which would ask for a second
# approval; its log is as much its own. The line must be there once, and be
# nothing else.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 2 ] || { echo "usage: $0 <job name> <artifact>" >&2; exit 2; }
job=$1
artifact=$2
case "$job$artifact" in *'"'* | *'\'*) fail "a name with a quote or a backslash" ;; esac
: "${GH_TOKEN:?}" "${GITHUB_REPOSITORY:?}" "${GITHUB_RUN_ID:?}"
run="repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"
started=$(date +%s)
deadline=$((started + 95 * 60))
said=

while :; do
    now=$(date +%s)
    [ "$now" -lt "$deadline" ] || fail "\"$job\" has not ended in 95 minutes"
    # One line per job of that name: its status, its conclusion, its number.
    if states=$(gh api --paginate "$run/jobs?filter=latest&per_page=100" \
        --jq ".jobs[] | select(.name | startswith(\"$job\")) | \"\(.status) \(.conclusion // \"none\") \(.id)\""); then
        count=$(printf '%s' "$states" | grep -c . || true)
        [ "$count" -le 1 ] || fail "$count jobs of this run are named \"$job\""
        if [ "$count" -eq 0 ]; then
            [ $((now - started)) -lt 300 ] || fail "this run has no job named \"$job\""
        else
            read -r status conclusion id <<< "$states"
            if [ "$status" = completed ]; then
                [ "$conclusion" = success ] || fail "\"$job\" ended: $conclusion; nothing to sign"
                break
            fi
            if [ "$status" != "$said" ]; then
                echo "\"$job\": $status"
                said=$status
            fi
        fi
    else
        echo "GitHub did not answer; trying again"
    fi
    sleep 30
done

# Its artifact, which it uploads last. GitHub may list it a moment late.
found=0
for _ in 1 2 3 4 5 6; do
    found=$(gh api "$run/artifacts?name=$artifact" --jq '[.artifacts[] | select(.expired | not)] | length') || found=0
    [ "$found" -lt 1 ] || break
    sleep 10
done
[ "$found" -ge 1 ] || fail "\"$job\" succeeded, but this run has no artifact $artifact"
echo "\"$job\" succeeded, and its artifact $artifact is there"

# What it signed, from its log, which may also come a moment late. By curl:
# gh refuses an answer with terminal escape sequences in it. curl does not
# send the token on to the address it is redirected to. Each line of a log
# starts with the time.
[[ "$id" =~ ^[0-9]+$ ]] || fail "\"$job\" has no number"
log=$(mktemp)
trap 'rm -f "$log"' EXIT
marker='signed packages: '
lines=
for _ in 1 2 3 4 5 6 7 8 9 10 11 12; do
    if curl --fail --silent --show-error --location --max-time 60 --output "$log" \
        -H @<(printf 'Authorization: Bearer %s\n' "$GH_TOKEN") -H "Accept: application/vnd.github+json" \
        "https://api.github.com/repos/$GITHUB_REPOSITORY/actions/jobs/$id/logs"; then
        lines=$(tr -d '\r' < "$log" | sed -n "s/^[0-9][0-9T:.-]*Z $marker//p")
        [ -z "$lines" ] || break
    fi
    echo "the log of \"$job\" is not there yet; trying again"
    sleep 10
done
[ -n "$lines" ] || fail "the log of \"$job\" does not say what it signed"
[ "$(printf '%s\n' "$lines" | wc -l | tr -d ' ')" -eq 1 ] || fail "the log of \"$job\" says more than once what it signed"
[[ "$lines" =~ ^([0-9a-f]{64}\ \ [A-Za-z0-9._-]+\;)+$ ]] || fail "the log of \"$job\" does not list what it signed as SHA256SUMS lines"
printf '%s' "$lines" | tr ';' '\n'
if [ -n "${GITHUB_OUTPUT:-}" ]; then
    echo "sha256sums=$lines" >> "$GITHUB_OUTPUT"
fi
