#!/bin/bash
# The jobs of macos-gate.yml (docs/ci.md, "The macOS checks"): where a push
# or a pull request gets its macOS checks, and the commit status `macOS`.
#
#   scripts/macos-gate.sh ask      cancels the runs of CI_REPOSITORY nobody
#                                  needs any more, asks its self-hosted
#                                  runners for the jobs that have not
#                                  passed with the commit's contents, and
#                                  waits until they have taken the run; says
#                                  where the checks run (`path=` for
#                                  $GITHUB_OUTPUT)
#   scripts/macos-gate.sh result   posts `macOS` for the paths that
#                                  CI_REPOSITORY does not report itself
#
# SWITCH: the repository variable MACOS_CHECKS, or the run's own choice:
#   (empty)  nothing at all;
#   trial    the self-hosted runners only, reported as `macOS (self-hosted)`
#            by CI_REPOSITORY, for information; no `macOS`, no fallback;
#   mac      the self-hosted runners, reported as `macOS`; GitHub's runners
#            (macos.yml) when those have been at work on no run for
#            IDLE_MINUTES, or have not taken this one in BUSY_MINUTES in all;
#   hosted   GitHub's runners, reported as `macOS`;
#   off      `macOS` posted as passed, "not checked".
#
# CI_REPOSITORY: the repository with the self-hosted runners, as owner/name
# (the secret MACOS_CI_REPOSITORY). Empty, or not of that form, nothing is
# asked there: `mac` is then `hosted`, so that what may be a required status
# still comes from checks that ran, and `trial` is nothing. The nightly run
# then only warns: macos.yml has its own.
#
# Its name, its addresses and the numbers of its runs stay out of what this
# script prints, posts and puts in the run's summary: all of that is public.
# A run there has the number of the gate's run that asked for it in its name.
#
# ask: COMMIT, PULL_REQUEST (empty for a push), JOBS (everything or
# pull-request), UNAFFECTED, GH_TOKEN (MACOS_CI_DISPATCH: Actions on
# CI_REPOSITORY only), STATUS_TOKEN (this run's token: statuses),
# CI_REPOSITORY, CI_WORKFLOW, IDLE_MINUTES, BUSY_MINUTES, GITHUB_RUN_ID,
# GITHUB_REPOSITORY.
# UNAFFECTED: `true` when the pull request changes no input of the macOS
# jobs (scripts/macos-ci-plan.py --unaffected); then nothing is asked
# (`unaffected`). CLOSED: `true` for a pull request that was closed or merged:
# its runs are cancelled unless main has the same contents, and nothing is
# asked. FRESH: `true` to ask for every job, whatever passed before.
# NIGHTLY: `true` for the nightly run: FRESH, never replaced by a newer
# commit's, and without the fallback (macos.yml has a nightly run of its own).
# result: COMMIT, SWITCH, PATH_TAKEN (ask's `path`), HOSTED (the hosted
# job's result), ASK (ask's result), STATUS_TOKEN (this run's token: statuses,
# and reading its own jobs), GITHUB_RUN_ID, GITHUB_REPOSITORY.
set -euo pipefail

api_version='X-GitHub-Api-Version: 2022-11-28'
# While no runner has taken the run: how often the run is looked at, and
# whether the runners are at work on another.
LOOK_SECONDS=120
WORK_SECONDS=300
run_url="${GITHUB_SERVER_URL:-https://github.com}/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID"

say() { echo "path=$1" >> "${GITHUB_OUTPUT:-/dev/stdout}"; echo "the macOS checks: $1"; }

# post <state> <description>: the commit status `macOS`, linked to this run.
post() {
  jq -n --arg state "$1" --arg description "${2:0:140}" --arg url "$run_url" \
    '{state: $state, context: "macOS", description: $description, target_url: $url}' |
    curl -fsS -o /dev/null -X POST -H "Authorization: Bearer $STATUS_TOKEN" \
      -H 'Accept: application/vnd.github+json' -H "$api_version" \
      "https://api.github.com/repos/$GITHUB_REPOSITORY/statuses/$COMMIT" --data @-
  echo "posted macOS = $1: $2"
}

