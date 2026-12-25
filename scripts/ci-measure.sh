#!/usr/bin/env bash
# One measurement of the neural lane, as a job of quality.yml runs it: alone
# on its runner, with the programs, the dictionary and the sets the job
# `build` made (docs/ci.md, "The measuring jobs").
#
#     scripts/ci-measure.sh <measurement>
#
# from the directory that holds target/release/ and data/. What it prints
# goes to results/<file>.txt, which scripts/ci-thresholds.py reads.
#
# Two rules for changing what is measured:
#
# * A timing has the runner to itself: a job runs its measurements one after
#   the other, and only accuracy, which does not depend on speed, side by
#   side.
# * What is compared with each other is measured on one runner: runners
#   differ by more than most changes do.
#
# The held-out half of the evaluation set has no place here: it is a job of
# its own, on pushes to main only (scripts/check-workflows.py).
set -euo pipefail

tsubame=target/release/tsubame
ajimee=data/ajimee/evaluation_items.json
dev=data/eval/knbc-dev.json
mkdir -p results

# ----- in one process -----------------------------------------------------------

in_process_accuracy() {
  "$tsubame" bench accuracy --data "$ajimee" \
    --summary --dump ajimee-dictionary.tsv > /dev/null
  "$tsubame" bench accuracy --data "$ajimee" \
    --neural --baseline ajimee-dictionary.tsv --fail-under 78 | tee results/neural-ajimee.txt
  "$tsubame" bench accuracy --data "$dev" \
    --summary --dump dev-dictionary.tsv > /dev/null
  "$tsubame" bench accuracy --data "$dev" \
    --neural --baseline dev-dictionary.tsv --fail-under 53 | tee results/neural-knbc-dev.txt
  # The same loop with a stand-in for the model that always prefers a
  # reference answer: how many sentences the lattice can write at all.
  "$tsubame" bench accuracy --data "$ajimee" \
    --oracle --summary | tee results/neural-oracle-ajimee.txt
  "$tsubame" bench accuracy --data "$dev" \
    --oracle --summary | tee results/neural-oracle-knbc-dev.txt
}

# Time to the verified result, cache reuse, and at the end the display
# simulation: the presets of the display policy with the model at the speed
# that is built into `tsubame bench` (--model-pass-ms and --model-token-ms).
in_process_typing() {
  "$tsubame" bench typing --data "$ajimee" \
    --neural --items 60 --cache-items 15 --paced-items 10 | tee results/neural-typing.txt
}

# ----- through the engine host ----------------------------------------------------

# Start-up, memory, key to verified result, contention, with the host's own
# settings: half the processors, 500 ms per verification.
typing() {
  "$tsubame" bench typing --data "$ajimee" \
    --through-host --items 60 --paced-items 8 --starts 3 --loads 0,2,3,4 | tee results/host-typing.txt
}

# The same with one and with four inference threads, and with the host's own
# number at the same length, so that the three compare on one runner.
threads() {
  local threads
  "$tsubame" bench typing --data "$ajimee" \
    --through-host --items 20 --paced-items 5 --starts 1 --loads 0,4 | tee results/host-typing-own.txt
  for threads in 1 4; do
    "$tsubame" bench typing --data "$ajimee" \
      --through-host --threads "$threads" --items 20 --paced-items 5 --starts 1 \
      --loads 0,4 | tee "results/host-typing-$threads.txt"
  done
}

# Live conversion typed through the host in real time, as a frontend does:
# the policy with fixed time constants and no bursts, and as shipped, which
# adapts; by an exact and an editing typist; and what a key costs with live
# conversion off and on.
live() {
  "$tsubame" bench typing --data "$ajimee" \
    --through-host --live --paced-items 6 --pace 120 | tee results/host-live.txt
}

