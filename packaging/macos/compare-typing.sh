#!/bin/bash
# Not for main. Types the same word into Chrome again and again with two
# builds of tsubame by turns, on one runner in one run, and counts the keys
# on their way: handed to an application by macOS, come to the input
# method, seen by the page.
#
#   compare-typing.sh <folder with old/ and new/> <evidence folder>
#
# TRY_MINUTES: how long. TRY_FIRST: old or new, which begins.
# TRY_ROUNDS: rounds in a block: into a Chrome just opened, the same with
# Chrome stopped for a moment in the word, the same with the disk's cache
# thrown away and the processors busy, into one open already, the same with
# Chrome stopped for a moment in the word, and with the input method
# stopped, and into a copy of Chrome that was never opened before.
# TRY_SEED: a number; when and how long they are stopped is the same for
# both builds.
set -u
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "for a runner of CI alone: it removes the user's data of tsubame"; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
builds=$(cd "$1" && pwd)
evidence=$2
mkdir -p "$evidence"
evidence=$(cd "$evidence" && pwd)
minutes=${TRY_MINUTES:-30} first=${TRY_FIRST:-old} seed=${TRY_SEED:-1}
read -r fresh fresh_stopped cold warm app_stopped im_stopped copies <<< "${TRY_ROUNDS:-3 5 3 6 14 8 0}"
copies=${copies:-0}
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
own="$HOME/Library/Input Methods/tsubame.app"
tools=$(mktemp -d /tmp/typing.XXXXXX)
results="$evidence/results.tsv"
log="$evidence/log.txt"
: > "$log"
printf 'n\tblock\tbuild\tkind\tload\tfrom\tto\tresult\tstopped\ttitle\n' > "$results"