# ci <method> <path> [curl's arguments]: CI_REPOSITORY's API, with the dispatch
# token. Every waiting gate asks it, so each asks little (LOOK_SECONDS,
# WORK_SECONDS). The answer's headers stay in $headers.
headers=${RUNNER_TEMP:-/tmp}/macos-gate-headers.txt
ci() {
  local method=$1 path=$2
  shift 2
  : > "$headers"
  curl -fsS -D "$headers" -X "$method" -H "Authorization: Bearer $GH_TOKEN" \
    -H 'Accept: application/vnd.github+json' -H "$api_version" \
    "https://api.github.com/repos/$CI_REPOSITORY/$path" "$@"
}

# How many seconds to wait before the API is asked again, if its last answer
# was a refusal for the limit of calls; otherwise nothing.
limited() {
  awk -v now="$(date +%s)" '
    { sub(/\r$/, ""); name = tolower($1) }
    /^HTTP\// { status = $2; after = left = reset = "" }
    name == "retry-after:" { after = $2 }
    name == "x-ratelimit-remaining:" { left = $2 }
    name == "x-ratelimit-reset:" { reset = $2 }
    END {
      if (status != 403 && status != 429) exit
      if (after != "") print after + 5
      else if (left == "0" && reset != "") print (reset > now ? reset - now : 0) + 5
      else if (status == 429) print 65
    }' "$headers"
}

# patiently <seconds> <method> <path> [curl's arguments]: `ci`, asked again
# after each refusal for the limit of calls, for <seconds> in all.
patiently() {
  local last=$((SECONDS + $1)) pause
  shift
  while ! ci "$@"; do
    pause=$(limited)
    if [ -z "$pause" ] || [ "$((SECONDS + pause))" -gt "$last" ]; then
      return 1
    fi
    echo "GitHub's API takes no more calls for now: asked again in $pause s" >&2
    sleep "$pause"
  done
}

# taken <run>: whether a self-hosted runner has begun one of the run's jobs,
# or the run is over. 0: yes; 1: no; 2: no answer.
# (A job for them is one not for GitHub's runners; a job left out of a run
# has no labels.)
self_hosted='(.labels | length > 0 and all(startswith("ubuntu-") | not)) and .conclusion != "skipped"'
taken() {
  local jobs state
  jobs=$(ci GET "actions/runs/$1/jobs?per_page=100" |
    jq -r "if any(.jobs[]; (.status == \"in_progress\" or .status == \"completed\") and $self_hosted) then \"taken\"
      elif all(.jobs[]; .status == \"completed\") then \"over?\" else \"waiting\" end") || return 2
  case $jobs in
    taken) return 0 ;;
    waiting) return 1 ;;
  esac
  # No job is left, or the next ones are not listed yet.
  state=$(ci GET "actions/runs/$1" | jq -r .status) || return 2
  [ "$state" = completed ]
}

# at_work <this run>: whether the self-hosted runners are at work on another
# run: one of its jobs for them is in progress. 0: yes; 1: no; 2: no
# answer. The runs are not asked for by `status=in_progress`: a run whose
# other jobs still wait for a runner is not always listed so, and runners in
# the middle of a run would be taken for ones that are not there. The run
# that was at work the last time ($worker) is asked for first, then the
# oldest: they are taken in turn.
worker=""
working() { # <run>
  local jobs
  jobs=$(ci GET "actions/runs/$1/jobs?per_page=100" |
    jq "[.jobs[] | select(.status == \"in_progress\" and $self_hosted)] | length") || return 2
  [ "$jobs" -gt 0 ]
}
at_work() {
  local runs other answer
  if [ -n "$worker" ]; then
    answer=0
    working "$worker" || answer=$?
    [ "$answer" -eq 1 ] || return "$answer"
  fi
  runs=$(ci GET "actions/workflows/$CI_WORKFLOW/runs?per_page=50" |
    jq -r --argjson run "$1" --arg worker "$worker" \
      '[.workflow_runs[] | select(.status != "completed" and .id != $run) | .id | select(tostring != $worker)] | sort[]') || return 2
  worker=""
  for other in $runs; do
    answer=0
    working "$other" || answer=$?
    [ "$answer" -ne 0 ] || worker=$other
    [ "$answer" -eq 1 ] || return "$answer"
  done
  return 1
}

