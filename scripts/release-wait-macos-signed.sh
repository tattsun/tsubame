#!/bin/bash
# Waits for the job of this run that signs the macOS packages to end, and
# for its artifact: release.yml's macos-manifest, and its stand-in in a
# rehearsal (docs/release-ci.md, "macOS"). macos-manifest and macos-sign
# wait for the approval at the same time, so that one approval covers both;
# this one then waits here, and only the step after it gets the CI key.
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
    # One line per job of that name: its status and its conclusion.
    if states=$(gh api --paginate "$run/jobs?filter=latest&per_page=100" \
        --jq ".jobs[] | select(.name | startswith(\"$job\")) | \"\(.status) \(.conclusion // \"none\")\""); then
        count=$(printf '%s' "$states" | grep -c . || true)
        [ "$count" -le 1 ] || fail "$count jobs of this run are named \"$job\""
        if [ "$count" -eq 0 ]; then
            [ $((now - started)) -lt 300 ] || fail "this run has no job named \"$job\""
        else
            status=${states%% *}
            conclusion=${states#* }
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
for _ in 1 2 3 4 5 6; do
    found=$(gh api "$run/artifacts?name=$artifact" --jq '[.artifacts[] | select(.expired | not)] | length') || found=0
    if [ "$found" -ge 1 ]; then
        echo "\"$job\" succeeded, and its artifact $artifact is there"
        exit 0
    fi
    sleep 10
done
fail "\"$job\" succeeded, but this run has no artifact $artifact"
