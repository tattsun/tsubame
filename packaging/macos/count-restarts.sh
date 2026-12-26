#!/bin/bash
# Not for main. Ends the input method again and again and looks when macOS
# starts it again: when another application's window opens right after, as
# in ci-typing.sh's step "a host whose answer comes late" (`window`), and
# when the user goes on in the same window (`keys`) or goes to another
# application and back (`back`).
#
#   count-restarts.sh <evidence folder> <minutes> <kinds, by turns...>
set -u
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "for a runner of CI alone"; exit 2; }
evidence=$1 minutes=$2
shift 2
kinds=("$@")
here=$(cd "$(dirname "$0")" && pwd)
. "$here/trial-session.sh"
results="$evidence/results.tsv"
printf 'n\tkind\tsignal\tcame_back_ms\tthen\ttext\n' > "$results"

state=""
has() { grep -qxF "$1" "$state" 2> /dev/null; }
window() { # <number>
  state="$tools/probe-$1.txt"
  open -n "$probe" --args "$state"
  wait_for 100 has "key=true" || echo "    $1: its window did not become the key window"
}
close_windows() { pkill -f "$tools/probe-" 2> /dev/null; }
host_process() {
  launchctl print "gui/$(id -u)/$TSUBAME_HOST_LABEL" 2> /dev/null | awk '$1 == "pid" { print $3; exit }'
}
# back_after <from, ms> <tenths of a second>: prints how long after <from>
# it was back, or "never".
back_after() {
  if wait_for "$2" running; then echo $(($(ms) - $1)); else echo never; fi
}
# keep_log <name>: what the system logged of the last seconds.
keep_log() {
  log show --last "$2s" --style compact --predicate 'process == "imklaunchagent" OR process == "text-probe" OR
    process == "TextInputMenuAgent" OR process == "TextInputSwitcher" OR process == "tsubame" OR
    ((process == "launchd" OR process == "runningboardd" OR process == "lsd" OR process == "launchservicesd" OR process == "syspolicyd" OR
      process == "WindowServer" OR process == "ReportCrash" OR process == "tccd" OR process == "amfid") AND eventMessage CONTAINS[c] "inputmethod")' 2> /dev/null |
    gzip > "$evidence/log-$1.txt.gz"
}
# recover: what brings it back, once it did not come for 15 s: by turns the
# keys or the waiting first.
recover() {
  local from out=""
  from=$(ms)
  if [ $((lost % 2)) -eq 1 ]; then
    sleep 30
    running && { echo "by itself, within 30 s more"; return; }
    out="not by itself in 30 s more; "
  fi
  "$tools/type-keys" a
  wait_for 50 running && { echo "${out}by a key, $(($(ms) - from)) ms"; return; }
  open -a Finder
  sleep 1
  open "$probe"
  wait_for 50 running && { echo "${out}not by a key; by Finder and back"; return; }
  "$tools/tis" select com.apple.keylayout.US
  sleep 0.5
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
  wait_for 50 running && { echo "${out}not by a key, nor Finder and back; by another input source and back"; return; }
  window "$n-again"
  wait_for 100 running && { echo "${out}not by a key, Finder and back, nor another input source; by a new application"; return; }
  echo "${out}by none of: a key, Finder and back, another input source, a new application"
}