# elsewhere <why>: the self-hosted runners do not test this. With `mac`,
# GitHub's do, except at night.
elsewhere() {
  if [ "${NIGHTLY:-}" = true ]; then
    echo "::error::the nightly run on the self-hosted runners: $1"
    exit 1
  fi
  if [ "$SWITCH" = mac ]; then
    post pending "GitHub's macOS runners (run $GITHUB_RUN_ID): $1"
    say hosted
  else
    say none
  fi
}

# What is left to test ($plan), and the runs nobody needs any more
# cancelled. Tried three times: without an answer, all is asked for.
read_plan() {
  local try id before=$plan
  for try in 1 2 3; do
    if plan=$(python3 -I -B scripts/macos-ci-plan.py --plan "$COMMIT" "$JOBS"); then
      [ "$plan" = "$before" ] || echo "the plan: $(echo "$plan" |
        jq -c '{passed: (.passed | keys), waiting: (.waiting | length), ask, stale: (.stale | length)}')"
      for id in $(echo "$plan" | jq -r '.stale[]'); do
        echo "a self-hosted run tests what nobody needs any more: cancelled"
        ci POST "actions/runs/$id/cancel" -o /dev/null || echo "it could not be cancelled"
      done
      return 0
    fi
    [ "$try" -eq 3 ] || sleep 10
  done
  echo "::warning::what passed on the self-hosted runners before could not be read"
  return 1
}

# over <run>: whether the run has ended. 0: yes; 1: no; 2: no answer.
over() {
  local state
  state=$(ci GET "actions/runs/$1" | jq -r .status) || return 2
  [ "$state" = completed ]
}

# wait_for <question> <run> <this run, or 0>: until the answer (taken, over)
# is yes; fails when it is time to give up on the self-hosted runners. They
# are waited for while they are at work: `began` is when the gate began to
# wait, `seen` when they were last at work. Without an answer they may be, so
# that is not time in which they did nothing; only BUSY_MINUTES then ends the
# wait. Nobody waits for this job to see that they have begun, so it looks
# every two minutes.
wait_for() {
  local looked=$SECONDS pause=$LOOK_SECONDS answer work left
  while :; do
    sleep "$pause"
    pause=$LOOK_SECONDS answer=0 work=1
    "$1" "$2" || answer=$?
    [ "$answer" -ne 0 ] || return 0
    if [ "$answer" -eq 1 ] && { [ "$((SECONDS - looked))" -ge "$WORK_SECONDS" ] || [ "$((SECONDS - seen))" -ge "$((IDLE_MINUTES * 60))" ]; }; then
      looked=$SECONDS work=0
      at_work "$3" || work=$?
    fi
    if [ "$answer" -eq 2 ] || [ "$work" -ne 1 ]; then
      seen=$SECONDS
    fi
    left=$((began + BUSY_MINUTES * 60 - SECONDS))
    if [ "$left" -le 0 ] || [ "$((SECONDS - seen))" -ge "$((IDLE_MINUTES * 60))" ]; then
      return 1
    fi
    if [ "$answer" -eq 2 ] || [ "$work" -eq 2 ]; then
      # Refused for the limit of calls: not asked before it is over.
      work=$(limited)
      if [ "${work:-0}" -gt "$pause" ]; then
        work=$((work < left ? work : left))
        echo "GitHub's API takes no more calls for now: asked again in $work s"
        sleep "$work"
        # Nor is this time in which they did nothing.
        seen=$SECONDS pause=0
      fi
    fi
  done
}