# Accuracy through the host against accuracy in one process, item by item:
# the same model, the same loop, the same thread count, no time limit. The
# pair runs side by side; the times it prints are not to be read.
pair() {
  local name=$1 data=$2 floor=$3 in_process differing
  "$tsubame" bench accuracy --data "$data" --neural --threads 2 --summary \
    --dump "$name-in-process.tsv" > "$name-in-process.txt" &
  in_process=$!
  "$tsubame" bench accuracy --data "$data" --through-host --threads 2 \
    --dump "$name-through-host.tsv" --fail-under "$floor" > "results/host-accuracy-$name.txt"
  wait "$in_process"
  # The same text for every item?
  differing="$(paste <(cut -f1,8 "$name-in-process.tsv") <(cut -f1,8 "$name-through-host.tsv") \
    | awk -F'\t' 'NR > 1 && $2 != $4' | wc -l)"
  {
    echo
    echo "in one process: $(grep '^top-1 accuracy' "$name-in-process.txt")"
    echo "items whose first candidate differs between the two: $differing"
  } >> "results/host-accuracy-$name.txt"
  cat "results/host-accuracy-$name.txt"
  if [ "$differing" != 0 ]; then
    echo "error: the host's results differ from the in-process ones" >&2
    exit 1
  fi
}

# The candidates that no dictionary lists (docs/special-conversions.md):
# number forms, dates, symbols, a postal code, and numbers in digits that
# the model asks for. The whole list of every reading, through the host and
# in one process, with the same model and the same moment for both (`--now`;
# otherwise the host has the system's clock and the benchmark none). The
# readings and the candidate each must offer among the first ten were
# written for tsubame.
special() {
  local data=crates/tsubame-cli/benchdata/special-readings.json now=2026-12-10T13:05 in_process differing
  "$tsubame" bench accuracy --data "$data" --now "$now" --neural --threads 2 --summary \
    --dump special-in-process.tsv > special-in-process.txt &
  in_process=$!
  "$tsubame" bench accuracy --data "$data" --now "$now" --through-host --threads 2 \
    --dump special-through-host.tsv > results/host-accuracy-special.txt
  wait "$in_process"
  differing="$(paste <(cut -f1,12 special-in-process.tsv) <(cut -f1,12 special-through-host.tsv) \
    | awk -F'\t' 'NR > 1 && $2 != $4' | wc -l)"
  {
    echo
    echo "in one process: $(grep '^top-1 accuracy' special-in-process.txt)"
    echo "in one process: $(grep '^top-10 accuracy' special-in-process.txt)"
    echo "readings whose list of candidates differs between the two: $differing"
  } >> results/host-accuracy-special.txt
  cat results/host-accuracy-special.txt
  paste <(cut -f1,7,12 special-in-process.tsv) <(cut -f12 special-through-host.tsv) \
    | awk -F'\t' 'NR > 1 && $3 != $4 { print "differs: " $2 "\n  in one process:   " $3 "\n  through the host: " $4 }'
  if [ "$differing" != 0 ]; then
    echo "error: the host's candidate lists differ from the in-process ones" >&2
    exit 1
  fi
  # Every reading offers what it is there for among the first ten.
  if ! grep -q '^top-10 accuracy *100\.0%' results/host-accuracy-special.txt; then
    echo "error: a special candidate is missing from the first ten" >&2
    exit 1
  fi
}

# Learning and verification together. Three hosts at a time, one inference
# thread each.
learning() {
  "$tsubame" bench learning --data "$dev" \
    --through-host --jobs 3 --threads 1 | tee results/host-learning.txt
}

# Recovery from wrong commits (docs/learning.md, "Wrong commits"): a user of
# its own for every sentence and case types it with live conversion on, in
# real time, commits something wrong once and then what they meant. Choices
# over a right display on the IT sentences and AJIMEE-Bench, wrong displays
# committed as shown on AJIMEE-Bench and KNB dev. Three hosts at a time, one
# inference thread each.
recover() {
  local name=$1
  shift
  "$tsubame" bench learning --recover --through-host --jobs 3 --threads 1 "$@" \
    | tee "results/host-recovery-$name.txt"
}

case "${1:-}" in
  in-process-accuracy) in_process_accuracy ;;
  in-process-typing) in_process_typing ;;
  typing) typing ;;
  threads) threads ;;
  live) live ;;
  accuracy-dev) pair dev "$dev" 53 ;;
  accuracy-ajimee) pair ajimee "$ajimee" 78; special ;;
  learning) learning ;;
  recovery-it) recover it --data crates/tsubame-cli/benchdata/it-loanwords.json ;;
  recovery-ajimee) recover ajimee --data "$ajimee" --items 60 ;;
  recovery-dev) recover dev --data "$dev" --items 80 --cases accepted ;;
  *) echo "usage: scripts/ci-measure.sh <measurement>; see the end of this file" >&2; exit 2 ;;
esac