wait_for() {
  local end=$((SECONDS + ($1 + 9) / 10 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}
clock() { perl -MPOSIX -MTime::HiRes=time -e '$t = time; printf "%s.%03d\n", strftime("%Y-%m-%d %H:%M:%S", localtime $t), ($t - int $t) * 1000'; }

echo "--- tools"
sw_vers | tr '\n' ' '
echo "$(sysctl -n hw.ncpu) processors"
for tool in tis type-keys ax count-keys; do
  swiftc -O -swift-version 5 "$here/$tool.swift" -o "$tools/$tool" || exit 1
done
title() { "$tools/ax" title com.google.Chrome 2> /dev/null | sed 's/ - Google Chrome.*$//'; }
front_is() { [ "$("$tools/ax" front)" = "$1" ]; }
running() { pgrep -x tsubame > /dev/null; }

echo "--- install and enable"
"$here/install.sh" "$builds/$first/tsubame.app" > "$evidence/install.txt" 2>&1 || { cat "$evidence/install.txt"; exit 1; }
"$tools/tis" register "$installed"
enabled() { "$tools/tis" list "$TSUBAME_BUNDLE_ID" | grep -q "^$TSUBAME_BUNDLE_ID mode=- enabled=true"; }
allow() { "$tools/ax" press com.apple.systempreferences Allow 2> /dev/null; }
ask_to_enable() {
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID"
  sleep 1
  wait_for 100 allow && wait_for 100 enabled
}
if ! ask_to_enable; then
  killall "System Settings" 2> /dev/null
  sleep 2
  if ! ask_to_enable; then
    # As ci-typing.sh does: the same bundle in the user's Library.
    mkdir -p "$HOME/Library/Input Methods"
    ditto "$builds/$first/tsubame.app" "$own"
    "$tools/tis" register "$own"
    killall "System Settings" 2> /dev/null
    sleep 2
    ask_to_enable || { echo "the input method could not be enabled"; exit 1; }
  fi
fi
for mode in Japanese Roman; do "$tools/tis" enable "$TSUBAME_BUNDLE_ID.$mode"; done
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
killall "System Settings" 2> /dev/null
"$tools/tis" current
xattr -dr com.apple.quarantine "/Applications/Google Chrome.app" 2> /dev/null ||
  sudo -n xattr -dr com.apple.quarantine "/Applications/Google Chrome.app"
plutil -extract CFBundleShortVersionString raw -o - "/Applications/Google Chrome.app/Contents/Info.plist" | sed 's/^/Chrome /'
"$tools/count-keys" > "$evidence/handed.txt" 2>&1 &
counter=$!

# The page of ci-typing.sh, which also takes away what was committed, and
# has in its title how many words it had, the last one and how many key
# presses it saw for it. Escape with nothing composed begins anew.
page="$tools/page.html"
cat > "$page" << 'PAGE'
<!doctype html>
<meta charset="utf-8">
<title>typing</title>
<textarea id="text" rows="4" cols="40" autofocus></textarea>
<script>
const text = document.getElementById("text");
let composing = false, words = 0, last = "", saw = 0, downs = 0;
const show = () => {
  document.title = "typing: " + words + "|" + last + "|" + saw + "|" + text.value + (composing ? " (composing)" : "");
};
text.addEventListener("keydown", (event) => {
  downs++;
  if (event.key === "Escape" && !event.isComposing && event.keyCode !== 229) { text.value = ""; downs = 0; last = "-"; show(); }
});
text.addEventListener("compositionstart", () => { composing = true; show(); });
text.addEventListener("compositionend", () => {
  composing = false;
  setTimeout(() => { words++; last = text.value; saw = downs; text.value = ""; downs = 0; show(); }, 100);
});
text.addEventListener("input", show);
text.focus();
show();
</script>
PAGE
page_ready() { title | grep -q '^typing:'; }
words() { title | sed -n 's/^typing: \([0-9]*\)|.*/\1/p'; }

profile="$tools/chrome"
open_chrome() {
  rm -rf "$profile"
  open -na "${1:-Google Chrome}" --args --no-first-run --no-default-browser-check \
    --user-data-dir="$profile" "$page" > /dev/null 2>&1 &
  wait_for 200 front_is com.google.Chrome || echo "    Chrome is not in front: $("$tools/ax" front)"
  wait_for 200 page_ready || { echo "    the page is not there: $(title)"; return 1; }
  if ! wait_for 50 running; then
    echo "    the input method is not running: another source and back"
    "$tools/tis" select com.apple.keylayout.US
    open -a Finder
    sleep 1
    "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
    open -a "Google Chrome"
    wait_for 100 front_is com.google.Chrome
    wait_for 200 running || { echo "    it is still not running"; return 1; }
  fi
  sleep 1
}
no_chrome() { ! pgrep -f "user-data-dir=$profile" > /dev/null; }
close_chrome() {
  pkill -f "user-data-dir=$profile"
  wait_for 50 no_chrome || pkill -9 -f "user-data-dir=$profile"
  wait_for 50 no_chrome
}
workers=""
busy() {
  local _
  for _ in $(seq $((8 * $(sysctl -n hw.ncpu)))); do
    yes > /dev/null &
    workers="$workers $!"
  done
}
free() {
  # `wait` with nothing named would wait for the key counter too.
  [ -n "$workers" ] || return 0
  kill $workers 2> /dev/null
  wait $workers 2> /dev/null
  workers=""
}

n=0 failures=0
# stop_for_a_moment <pid>: stops it 0.1 to 1.2 s from now for 0.3 to 1.8 s.
stopper="" stopped=-
stop_for_a_moment() {
  local after=$((100 + RANDOM % 1100)) long=$((300 + RANDOM % 1500))
  stopped="$after+$long"
  (
    sleep "$(awk -v t="$after" 'BEGIN { print t / 1000 }')"
    kill -STOP "$1"
    sleep "$(awk -v t="$long" 'BEGIN { print t / 1000 }')"
    kill -CONT "$1"
  ) &
  stopper=$!
}
# round <kind> <load>: one word. fresh: as ci-typing.sh types into Chrome,
# with its pauses, a picture and questions between; warm: all keys in a row.
round() {
  local from to had got result now
  n=$((n + 1))
  had=$(words)
  stopped=- stopper=""
  from=$(clock)
  case "$1 $2" in
    *" app-stopped") stop_for_a_moment "$(pgrep -o -f "user-data-dir=$profile")" ;;
    *" im-stopped") stop_for_a_moment "$(pgrep -x tsubame | head -n 1)" ;;
  esac
  "$tools/type-keys" nihongo
  if [ "$1" = fresh ]; then
    sleep 1
    screencapture -x "$tools/now.png"
    title > /dev/null
    "$tools/type-keys" space
    sleep 1
    title > /dev/null
    "$tools/type-keys" return
  else
    "$tools/type-keys" space return
  fi
  [ -z "$stopper" ] || wait "$stopper"
  more() { got=$(words); [ -n "$got" ] && [ "$got" -gt "${had:-0}" ]; }
  if wait_for 100 more; then :; fi
  now=$(title)
  to=$(clock)
  case "$now" in
    "typing: "*"|日本語|"*"|") result=whole ;;
    *) result=not ;;
  esac
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$n" "$block" "$label" "$1" "$2" "$from" "$to" "$result" "$stopped" "$now" >> "$results"
  [ "${TRY_SAY:-}" = 1 ] && echo "    $(date +%T) round $n, $label, $1, $2 $stopped: $result: $now"
  if [ "$result" = not ]; then
    failures=$((failures + 1))
    echo "    round $n, $label, $1, $2 $stopped: $now"
    if [ "$failures" -le 12 ]; then
      cp "$tools/now.png" "$evidence/not-whole-$n.png" 2> /dev/null
      sleep 2
      log show --start "${from%.*}" --style compact \
        --predicate '(process == "tsubame" OR process == "Google Chrome") AND (sender == "InputMethodKit" OR sender == "HIToolbox" OR eventMessage BEGINSWITH "tsubame: ")' \
        > "$evidence/not-whole-$n.txt" 2> /dev/null
    fi
    "$tools/type-keys" escape escape escape escape
    sleep 0.5
  fi
}