ask() {
  local plan="" jobs=$JOBS waiting told="" began=$SECONDS seen=$SECONDS
  [[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || { echo "::error::not a commit: $COMMIT"; exit 1; }
  if [[ $SWITCH =~ ^(trial|mac)$ ]] && ! [[ ${CI_REPOSITORY:-} =~ ^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$ ]]; then
    echo "::warning::the secret MACOS_CI_REPOSITORY names no repository (owner/name) whose self-hosted runners could be asked"
    [ "$SWITCH" = mac ] && SWITCH=hosted || SWITCH=""
  fi
  if [ "${CLOSED:-}" = true ] || [ "${UNAFFECTED:-}" = true ]; then
    if [[ $SWITCH =~ ^(trial|mac)$ ]] && [ -n "${GH_TOKEN:-}" ]; then
      read_plan || true
    fi
    [ "${CLOSED:-}" = true ] && say closed || say unaffected
    return
  fi
  case $SWITCH in
    '')
      say none
      return
      ;;
    off)
      say off
      return
      ;;
    hosted)
      if [ "${NIGHTLY:-}" = true ]; then
        say none
        return
      fi
      post pending "GitHub's macOS runners (run $GITHUB_RUN_ID)"
      say hosted
      return
      ;;
    trial | mac) ;;
    *)
      echo "::warning::MACOS_CHECKS is '$SWITCH', which means nothing here (trial, mac, hosted, off); nothing runs"
      say none
      return
      ;;
  esac
  if [ -z "${GH_TOKEN:-}" ]; then
    echo "::warning::the secret MACOS_CI_DISPATCH is not set: the self-hosted runners cannot be asked"
    elsewhere "the self-hosted runners cannot be asked"
    return
  fi
  # What passed there with the same contents is not asked again, and
  # what another run tests now is waited for, then asked for if it did not
  # pass there.
  if [ "${FRESH:-}" != true ] && [ "${NIGHTLY:-}" != true ]; then
    while :; do
      jobs=$JOBS
      read_plan || break
      jobs=$(echo "$plan" | jq -r .ask)
      waiting=$(echo "$plan" | jq -r '.waiting | map(tostring) | join(", ")')
      [ -n "$waiting" ] || break
      if [ "$waiting" != "$told" ]; then
        told=$waiting
        echo "the self-hosted runners test the same contents now: waiting for them"
        [ "$SWITCH" != mac ] || post pending "waiting for a self-hosted run of the same contents (run $GITHUB_RUN_ID)"
      fi
      # Read again once the oldest has ended: they are taken in turn.
      if ! wait_for over "$(echo "$plan" | jq '.waiting | min')" 0; then
        echo "::warning::the self-hosted runners did not finish their run of the same contents: GitHub's runners instead"
        elsewhere "the self-hosted runners did not answer"
        return
      fi
    done
    if [ -z "$jobs" ]; then
      [ "$SWITCH" != mac ] || post success "passed on the self-hosted runners before with the same contents"
      say passed
      return
    fi
  fi
  local status=self-hosted
  if [ "$SWITCH" = mac ]; then
    status=both
    # Word for word: CI_REPOSITORY posts `macOS` only while the latest one is
    # this, with this run's number (the gate's, which is public), so that a
    # result that comes after the gate has given up decides nothing.
    post pending "asked the self-hosted runners (run $GITHUB_RUN_ID)"
  fi
  local body answer run
  body=$(jq -n --arg commit "$COMMIT" --arg pull "$PULL_REQUEST" --arg asked "$GITHUB_RUN_ID" \
    --arg jobs "$jobs" --arg status "$status" --arg nightly "${NIGHTLY:-}" \
    '{ref: "main", return_run_details: true,
      inputs: ({commit: $commit, "pull-request": $pull, "asked-by": $asked, jobs: $jobs, status: $status} +
        if $nightly == "true" then {nightly: "true"} else {} end)}')
  if ! answer=$(patiently 4000 POST "actions/workflows/$CI_WORKFLOW/dispatches" --data "$body"); then
    if [ -n "$(limited)" ]; then
      echo "::warning::the self-hosted runners could not be asked: GitHub's API took no more calls for over an hour"
    else
      echo "::warning::the self-hosted runners could not be asked (above): renew the secret MACOS_CI_DISPATCH if it has expired, and see that MACOS_CI_REPOSITORY names their repository"
    fi
    elsewhere "the self-hosted runners could not be asked"
    return
  fi
  run=$(echo "$answer" | jq -r '.workflow_run_id // empty' 2> /dev/null || true)
  if [ -z "$run" ]; then
    # Without the run's id in the answer: the newest run of this commit.
    sleep 5
    run=$(patiently 4000 GET "actions/workflows/$CI_WORKFLOW/runs?event=workflow_dispatch&per_page=20" |
      jq -r --arg commit "$COMMIT" '[.workflow_runs[] | select(.display_title | contains($commit))][0].id // empty') || run=""
  fi
  if ! [[ $run =~ ^[0-9]+$ ]]; then
    echo "::warning::the self-hosted run that was asked for was not found"
    elsewhere "the self-hosted run was not found"
    return
  fi
  echo "asked the self-hosted runners for: $jobs (their run's name has: asked by $GITHUB_RUN_ID)"
  {
    echo "### The self-hosted macOS runners"
    echo ""
    echo "Asked them to test \`$COMMIT\` ($jobs). The result comes back as the commit status \`macOS (self-hosted)\`$([ "$SWITCH" = mac ] && echo ' and `macOS`')."
  } >> "${GITHUB_STEP_SUMMARY:-/dev/null}"
  if [ "$SWITCH" = trial ]; then
    say trial
    return
  fi
  seen=$SECONDS
  if ! wait_for taken "$run" "$run"; then
    echo "::warning::the self-hosted runners did not take the run in $(((SECONDS - began) / 60)) minutes, and were last seen at work on another $(((SECONDS - seen) / 60)) minutes ago: GitHub's runners instead"
    patiently 600 POST "actions/runs/$run/cancel" -o /dev/null || echo "::warning::the self-hosted run could not be cancelled"
    elsewhere "the self-hosted runners did not answer"
    return
  fi
  echo "a self-hosted runner took the run after $((SECONDS - began)) s"
  say mac
}