agent_pid() { pgrep -x imklaunchagent; }
since_reset=0 resets=0
reset_agent() {
  local before try
  before=$(agent_pid)
  close_windows
  pkill -x tsubame
  wait_for 50 not_running
  launchctl kickstart -k "gui/$(id -u)/com.apple.imklaunchagent" 2> /dev/null || killall imklaunchagent
  sleep 1
  since_reset=0 resets=$((resets + 1))
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
  for try in 1 2 3; do
    window "reset$resets-$try"
    if wait_for 100 running; then
      [ "$resets" -gt 2 ] || echo "    the agent was started again: ${before:-none} before, $(agent_pid) now; tsubame came at try $try"
      return 0
    fi
    "$tools/tis" select com.apple.keylayout.US > /dev/null 2>&1
    sleep 0.5
    "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
  done
  echo "    reset $resets: tsubame did not come (the agent: ${before:-none} before, $(agent_pid) now)"
  return 1
}
bad_resets=0
end=$((SECONDS + minutes * 60)) n=0 lost=0
window first
wait_for 200 running || echo "it is not running at first"
sleep 1
while [ "$SECONDS" -lt "$end" ]; do
  if [ "$since_reset" -ge 7 ]; then
    if reset_agent; then bad_resets=0; else
      bad_resets=$((bad_resets + 1))
      [ "$bad_resets" -lt 4 ] || { echo "the agent could not be started again: ended early"; break; }
      since_reset=7
      continue
    fi
  fi
  since_reset=$((since_reset + 1))
  n=$((n + 1))
  kind=${kinds[$((n % ${#kinds[@]}))]}
  signal=TERM then=- text=-
  host=""
  case $kind in
    race) # the new window comes up while the input method ends
      delay=$(((n * 37) % 460))
      signal="TERM@$delay"
      window "$n" &
      opening=$!
      perl -e 'select undef, undef, undef, shift() / 1000' "$delay"
      from=$(ms)
      old=$(pgrep -x tsubame)
      pkill -x tsubame
      wait "$opening"
      state="$tools/probe-$n.txt"
      again() { local now; now=$(pgrep -x tsubame); [ -n "$now" ] && [ "$now" != "$old" ]; }
      "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
      if wait_for 30 again; then back=$(($(ms) - from)); else
        # The window may have had the input method before it ended: then
        # macOS starts it for the next key.
        "$tools/type-keys" n
        if wait_for 120 again; then back="$(($(ms) - from)), after a key"; else back=never; fi
      fi
      ;;
    window) # as ci-typing.sh does
      host=$(host_process)
      [ -z "$host" ] || kill -STOP "$host"
      pkill -x tsubame
      wait_for 50 not_running || echo "    $n: it did not end"
      from=$(ms)
      window "$n"
      "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
      back=$(back_after "$from" 150)
      sleep 0.3
      [ -z "$host" ] || kill -CONT "$host"
      ;;
    keys | back)
      close_windows
      window "$n"
      wait_for 100 running || echo "    $n: it was not running before"
      sleep 1.5
      # As a crash, every other time.
      [ $((n % 4)) -lt 2 ] || signal=SEGV
      pkill -"$signal" -x tsubame
      wait_for 50 not_running || echo "    $n: it did not end"
      from=$(ms)
      if [ "$kind" = keys ]; then
        back=$(back_after "$from" 20)
        [ "$back" = never ] || back="$back, before any key"
        "$tools/type-keys" nihongo
        if [ "$back" = never ]; then back=$(back_after "$from" 130); fi
      else
        open -a Finder
        sleep 1
        open "$probe"
        back=$(back_after "$from" 150)
      fi
      sleep 1.5
      text=$(sed -n 's/^text=//p' "$state" | head -n 1)
      # And a word typed after that.
      "$tools/type-keys" nihongo space return
      sleep 0.7
      text="$text > $(sed -n 's/^text=//p' "$state" | head -n 1)"
      ;;
  esac
  if [ "$back" = never ]; then
    lost=$((lost + 1))
    "$tools/ax" windows > "$evidence/windows-$n.txt" 2>&1
    "$tools/tis" current >> "$evidence/windows-$n.txt" 2>&1
    cat "$state" >> "$evidence/windows-$n.txt" 2>/dev/null
    keep_log "$n-lost" 25
    zcat < "$evidence/log-$n-lost.txt.gz" |
      grep -E "imklaunchagent.*(IMDiedCallback|died too many times|LaunchInputMethod|LAUNCH:|IMKXPCEndpoint|IMKLaunchAgent)" |
      tail -n 14 | cut -c12-220 | sed 's/^/      /'
    since_reset=7
    then=$(recover)
    keep_log "$n-lost-then" 60
    echo "$n $kind: NOT BACK in 15 s; $then"
  elif [ "$n" -le 6 ]; then
    keep_log "$n-back" 8
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$n" "$kind" "$signal" "$back" "$then" "$text" >> "$results"
  case $kind in window | race)
    # Apart, so that macOS does not take it for one that ends all the time.
    sleep "${APART:-0}"
    close_windows
    [ "$kind" = window ] || window "front$n"
    running || wait_for 100 running || echo "    $n: not running before the next round" ;;
  esac
done
close_windows
log show --last 40m --style compact --predicate 'process == "imklaunchagent"' 2> /dev/null | gzip > "$evidence/agent.txt.gz"
zcat < "$evidence/agent.txt.gz" | grep -c "died too many" | sed "s/^/macOS stopped it for ending too often: /"
echo "--- $n rounds, $lost of them not back in 15 s"
grep -c . "$results"
awk -F'\t' 'NR > 1 { sub(/@.*/, "", $3); k = $2 " " $3; c[k]++; if ($4 == "never") l[k]++; else { split($4, a, ","); v = a[1] + 0; s[k] += v; if (v > m[k]) m[k] = v } }
  END { for (k in c) printf "%s: %d rounds, %d never; mean %d ms, longest %d ms\n", k, c[k], l[k], s[k] / (c[k] - l[k] ? c[k] - l[k] : 1), m[k] }' "$results"
grep -vE "	(window|race)	" "$results" | head -60; grep "	race	" "$results" | cut -f 3,4 | sort -t @ -k 2 -n | tr "\n" " " | cut -c1-9000