# swap <label>: the other build in both places it is installed in, a new
# host and a new input method, and no data of the user's from before.
place() {
  local as=$1 to=$2 from=$3
  $as rm -rf "$to.next"
  $as ditto "$from/Contents" "$to.next"
  $as rm -rf "$to/Contents"
  $as mv "$to.next" "$to/Contents"
}
host_ready() { "$installed/Contents/MacOS/tsubame-host" status --mach-service "$TSUBAME_HOST_LABEL" 2> /dev/null | grep -q 'neural lane  *ready'; }
swap() {
  label=$1
  launchctl bootout "gui/$(id -u)/$TSUBAME_HOST_LABEL" 2> /dev/null
  "$tools/tis" select com.apple.keylayout.US
  pkill -x tsubame
  rm -rf "$HOME/Library/Application Support/tsubame"
  place sudo "$installed" "$builds/$label/tsubame.app"
  sudo chown -R root:wheel "$installed"
  [ -d "$own" ] && place "" "$own" "$builds/$label/tsubame.app"
  codesign --verify --strict "$installed" || echo "    the signature does not verify"
  "$here/agent.sh" install > "$tools/agent.txt" 2>&1 || cat "$tools/agent.txt"
  "$installed/Contents/MacOS/tsubame-host" status --mach-service "$TSUBAME_HOST_LABEL" > /dev/null 2>&1
  wait_for 200 host_ready || echo "    the host is not ready with its neural lane"
  open -a Finder
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
  sleep 1
}

if [ "$first" = old ]; then turns="old new new old new old old new"; else turns="new old old new old new new old"; fi
# The minutes count from here: the setup takes 2 to 5 of its own.
end=$((SECONDS + minutes * 60))
block=0
while [ "$SECONDS" -lt "$end" ]; do
  for label in $turns; do
    # Whole pairs only.
    [ $((block % 2)) -eq 0 ] && [ "$SECONDS" -ge "$end" ] && break
    block=$((block + 1))
    began=$(clock) at=$SECONDS
    swap "$label"
    # The same moments for both builds of a pair.
    RANDOM=$(((block + 1) / 2 * 100 + seed))
    # One round that is not compared: the first of a new process.
    if open_chrome; then round first idle; fi
    close_chrome
    for ((r = 0; r < fresh; r++)); do
      if open_chrome; then round fresh idle; fi
      close_chrome
    done
    for ((r = 0; r < fresh_stopped; r++)); do
      if open_chrome; then round fresh app-stopped; fi
      close_chrome
    done
    for ((r = 0; r < cold; r++)); do
      sudo purge
      busy
      if open_chrome; then round fresh cold; fi
      free
      close_chrome
    done
    for ((r = 0; r < copies; r++)); do
      # New files: macOS has not looked at them yet, as on a new machine.
      copy="$tools/copy-$n"
      mkdir -p "$copy"
      cp -cR "/Applications/Google Chrome.app" "$copy/"
      sudo purge
      if open_chrome "$copy/Google Chrome.app"; then round fresh new-copy; fi
      close_chrome
      rm -rf "$copy"
    done
    if [ $((warm + app_stopped + im_stopped)) -gt 0 ] && open_chrome; then
      round first idle
      for ((r = 0; r < warm; r++)); do round warm idle; done
      for ((r = 0; r < app_stopped; r++)); do round warm app-stopped; done
      for ((r = 0; r < im_stopped; r++)); do round warm im-stopped; done
    fi
    close_chrome
    sleep 1
    log show --start "${began%.*}" --style compact \
      --predicate 'process == "tsubame" AND eventMessage BEGINSWITH "tsubame: "' >> "$log" 2> /dev/null
    echo "block $block, $label: $((SECONDS - at)) s, $n rounds so far, $failures not whole"
  done
done
kill "$counter" 2> /dev/null
echo "--- counted"
python3 -I "$here/compare-count.py" "$evidence"
exit 0
