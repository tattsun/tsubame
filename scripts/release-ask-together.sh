#!/bin/bash
# Waits until both parts of a release are ready to be signed, or will not
# be: release.yml's `ask-together`, which every signing job needs, so that
# GitHub asks for all of them at once and one approval covers them
# (docs/release-ci.md, "One approval").
#
#     scripts/release-ask-together.sh <job name> <job name>
#
# <job name>: for each part, the name, as GitHub shows it, of the last job
# before its signing. The environment: WINDOWS and MACOS (true or false:
# which parts the run has), GH_TOKEN (actions: read), GITHUB_REPOSITORY and
# GITHUB_RUN_ID, which GitHub sets. A run of one part has nothing to wait
# for.
#
# Every 20 seconds it reads the run's jobs, latest attempt. A part is done
# when its job has ended, in whatever way: a job that failed, was cancelled
# or was skipped, because one before it did not succeed, asks for nothing,
# and the other part goes on without it. GitHub lists a job once those it
# needs have ended, so one that is not there yet is waited for.
#
# It waits, and decides nothing: it ends well whatever it saw, and each
# signing job still runs only when its own part succeeded. So it also ends
# 60 minutes after the first part was done, after 4 hours, and when GitHub
# has not answered for 10 minutes. What is ready is then asked for alone,
# and the other part asks again when it is.

set -euo pipefail
[ $# -eq 2 ] || { echo "usage: $0 <job name> <job name>" >&2; exit 2; }
: "${WINDOWS:?}" "${MACOS:?}" "${GH_TOKEN:?}" "${GITHUB_REPOSITORY:?}" "${GITHUB_RUN_ID:?}"
if [ "$WINDOWS" != true ] || [ "$MACOS" != true ]; then
    echo "one part in this run (Windows: $WINDOWS, macOS: $MACOS): nothing to wait for"
    exit 0
fi
alone() {
    echo "::warning title=More than one approval::$*: each part of this release asks for its approval when it is ready"
    exit 0
}

run="repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"
started=$(date +%s)
answered=$started
first=
done_jobs=()
while :; do
    # One line per job that has ended: its conclusion and its name.
    if ended=$(gh api --paginate "$run/jobs?filter=latest&per_page=100" \
        --jq '.jobs[] | select(.status == "completed") | "\(.conclusion) \(.name)"'); then
        answered=$(date +%s)
        waiting=()
        for job in "$@"; do
            for known in ${done_jobs[@]+"${done_jobs[@]}"}; do
                [ "$known" != "$job" ] || continue 2
            done
            conclusion=
            while read -r how name; do
                [ "$name" != "$job" ] || conclusion=$how
            done <<< "$ended"
            if [ -n "$conclusion" ]; then
                echo "\"$job\": $conclusion"
                done_jobs+=("$job")
                first=${first:-$answered}
            else
                waiting+=("$job")
            fi
        done
        if [ ${#waiting[@]} -eq 0 ]; then
            echo "both parts are done: what is ready is asked for now"
            exit 0
        fi
    else
        echo "GitHub did not answer; trying again"
    fi
    now=$(date +%s)
    [ $((now - answered)) -lt 600 ] || alone "GitHub has not said for 10 minutes how far the run is"
    [ -z "$first" ] || [ $((now - first)) -lt 3600 ] || alone "\"${waiting[0]}\" has not ended 60 minutes after the other part"
    [ $((now - started)) -lt 14400 ] || alone "the two parts were not both ready in 4 hours"
    sleep 20
done