# a_job_failed: whether a job of this run failed. 0: yes; 1: no; 2: no answer.
# For HOSTED other than success and failure: the result of a called workflow
# is `abandoned` as soon as one of its jobs got no runner in time, also when
# others ran and failed. (Where `hosted` ran, `ask` has passed: a job that
# failed is one of macos.yml's.)
a_job_failed() {
  local failed
  failed=$(curl -fsS --retry 3 -H "Authorization: Bearer $STATUS_TOKEN" \
    -H 'Accept: application/vnd.github+json' -H "$api_version" \
    "https://api.github.com/repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/jobs?per_page=100" |
    jq '[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name] | length') || return 2
  [[ $failed =~ ^[0-9]+$ ]] || return 2
  [ "$failed" -gt 0 ]
}

result() {
  local failed=0
  [[ $COMMIT =~ ^[0-9a-f]{40}$ ]] || { echo "::error::not a commit: $COMMIT"; exit 1; }
  case $SWITCH in
    mac | hosted | off) ;;
    *)
      echo "MACOS_CHECKS is '$SWITCH': no macOS status"
      return
      ;;
  esac
  if [ "$PATH_TAKEN" = unaffected ]; then
    post success "nothing that the macOS jobs read changed"
  elif [ "$SWITCH" = off ] || [ "$PATH_TAKEN" = off ]; then
    post success "not checked: the macOS checks are switched off (MACOS_CHECKS)"
  elif [ "$PATH_TAKEN" = hosted ]; then
    # Only `success` passes. For the rest, the jobs say whether one failed.
    case $HOSTED in
      success) post success "passed on GitHub's macOS runners" ;;
      failure) post failure "failed on GitHub's macOS runners" ;;
      *)
        a_job_failed || failed=$?
        [ "$failed" -ne 2 ] || echo "::warning::the jobs of this run could not be read: whether one failed is not known"
        if [ "$failed" -eq 0 ]; then
          post failure "failed on GitHub's macOS runners"
        elif [ "$HOSTED" = cancelled ]; then
          echo "the hosted run was cancelled: macOS left as it is"
        else
          post error "GitHub's macOS runners did not run every job ($HOSTED)"
        fi
        ;;
    esac
  elif [ "$PATH_TAKEN" = mac ]; then
    echo "the self-hosted runners took the run: their repository posts macOS"
  elif [ "$PATH_TAKEN" = passed ]; then
    echo "nothing was left to test: ask has posted macOS"
  elif [ "$ASK" = cancelled ]; then
    echo "the gate was cancelled while it waited: a newer commit asks, and macOS is left as it is"
  elif [ "$ASK" != success ] && [ "$ASK" != skipped ]; then
    post error "the gate could not ask for the macOS checks ($ASK)"
  fi
}

case ${1:-} in
  ask) ask ;;
  result) result ;;
  *)
    echo "usage: scripts/macos-gate.sh ask|result" >&2
    exit 2
    ;;
esac
