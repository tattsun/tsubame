#!/bin/bash
# CI, on a macOS runner: installs tsubame.app with install.sh (into
# /Library, owned by root, as a tester would), enables and selects it for
# the runner's user, and types through it: into TextEdit, into text-probe (a
# window of its own that writes down what it holds, the marked text and
# the candidate window included), into Terminal, Safari and, if the
# runner has it, Google Chrome:
#
#   ci-typing.sh <tsubame.app> <evidence folder>
#
# Posting keys needs the permission to post events (type-keys says if it
# lacks it); answering System Settings and reading TextEdit's text, the
# Accessibility permission (ax says if it lacks it). Nothing here sends
# Apple events: for a program without the permission to, the system asks
# the user, and on a runner nobody answers (osascript gives up after two
# minutes, error -1712).
#
# Changes the user's input methods and launch agents: for CI runners only.
# Exit status 0 only if every application ends up with the converted
# text, the candidate window opens under the phrase in text-probe, 英数
# and かな switch Japanese input off and on there, Up from the first
# candidate goes to the block of character forms at the bottom of the list
# and Return commits the one chosen there, a window that is slow
# to say where the text is while it handles a key gets every key, one
# that answers with values that cannot be does not end the input method,
# one with secure input on gets every key as it was typed, with nothing
# composed or learned, and of two that type into the input method
# themselves, the one in App Sandbox has nothing learned or suggested and
# the one outside it has what it typed learned, 設定を開く… in the
# input menu opens the settings app of the bundle the input method runs
# from, started by Launch Services (its parent is launchd), and a new
# input method process whose host answered it late composes every key
# typed seconds later. What the candidate window selects is checked
# against the host's dictionary: the test one, or another (Mozc's).
#
# TSUBAME_CLI: the command-line tool, for the host's counts of what it
# learned (without it they are not compared).
# TSUBAME_INSTALLED=1: the bundle is in /Library already, put there by the
# signed installer package (release.yml's macos-try,
# ci-try-release.sh), and is not installed again: <tsubame.app> is the
# installed one.
set -uo pipefail

app=$1
evidence=$2
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
tools=$(mktemp -d /tmp/tsubame-typing.XXXXXX)
state="$tools/probe.txt"

step() { echo "--- $*"; }
# wait_for <tenths of a second> <command...>: until the command succeeds,
# for that long (to the second) however long each try takes.
wait_for() {
  local end=$((SECONDS + ($1 + 9) / 10 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}
probe_has() { grep -qxF "$1" "$state" 2> /dev/null; }
# Set to 1 if install.sh's pattern for the input method's process does not
# find it.
in_process_name=0
process_unchecked=0
im_program=""
running() { pgrep -x tsubame > /dev/null; }
shot() { screencapture -x "$evidence/$1.png" || true; }
show() {
  echo "    text-probe:"
  sed 's/^/      /' "$state" 2> /dev/null || echo "      (nothing written)"
}

step "install"
if [ "${TSUBAME_INSTALLED:-}" = 1 ]; then
  [ "$app" = "$installed" ] || { echo "with TSUBAME_INSTALLED=1, the bundle is $installed, not $app"; exit 1; }
  [ -d "$installed" ] || { echo "nothing is installed at $installed"; exit 1; }
  echo "installed already, by the package"
else
  # A copy with the mark a browser's download gets is refused (macOS would
  # not start a build signed ad hoc with it), before anything is copied.
  marked=$(mktemp -d)/tsubame.app
  ditto "$app" "$marked"
  xattr -w com.apple.quarantine "0083;00000000;Safari;" "$marked"
  if "$here/install.sh" "$marked" > "$evidence/install-marked.txt" 2>&1; then
    echo "install.sh took a copy with the quarantine mark"
    cat "$evidence/install-marked.txt"
    exit 1
  fi
  grep -q "mark of a browser's download" "$evidence/install-marked.txt" || {
    echo "install.sh refused the marked copy for another reason:"
    cat "$evidence/install-marked.txt"
    exit 1
  }
  rm -rf "$(dirname "$marked")"
  echo "  a copy with the quarantine mark is refused"
  # The bundle CI built was not downloaded, so it has no quarantine mark.
  "$here/install.sh" "$app" || exit 1
fi
stat -f '%Su:%Sg %Sp %N' "$installed" "$TSUBAME_LAUNCH_AGENTS/$TSUBAME_HOST_LABEL.plist"
plutil -extract TsubameHostCodeHash raw -o - "$installed/Contents/Info.plist" |
  sed 's/^/the host'"'"'s code hash the input method requires: /'

step "tools"
for tool in tis type-keys ax; do
  swiftc -O -swift-version 5 "$here/$tool.swift" -o "$tools/$tool"
done
probe="$tools/text-probe.app"
mkdir -p "$probe/Contents/MacOS"
swiftc -O -swift-version 5 "$here/text-probe.swift" -o "$probe/Contents/MacOS/text-probe"
cat > "$probe/Contents/Info.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>$TSUBAME_BUNDLE_ID.text-probe</string>
  <key>CFBundleExecutable</key><string>text-probe</string>
  <key>CFBundleName</key><string>text-probe</string>
  <key>CFBundlePackageType</key><string>APPL</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$probe"
# The secure input windows are applications of their own (see below).
secure_app="$tools/text-probe-secure.app"
secure_later_app="$tools/text-probe-secure-later.app"
for copy in "$secure_app" "$secure_later_app"; do
  cp -R "$probe" "$copy"
  plutil -replace CFBundleIdentifier -string "$TSUBAME_BUNDLE_ID.$(basename "$copy" .app)" \
    "$copy/Contents/Info.plist"
  codesign --force --sign - "$copy"
done
# The same probe in App Sandbox, as an application from the App Store is;
# it may write below /private/tmp, where its file goes.
boxed="$tools/text-probe-sandboxed.app"
cp -R "$probe" "$boxed"
plutil -replace CFBundleIdentifier -string "$TSUBAME_BUNDLE_ID.text-probe-sandboxed" \
  "$boxed/Contents/Info.plist"
cat > "$tools/boxed.entitlements" << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>com.apple.security.app-sandbox</key><true/>
  <key>com.apple.security.temporary-exception.files.absolute-path.read-write</key>
  <array><string>/private/tmp/</string></array>
</dict>
</plist>
PLIST
codesign --force --sign - --entitlements "$tools/boxed.entitlements" "$boxed"

step "register and enable"
began=$(date -u '+%Y-%m-%d %H:%M:%S')
"$tools/tis" register "$installed"
"$tools/tis" list "$TSUBAME_BUNDLE_ID"
# The input method itself: its modes cannot be selected while it is
# disabled (TISSelectInputSource says -50). Asking for it does not enable
# it: macOS asks the user first, in a dialog of System Settings ("Allow
# "tis" to enable "tsubame"?"), which is answered here.
enabled() { "$tools/tis" list "$TSUBAME_BUNDLE_ID" | grep -q "^$TSUBAME_BUNDLE_ID mode=- enabled=true"; }
# For the copy in /Library, System Settings opened its Keyboard pane and
# showed no question in three minutes, on both runners. So it is asked
# again once System Settings is quit, and if that fails too, the same
# signed bundle is typed through from ~/Library/Input Methods, where the
# question comes: the rest of the test still runs, and the result says
# so. A person logs out and in after installing and adds tsubame in
# System Settings by hand, which this cannot do (macos-testing.md).
allow() { "$tools/ax" press com.apple.systempreferences Allow 2> /dev/null; }
# ask_to_enable <try>: asks, and presses Allow if the question comes
# within ten seconds.
ask_to_enable() {
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID"
  sleep 1
  shot "enable-dialog-$1"
  wait_for 100 allow && wait_for 100 enabled
}
from_library=1
if ! ask_to_enable 1; then
  echo "try 1: no question to allow, or no Allow button in it"
  killall "System Settings" 2> /dev/null
  sleep 2
  if ! ask_to_enable 2; then
    echo "try 2, with System Settings quit first: the same"
    # What the system said about tsubame meanwhile, for whoever looks
    # into it.
    log show --start "$began" --style compact \
      --predicate 'eventMessage CONTAINS[c] "tsubame" AND NOT (process BEGINSWITH "tsubame")' \
      > "$evidence/enable-log.txt" 2> /dev/null || true
    echo "    what the system logged about tsubame ($(grep -c . "$evidence/enable-log.txt") lines, the last ones):"
    tail -n 25 "$evidence/enable-log.txt" | cut -c1-220 | sed 's/^/      /'
    from_library=0
    installed="$HOME/Library/Input Methods/tsubame.app"
    echo "the copy in /Library could not be enabled; asking for the same bundle copied to $installed"
    mkdir -p "$HOME/Library/Input Methods"
    ditto "$TSUBAME_INPUT_METHODS/tsubame.app" "$installed"
    "$tools/tis" register "$installed"
    killall "System Settings" 2> /dev/null
    sleep 2
    ask_to_enable 3 || echo "the input method is still not enabled"
  fi
fi
for mode in Japanese Roman; do
  "$tools/tis" enable "$TSUBAME_BUNDLE_ID.$mode"
done
"$tools/tis" list "$TSUBAME_BUNDLE_ID"

step "TextEdit"
# Selected first: macOS starts the input method when an application
# becomes active after that, not in the application that is active
# (selected while TextEdit was in front, it had not started 60 s later,
# on both runners; it started when the next application was opened).
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
"$tools/tis" current
document="$tools/typing.txt"
: > "$document"
opened=$(date +%s)
open -a TextEdit "$document"
if ! wait_for 150 running; then
  echo "the input method is not running 15 s after TextEdit opened: to Finder and back"
  open -a Finder
  sleep 1
  open -a TextEdit "$document"
fi
if wait_for 450 running; then
  echo "the input method is running, $(($(date +%s) - opened)) s after TextEdit was opened: $(pgrep -lx tsubame)"
  im_program=$(ps -o args= -p "$(pgrep -x tsubame)")
  echo "it runs from $im_program"
  # What install.sh and uninstall.sh end it by: the program in the bundle,
  # not any process named tsubame. With the copy in ~/Library allowed
  # instead, macOS still started the one in /Library on both runners;
  # the pattern is not checked if it starts the other.
  if [ "$(pgrep -f "$TSUBAME_IM_PROCESS")" = "$(pgrep -x tsubame)" ]; then
    echo "pgrep -f '$TSUBAME_IM_PROCESS' finds it"
  elif [ "$from_library" -eq 0 ] && [ "${im_program#"$TSUBAME_INPUT_METHODS/"}" = "$im_program" ]; then
    echo "it does not run from $TSUBAME_INPUT_METHODS: install.sh's pattern is not checked"
    process_unchecked=1
  else
    echo "pgrep -f '$TSUBAME_IM_PROCESS' finds '$(pgrep -f "$TSUBAME_IM_PROCESS")', not it: $im_program"
    in_process_name=1
  fi
else
  echo "the input method is not running, 60 s after TextEdit was opened"
fi
sleep 1
textedit() {
  "$tools/ax" text com.apple.TextEdit || echo "(TextEdit's text could not be read)"
}
"$tools/type-keys" nihongo
sleep 0.5
echo "    after nihongo: $(textedit)"
shot textedit-marked
"$tools/type-keys" space
sleep 0.5
echo "    after Space: $(textedit)"
"$tools/type-keys" return
sleep 0.5
text=$(textedit)
echo "    after Return: $text"
shot textedit
[ "$text" = "日本語" ]
in_textedit=$?

step "text-probe"
open -n "$probe" --args "$state"
wait_for 100 probe_has "key=true" || echo "text-probe's window did not become the key window"
sleep 0.5
show
shot probe-start
step "type nihongo"
"$tools/type-keys" nihongo
wait_for 30 probe_has "marked=にほんご"
show
shot probe-marked
step "Space"
"$tools/type-keys" space
wait_for 30 probe_has "marked=日本語"
show
shot probe-converted
step "Return"
"$tools/type-keys" return
wait_for 30 probe_has "marked="
show
shot probe-committed
probe_has "text=日本語" && probe_has "marked="
in_probe=$?

# What text-probe holds and has marked, and what it held when a step began:
# each step below is checked against what it added, so that one step that
# went wrong does not fail those after it.
held_text() { sed -n 's/^text=//p' "$state"; }
marked_text() { sed -n 's/^marked=//p' "$state"; }

step "the candidate window: neko, Space, Space, Return"
# The dictionary the host converts with decides which candidates come
# after the first: the test dictionary (a few words, from
# crates/tsubame-core/tests/fixtures/mozc-mini), in the bundle macos.yml
# builds, has 猫 and ネコ for ねこ; Mozc's, in a release and in the package
# for trying it by hand, has 猫, ねこ, ネコ and many more (seen in
# release.yml's first macOS try, 2026-12-19, whose checks expected ネコ).
entries=$("$TSUBAME_INPUT_METHODS/tsubame.app/Contents/MacOS/tsubame-host" status \
  --mach-service "$TSUBAME_HOST_LABEL" 2> /dev/null | sed -n 's/^  dictionary entries *//p')
if [ -n "$entries" ] && [ "$entries" -lt 1000 ]; then
  test_dictionary=1
  echo "    the host's dictionary: $entries entries, the test dictionary"
else
  test_dictionary=0
  echo "    the host's dictionary: ${entries:-?} entries, not the test dictionary"
fi
# The second Space opens the candidate window with the second candidate
# selected; Return commits it. The first is 猫 in both dictionaries; the
# second, ネコ in the test dictionary, is whatever the window selected in
# another (ねこ in Mozc's), but not the first.
candidate_shown() { grep -q '^candidate=[0-9-]' "$state"; }
before=$(held_text)
"$tools/type-keys" neko space
wait_for 30 probe_has "marked=猫"
first=$(marked_text)
"$tools/type-keys" space
wait_for 30 candidate_shown
if [ "$test_dictionary" -eq 1 ]; then
  wait_for 30 probe_has "marked=ネコ"
else
  second_chosen() { [ -n "$(marked_text)" ] && [ "$(marked_text)" != "$first" ]; }
  wait_for 30 second_chosen
fi
second=$(marked_text)
echo "    the first candidate: ${first:-(none)}; the second, selected by Space: ${second:-(none)}"
chosen_right=1
if [ "$test_dictionary" -eq 1 ]; then
  [ "$first" = 猫 ] && [ "$second" = ネコ ] && chosen_right=0
else
  [ "$first" = 猫 ] && [ -n "$second" ] && [ "$second" != "$first" ] && [ "$second" != neko ] && chosen_right=0
fi
show
shot candidate-window
# Under the phrase (AppKit's coordinates: y grows upwards): the window's
# top at most a few points above the phrase's bottom, and its left edge
# near the phrase's.
placed=1
if candidate_shown; then
  read -r cx cy cw ch <<< "$(sed -n 's/^candidate=//p' "$state")"
  read -r px py pw ph <<< "$(sed -n 's/^caret=//p' "$state")"
  echo "    the window: x $cx, y $cy, $cw x $ch; the phrase: x $px, y $py, $pw x $ph"
  if [ -n "${py:-}" ] && [ $((cy + ch)) -le $((py + 2)) ] && [ "$cx" -ge $((px - 20)) ] && [ "$cx" -le $((px + 40)) ]; then
    echo "    it is under the phrase"
    placed=0
  else
    echo "    it is not under the phrase"
  fi
else
  echo "    no window of the input method is on screen"
fi
"$tools/type-keys" return
window_done() { [ "$(held_text)" = "$before$second" ] && probe_has "marked=" && probe_has "candidate="; }
wait_for 30 window_done
show
[ "$chosen_right" -eq 0 ] && window_done && [ "$placed" -eq 0 ]
in_window=$?

step "modes: 英数, abc, かな, neko, Space, Return"
# 英数 switches Japanese input off (the keys reach the window as they
# are), かな on again.
before=$(held_text)
"$tools/type-keys" eisu
sleep 0.3
echo "    after 英数: $(sed -n 's/^source=//p' "$state")"
"$tools/type-keys" abc kana
sleep 0.3
echo "    after かな: $(sed -n 's/^source=//p' "$state")"
"$tools/type-keys" neko space return
# The first candidate, or the one chosen above if that was learned.
modes_done() {
  local now
  now=$(held_text)
  { [ "$now" = "${before}abc$first" ] || [ "$now" = "${before}abc$second" ]; } && probe_has "marked="
}
wait_for 30 modes_done
show
modes_done
in_modes=$?

step "the block of character forms: neko, Space, Up, Up, Return"
# Up from the first candidate goes round to the end of the list: the block
# of character forms at its bottom (docs/candidate-list.md), すべて小文字
# last, 先頭だけ大文字 above it. Photographed with the window open on it.
converted() { [ "$(marked_text)" = "$first" ] || [ "$(marked_text)" = "$second" ]; }
before=$(held_text)
"$tools/type-keys" neko space
wait_for 30 converted
"$tools/type-keys" up
wait_for 30 probe_has "marked=neko"
wait_for 30 candidate_shown
show
shot candidate-forms
probe_has "marked=neko" && candidate_shown
forms_listed=$?
"$tools/type-keys" up
wait_for 30 probe_has "marked=Neko"
shot candidate-forms-capitalized
"$tools/type-keys" return
forms_done() { [ "$(held_text)" = "${before}Neko" ] && probe_has "marked="; }
wait_for 30 forms_done
show
[ "$forms_listed" -eq 0 ] && forms_done
in_forms=$?

# Applications other than tsubame's own window: nihongo, Space, Return
# into the field that has the focus, read back through the Accessibility
# API. A web page with a text area for the browsers.
page="$tools/page.html"
cat > "$page" << 'PAGE'
<!doctype html>
<meta charset="utf-8">
<title>tsubame</title>
<textarea id="text" rows="4" cols="40" autofocus></textarea>
<script>
// The text area's text in the window's title too, which ax reads where a
// browser's accessibility tree of the page is slow to come (Chrome), and
// whether it is still being composed: committed text has no mark.
const text = document.getElementById("text");
let composing = false;
const show = () => {
  document.title = "tsubame: " + text.value + (composing ? " (composing)" : "");
};
text.addEventListener("compositionstart", () => { composing = true; show(); });
text.addEventListener("compositionend", () => { composing = false; show(); });
text.addEventListener("input", show);
text.focus();
show();
</script>
PAGE
front_is() { [ "$("$tools/ax" front)" = "$1" ]; }
# A text field or text area has the keyboard focus in the application.
text_focused() { "$tools/ax" focus "$1" 2> /dev/null | grep -q '^AXText'; }
# held <bundle id> [title]: the last line of the focused field's text, or
# with "title", the window's title (the page puts its text there).
held() {
  if [ "${2:-}" = title ]; then
    "$tools/ax" title "$1" 2>&1
  else
    "$tools/ax" text "$1" 2>&1 | awk 'NF { last = $0 } END { print last }'
  fi
}
page_ready() { "$tools/ax" title "$1" 2> /dev/null | grep -q '^tsubame:'; }
# type_into <name> <bundle id> <shot> <focus|page> <text|title>: types and
# says whether 日本語 is in the application afterwards. focus: waits for a
# text field to have the focus (and clicks the text area if none has);
# page: for the test page to be there. text: reads the focused field;
# title: the title of the window, which the test page keeps equal to its
# text area, marked while it is being composed.
type_into() {
  local name=$1 id=$2 shot_name=$3 wait=$4 how=$5 text
  wait_for 150 front_is "$id" || echo "    $name is not the active application: $("$tools/ax" front)"
  if [ "$wait" = page ]; then
    wait_for 150 page_ready "$id" || echo "    the page is not there: $(held "$id" title)"
  elif ! wait_for 150 text_focused "$id"; then
    echo "    no text field has the focus in $name: $("$tools/ax" focus "$id" 2>&1)"
    "$tools/ax" click "$id" AXTextArea
    wait_for 50 text_focused "$id" || echo "    still none"
  fi
  # Typed at once, the first keys were lost or reached the application
  # unconverted.
  sleep 2
  [ "$wait" = focus ] && echo "    the focus: $("$tools/ax" focus "$id" 2>&1)"
  [ "$how" = title ] && echo "    the title: $(held "$id" title)"
  echo "    the input source: $("$tools/tis" current)"
  "$tools/type-keys" nihongo
  sleep 1
  shot "$shot_name-nihongo"
  echo "    after nihongo: $(held "$id" "$how")"
  "$tools/type-keys" space
  sleep 1
  echo "    after Space: $(held "$id" "$how")"
  "$tools/type-keys" return
  sleep 1
  shot "$shot_name"
  if [ "$how" = title ]; then
    text=$(held "$id" title)
  else
    text=$("$tools/ax" text "$id" 2>&1)
  fi
  echo "    $name has: $(printf '%s' "$text" | tail -n 3)"
  case "$text" in
    *"(composing)"*) return 1 ;;
    *日本語*) return 0 ;;
    *) return 1 ;;
  esac
}
# kill_tree <pid>: the process and every process it started.
kill_tree() {
  local child
  kill -STOP "$1" 2> /dev/null
  for child in $(pgrep -P "$1"); do kill_tree "$child"; done
  kill -TERM "$1" 2> /dev/null
  kill -CONT "$1" 2> /dev/null
}
# bounded <seconds> <command...>: the command, stopped if it takes longer.
# A run's part for Google Chrome once did not end in 26 minutes.
bounded() {
  local limit=$1 pid guard status
  shift
  "$@" &
  pid=$!
  (sleep "$limit" && kill_tree "$pid") > /dev/null 2>&1 &
  guard=$!
  wait "$pid"
  status=$?
  kill_tree "$guard"
  wait "$guard" 2> /dev/null
  if [ "$status" -ge 128 ]; then
    echo "    stopped after $limit s; the active application: $("$tools/ax" front)"
    shot "stopped-$1"
  fi
  return "$status"
}

# A second text-probe, in a window of its own, that answers the question
# of where the text is after a second when it comes while the window is
# handling a key, and at once otherwise: what Terminal seemed to do when
# it lost keys (docs/macos-frontend.md). The input method must never ask
# while a key is handled, so all the keys arrive, and soon: nihongo,
# Space, Return with keys 50 ms apart, then 150 ms apart (a person's
# pace, slow enough for the input method's question to come between keys).
now() { perl -MTime::HiRes=time -e 'printf "%.2f\n", time'; }
slow_state="$tools/slow-probe.txt"
slow_has() { grep -qxF "$1" "$slow_state" 2> /dev/null; }
slow_done() { slow_has "text=$1" && slow_has "marked="; }
slow_probe() {
  local gap expected="" typed after in_key otherwise failed=0
  open -n "$probe" --args "$slow_state" slow
  if ! wait_for 100 slow_has "key=true"; then
    echo "    its window did not become the key window"
    return 1
  fi
  sleep 0.5
  for gap in 50 150; do
    expected="${expected}日本語"
    TYPE_KEYS_GAP_MS=$gap "$tools/type-keys" nihongo space return
    typed=$(now)
    if wait_for 300 slow_done "$expected"; then
      after=$(awk -v a="$typed" -v b="$(now)" 'BEGIN { printf "%.1f", b - a }')
      echo "    keys $gap ms apart: it holds $expected, $after s after the last key"
      awk -v t="$after" 'BEGIN { exit !(t <= 3) }' || {
        echo "    that is more than 3 s"
        failed=1
      }
    else
      echo "    keys $gap ms apart: it does not hold $expected after 30 s:"
      sed 's/^/      /' "$slow_state"
      failed=1
    fi
  done
  shot slow-probe
  read -r in_key otherwise others <<< "$(sed -n 's/^asked=//p' "$slow_state")"
  echo "    the input method asked where the text is ${in_key:-?} times while the window handled a key, ${otherwise:-?} times otherwise; something else asked ${others:-?} times while it handled a key"
  cp "$slow_state.stacks" "$evidence/slow-probe-stacks.txt" 2> /dev/null || true
  [ "${in_key:-1}" -eq 0 ] || failed=1
  return "$failed"
}
step "an application that answers slowly while it handles a key"
bounded 120 slow_probe
in_slow=$?
pkill -f "$slow_state" || true

# A third text-probe, which answers the input method with values that
# cannot be: line rectangles that are not finite, inverted, or taller than
# any screen, to every question of where the text is; selections that
# overflow, start before the text or have a negative length, to the
# question of the selection while Control-Shift-R (reconversion) is
# handled. The input method must go on running, the same process, and
# convert what is typed next.
hostile_state="$tools/hostile-probe.txt"
hostile_has() { grep -qxF "$1" "$hostile_state" 2> /dev/null; }
hostile_ends_with() { grep -qx "text=.*$1" "$hostile_state" 2> /dev/null && hostile_has "marked="; }
hostile_probe() {
  local before after given failed=0
  open -n "$probe" --args "$hostile_state" hostile
  if ! wait_for 100 hostile_has "key=true"; then
    echo "    its window did not become the key window"
    return 1
  fi
  sleep 0.5
  before=$(pgrep -x tsubame)
  "$tools/type-keys" neko space space
  wait_for 30 hostile_has "marked=ネコ" || wait_for 10 hostile_has "marked=猫"
  sleep 0.5
  echo "    the candidate window: $(sed -n 's/^candidate=//p' "$hostile_state")"
  shot hostile-probe-candidates
  "$tools/type-keys" return
  wait_for 30 hostile_has "marked="
  # Reconversion at the cursor, once for each selection; Escape, in case
  # one did start a reconversion.
  "$tools/type-keys" ctrl+shift+r
  sleep 0.5
  "$tools/type-keys" ctrl+shift+r
  sleep 0.5
  "$tools/type-keys" ctrl+shift+r
  sleep 0.5
  "$tools/type-keys" escape
  sleep 0.5
  "$tools/type-keys" nihongo space return
  if wait_for 50 hostile_ends_with "日本語"; then
    echo "    after that, nihongo, Space, Return gave 日本語"
  else
    echo "    after that, nihongo, Space, Return did not give 日本語:"
    sed 's/^/      /' "$hostile_state"
    failed=1
  fi
  after=$(pgrep -x tsubame)
  if [ -n "$before" ] && [ "$before" = "$after" ]; then
    echo "    the input method is the same process ($before)"
  else
    echo "    the input method was process ${before:-none} before, ${after:-none} after"
    failed=1
  fi
  read -r selections lines <<< "$(sed -n 's/^hostile=//p' "$hostile_state")"
  echo "    given to the input method: ${selections:-?} selections and ${lines:-?} line rectangles that cannot be"
  shot hostile-probe
  cp "$hostile_state.stacks" "$evidence/hostile-probe-stacks.txt" 2> /dev/null || true
  return "$failed"
}
step "an application that answers with values that cannot be"
bounded 120 hostile_probe
in_hostile=$?
pkill -f "$hostile_state" || true

terminal() {
  open -a Terminal
  type_into Terminal com.apple.Terminal terminal focus text || return 1
  # What is still being composed looks the same in Terminal's text; what
  # was committed is the shell's: one more Return runs it as a command.
  "$tools/type-keys" return
  sleep 1
  if "$tools/ax" text com.apple.Terminal 2>&1 |
    grep -qE '日本語: command not found|command not found: 日本語'; then
    echo "    the shell ran 日本語 as a command: it was committed"
  else
    echo "    the shell did not run 日本語: $(held com.apple.Terminal)"
    return 1
  fi
}
step "Terminal"
bounded 90 terminal
in_terminal=$?

# TSUBAME_TERMINAL_ROUNDS more times (CI's input terminal_rounds; none by
# default): TextEdit to the front and back, a pause, then nihongo, Space,
# Return, Return, as above. Terminal once lost keys typed quickly
# (docs/macos-frontend.md, "Known gaps"); each round is a fresh start, as
# that was. A round is intact if the shell ran 日本語 as a command. Every
# other round types at a person's pace, 150 ms from key to key, so that
# the input method's question of where the text is (asked once the keys
# pause for 50 ms) falls between keys; the others at type-keys' 50 ms.
rounds=${TSUBAME_TERMINAL_ROUNDS:-0}
commands() {
  "$tools/ax" text com.apple.Terminal 2>/dev/null |
    grep -cE '日本語: command not found|command not found: 日本語'
}
terminal_rounds() {
  local round before after gap lost=0 lost_slow=0
  for ((round = 1; round <= rounds; round++)); do
    gap=$((round % 2 == 0 ? 150 : 50))
    before=$(commands)
    open -a TextEdit
    wait_for 50 front_is com.apple.TextEdit
    open -a Terminal
    wait_for 50 front_is com.apple.Terminal
    wait_for 50 text_focused com.apple.Terminal
    sleep 2
    TYPE_KEYS_GAP_MS=$gap "$tools/type-keys" nihongo space return return
    sleep 1
    after=$(commands)
    if [ "$after" -le "$before" ]; then
      lost=$((lost + 1))
      [ "$gap" -eq 150 ] && lost_slow=$((lost_slow + 1))
      echo "    round $round (keys $gap ms apart): the shell did not run 日本語: $(held com.apple.Terminal)"
    fi
  done
  local slow=$((rounds / 2))
  echo "    $rounds rounds, $((rounds - lost)) intact: $((rounds - slow - lost + lost_slow)) of $((rounds - slow)) with keys 50 ms apart, $((slow - lost_slow)) of $slow with keys 150 ms apart"
  [ "$lost" -eq 0 ]
}
if [ "$rounds" -gt 0 ]; then
  step "Terminal, $rounds rounds more"
  bounded $((30 + 9 * rounds)) terminal_rounds || in_terminal=1
fi

safari() {
  open -a Safari "$page"
  type_into Safari com.apple.Safari safari focus title
}
step "Safari"
bounded 90 safari
in_safari=$?

chrome() {
  local front opener status chrome_app="/Applications/Google Chrome.app"
  # The runner's image downloaded it, and it is still marked so: macOS asks
  # "“Google Chrome” is an app downloaded from the Internet. Are you sure
  # you want to open it?" before the first start, and `open` waits for the
  # answer. A runner's copy only: the mark is removed.
  if xattr "$chrome_app" | grep -qx com.apple.quarantine; then
    local began_removing=$SECONDS
    xattr -dr com.apple.quarantine "$chrome_app" 2> /dev/null ||
      sudo -n xattr -dr com.apple.quarantine "$chrome_app" ||
      echo "    could not remove it"
    echo "    it was marked as downloaded from the internet; removing the mark took $((SECONDS - began_removing)) s"
  fi
  # `open` is not waited for, in case it asks all the same.
  open -na "Google Chrome" --args --no-first-run --no-default-browser-check \
    --user-data-dir="$tools/chrome" "$page" > "$evidence/open-chrome.txt" 2>&1 &
  opener=$!
  if ! wait_for 200 front_is com.google.Chrome; then
    front=$("$tools/ax" front)
    echo "    after 20 s, the active application is $front"
    shot chrome-opening
    # The question above, if it is still asked: its window belongs to
    # CoreServicesUIAgent, which does not become the active application.
    "$tools/ax" press com.apple.coreservices.uiagent Open || true
  fi
  # Asked through the Accessibility API, it did not say that the page's
  # text area has the focus, which it has: the window's title instead.
  type_into Chrome com.google.Chrome chrome page title
  status=$?
  if kill -0 "$opener" 2> /dev/null; then
    echo "    open has not returned"
    kill "$opener"
  fi
  return "$status"
}
step "Google Chrome (built on Chromium, as Electron applications are)"
if [ -d "/Applications/Google Chrome.app" ]; then
  bounded 150 chrome
  in_chrome=$?
else
  echo "    not installed on this runner"
  in_chrome=0
fi

# Two more text-probes, with secure input on as a password field has it.
# The first turns it on in the middle of a composition, as when a password
# field takes the focus while something is being typed; the second has it
# on when its window opens. While it is on, the keys must reach the window
# as they were typed, nothing may be marked, and the host must learn
# nothing: its counts of what it learned and of the input history (through
# the command-line tool) stay as they were.
secure_first="$tools/secure-probe.txt"
secure_later="$tools/secure-later-probe.txt"
cli=${TSUBAME_CLI:-}
secure_has() { grep -qxF "$1" "$secure_state" 2> /dev/null; }
marks() { sed -n 's/^marks=//p' "$secure_state"; }
learned() {
  [ -n "$cli" ] || return 0
  { "$cli" learning status; "$cli" suggest status; } 2>&1 | grep -E '^(learned|history entries)'
}
# What the window holds while secure input is on depends on more than
# tsubame: macOS takes a Japanese input source away when secure input comes
# on, and selects an ASCII one (seen on both runners). So the test selects
# tsubame again while secure input is on, as a person could from the input
# menu, and says whether macOS let it: only then do the keys reach
# tsubame's own check (it asks for every key, and composes, sends and
# learns nothing while secure input is on). Once secure input is off again,
# macOS did not give that window to the input method again even with
# tsubame selected, nor a later window of the same application (no
# activateServer in the log, seen on both runners; Terminal, Safari and
# Chrome after it were given it). So each case is an application of its
# own, and the one that needs the input method comes first.
secure_source() { sed -n 's/^source=//p' "$secure_state"; }
secure_matches() { grep -qxE "$1" "$secure_state" 2> /dev/null; }
gone() { ! kill -0 "$1" 2> /dev/null; }
secure_show() { echo "    $1: the input source is $(secure_source), $(grep -E '^(text|marked)=' "$secure_state" | tr '\n' ' ')"; }
# select_tsubame: asks for tsubame's Japanese mode; whether it is the
# window's input source a moment later.
select_tsubame() {
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
  wait_for 20 secure_has "source=$TSUBAME_BUNDLE_ID.Japanese"
}
# secure_window <app> <mode>: opens a copy of text-probe that writes to
# $secure_state; its pid.
secure_window() {
  open -n "$1" --args "$secure_state" "$2"
  if ! wait_for 100 secure_has "key=true"; then
    echo "    its window did not become the key window" >&2
    return 1
  fi
  pgrep -f "$secure_state" | head -n 1
}
# secure_typed <what> <text pattern> <marks before> <learned before>: the
# keys typed with secure input on reached the window as typed (the whole
# text matches the pattern), nothing is marked or was marked since, and the
# host's counts did not change.
secure_typed() {
  if wait_for 30 secure_matches "text=$2" && secure_has "marked=" && [ "$(marks)" = "$3" ] &&
    [ "$(learned)" = "$4" ]; then
    echo "    on, $1: reached the window as typed through $(secure_source), nothing marked or learned"
  else
    secure_show "on, $1: not as typed, or something was marked or learned"
    echo "      the host: $(echo $4) before, $(echo $(learned)) after"
    return 1
  fi
}
secure_probe() {
  local pid start failed=0 reached=no
  [ -n "$cli" ] || echo "    no TSUBAME_CLI: the host's counts are not compared"

  echo "    on in the middle of a composition"
  secure_state=$secure_later
  pid=$(secure_window "$secure_later_app" secure-later) || return 1
  select_tsubame || echo "    tsubame is not the window's input source ($(secure_source))"
  # As in the applications' steps: typed at once, the first key reached
  # this window unconverted on macOS 15 (nいほんご), in three of four
  # runs of 2026-12-16 (docs/macos-frontend.md, Known gaps).
  sleep 2
  "$tools/type-keys" nihongo space return
  if wait_for 30 secure_has "text=日本語" && secure_has "marked="; then
    echo "    off: nihongo, Space, Return gave 日本語"
  else
    secure_show "off: nihongo, Space, Return did not give 日本語"
    failed=1
  fi
  "$tools/type-keys" neko
  wait_for 30 secure_has "marked=ねこ" || { secure_show "off: neko is not marked as ねこ"; failed=1; }
  kill -USR1 "$pid"
  wait_for 30 secure_has "secure=true" || echo "    secure input did not come on"
  sleep 0.5
  # Whatever became of ねこ, typed while secure input was off: committed
  # when macOS took the input source away (the usual end of a composition
  # when the input method is switched), or dropped by tsubame at the next
  # key if it is still the input source.
  secure_show "secure input on with ねこ marked"
  [ "$(secure_source)" = "$TSUBAME_BUNDLE_ID.Japanese" ] && reached=yes
  start=$(learned)
  local before
  before=$(marks)
  "$tools/type-keys" a
  secure_typed a "日本語(ねこ|猫|ネコ)?a" "$before" "$start" || failed=1
  if select_tsubame; then
    echo "    tsubame could be selected again while secure input was on"
    reached=yes
  else
    echo "    macOS kept $(secure_source) while secure input was on"
  fi
  "$tools/type-keys" kasa
  secure_typed kasa "日本語(ねこ|猫|ネコ)?akasa" "$before" "$start" || failed=1
  sed 's/^/      /' "$secure_state"
  shot secure-later-probe
  kill "$pid" 2> /dev/null
  wait_for 50 gone "$pid" || echo "    its process did not end"

  echo "    on when the window opens"
  secure_state=$secure_first
  pid=$(secure_window "$secure_app" secure) || return 1
  sleep 0.5
  start=$(learned)
  echo "    secure input on: $(sed -n 's/^secure=//p' "$secure_state"); the input source macOS chose: $(secure_source); the host: $(echo $start)"
  if select_tsubame; then
    echo "    tsubame could be selected again while secure input was on"
    reached=yes
  else
    echo "    macOS kept $(secure_source) while secure input was on"
  fi
  "$tools/type-keys" kasa
  secure_typed kasa kasa 0 "$start" || failed=1
  sed 's/^/      /' "$secure_state"
  shot secure-probe
  kill "$pid" 2> /dev/null
  echo "    tsubame was the input source with secure input on: $reached"
  return "$failed"
}
step "an application with secure input on"
bounded 150 secure_probe
in_secure=$?
pkill -f "$secure_first" || true
pkill -f "$secure_later" || true

# Two text-probes that also type into the input method themselves: key
# events they make and hand on in each of the ways an application has
# (security review of 2026-12-16, M2): to their own input context, to
# their own event queue, to their own window, and as Quartz events posted
# to their own process. The input method must never get them. If it did, an
# application could have tsubame suggest what was typed in other
# applications and read it back, or teach the host what to offer
# everywhere. macOS does not hand them on (seen here on both runners),
# and that is why applications in App Sandbox learn and get suggestions
# on macOS like any other (docs/macos-frontend.md, "Applications in App
# Sandbox"). So this step is a guard: if macOS ever gives an application's
# own keys to the input method, it fails and says why that matters. The
# window outside App Sandbox first commits a phrase typed with key events,
# so that its own keys would find it among the suggestions; the one in
# App Sandbox checks that the host learns there and suggests that phrase.
fed_state=
fed_has() { grep -qxF "$1" "$fed_state" 2> /dev/null; }
fed_matches() { grep -qxE "$1" "$fed_state" 2> /dev/null; }
fed_value() { sed -n "s/^$1=//p" "$fed_state"; }
fed_select() {
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
  wait_for 20 fed_has "source=$TSUBAME_BUNDLE_ID.Japanese"
}
# fed_window <app>: opens it in self mode, writing to $fed_state; its pid.
fed_window() {
  open -n "$1" --args "$fed_state" self
  if ! wait_for 100 fed_has "key=true"; then
    echo "    its window did not become the key window, or it could not write its file" >&2
    return 1
  fi
  fed_select || echo "    tsubame is not the window's input source ($(fed_value source))" >&2
  # Typed at once, the first keys can reach a window unconverted (as in
  # the secure input step).
  sleep 2
  pgrep -f "$fed_state" | head -n 1
}
# fed_guard <pid>: has the window make s a k a n a w o Tab itself and hand
# them on in each of the four ways (text-probe.swift, `self`), and checks
# each time that the input method did not get them: nothing was composed
# (no marked text since), and what went into the text, if anything did,
# is the letters as they were made, nothing converted.
fed_guard() {
  local how marks text added failed=0
  for how in handleEvent postEvent sendEvent postToPid; do
    marks=$(fed_value marks)
    text=$(fed_value text)
    printf '%s\n' "$how" > "$fed_state.method"
    kill -USR2 "$1"
    if ! wait_for 50 fed_matches "fed=$how:.{9}"; then
      echo "    $how: its own keys were not all handed on: '$(fed_value fed)'"
      failed=1
      continue
    fi
    sleep 1
    added=$(fed_value text)
    added=${added#"$text"}
    if [ -n "$added" ]; then
      echo "    $how: s a k a n a w o Tab ($(fed_value fed)) went into the text as '$added'; marked: '$(fed_value marked)'"
    else
      echo "    $how: s a k a n a w o Tab ($(fed_value fed)) did not reach the text at all; marked: '$(fed_value marked)'"
    fi
    if [ "$(fed_value marks)" = "$marks" ] && [ -z "$(fed_value marked)" ] &&
      [ -z "$(printf '%s' "$added" | LC_ALL=C tr -d ' -~\t')" ]; then
      echo "    M2: the input method did not get them"
      continue
    fi
    echo "    M2 GUARD FAILED: the input method got key events the application made itself ($how)."
    echo "    An application could so read what was typed in other applications through the suggestions, and teach the host what to offer everywhere."
    echo "    Applications in App Sandbox learn and get suggestions on macOS only because this did not happen (docs/macos-frontend.md, Applications in App Sandbox): that decision has to be made again."
    failed=1
    # Nothing left marked for the next way.
    "$tools/type-keys" escape escape
    wait_for 30 fed_has "marked=" || true
  done
  return "$failed"
}
fed_probe() {
  local pid before after phrase failed=0
  if [ -z "$cli" ]; then
    echo "    no TSUBAME_CLI: what the host learned cannot be told"
    return 1
  fi

  echo "    outside App Sandbox"
  fed_state="$tools/self-probe.txt"
  pid=$(fed_window "$probe") || return 1
  before=$(learned)
  "$tools/type-keys" sakanawotaberu space return
  wait_for 30 fed_matches "text=.+" && wait_for 30 fed_has "marked="
  phrase=$(fed_value text)
  after=$(learned)
  echo "    sakanawotaberu, Space, Return gave $phrase; the host: $(echo $before) before, $(echo $after) after"
  if [ -z "$phrase" ] || [ "$after" = "$before" ]; then
    echo "    the host learned nothing in an application outside App Sandbox"
    failed=1
  fi
  fed_guard "$pid" || failed=1
  sed 's/^/      /' "$fed_state"
  shot self-probe
  kill "$pid" 2> /dev/null

  echo "    in App Sandbox"
  fed_state="$tools/boxed-probe.txt"
  pid=$(fed_window "$boxed") || return 1
  before=$(learned)
  "$tools/type-keys" benkyou space return
  if wait_for 30 fed_has "text=勉強" && wait_for 30 fed_has "marked="; then
    echo "    benkyou, Space, Return gave 勉強"
  else
    echo "    benkyou, Space, Return did not give 勉強: $(fed_value text)"
    failed=1
  fi
  after=$(learned)
  if [ "$after" != "$before" ]; then
    echo "    the host learned here too: $(echo $before) before, $(echo $after) after"
  else
    echo "    the host learned nothing in App Sandbox: $(echo $after)"
    failed=1
  fi
  # The phrase committed outside, offered here: sakanawota, then Tab,
  # which selects the first suggestion (Kotoeri's keys). Only that phrase
  # begins with さかなをた: the commit's other history entries are shorter
  # (Tab after sakanawo chose 魚を, on both runners), and the test
  # dictionary has no such word. Without a suggestion, Tab converts
  # (into something like 魚をた).
  "$tools/type-keys" sakanawota
  wait_for 30 fed_matches "candidate=.+" || echo "    no window of the input method after sakanawota"
  "$tools/type-keys" tab
  if [ -n "$phrase" ] && wait_for 30 fed_has "marked=$phrase"; then
    echo "    sakanawota, Tab: the phrase typed outside, $phrase, was suggested here"
  else
    echo "    sakanawota, Tab: the phrase typed outside was not suggested here (marked: '$(fed_value marked)')"
    failed=1
  fi
  "$tools/type-keys" escape escape
  wait_for 30 fed_has "marked=" || echo "    something is still marked: '$(fed_value marked)'"
  fed_guard "$pid" || failed=1
  if [ -d "$HOME/Library/Containers/$TSUBAME_BUNDLE_ID.text-probe-sandboxed" ]; then
    echo "    it ran in App Sandbox: its container exists"
  else
    echo "    it has no container: it did not run in App Sandbox"
    failed=1
  fi
  sed 's/^/      /' "$fed_state"
  shot sandboxed-probe
  kill "$pid" 2> /dev/null
  return "$failed"
}
step "applications that type into the input method themselves"
bounded 180 fed_probe
in_fed=$?
pkill -f "$tools/self-probe.txt" || true
pkill -f "$tools/boxed-probe.txt" || true

# The input method's item in the input menu, 設定を開く… (InputMenu.swift,
# SettingsApp.swift): chosen through the Accessibility API while
# text-probe is in front with tsubame selected, it must open the settings
# app inside the bundle the input method runs from, started by Launch
# Services as an application of its own (its parent is launchd, not the
# input method), with a window of its pages. The input menu is
# TextInputMenuAgent's menu extra; the menu bar's extras are listed if it
# cannot be found.
menu_state="$tools/menu-probe.txt"
menu_has() { grep -qxF "$1" "$menu_state" 2> /dev/null; }
settings_pid() { pgrep -x tsubame-settings | head -n 1; }
settings_started() { [ -n "$(settings_pid)" ]; }
settings_settled() {
  local now
  now=$("$tools/ax" texts "$TSUBAME_SETTINGS_ID" 2> /dev/null) || return 1
  [ -n "$now" ] && ! grep -qF "エンジンに接続しています。" <<< "$now"
}
menu_probe() {
  local menu="$tools/input-menu.txt" pid parent program bundle expected title number
  pkill -x tsubame-settings 2> /dev/null
  open -n "$probe" --args "$menu_state"
  wait_for 100 menu_has "key=true" || echo "    text-probe's window did not become the key window"
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
  sleep 1
  echo "    the input source: $("$tools/tis" current)"
  if ! "$tools/ax" menuextra com.apple.TextInputMenuAgent > "$menu" 2>&1; then
    sed 's/^/    /' "$menu"
    shot input-menu
    echo "    the input menu did not open; the menu bar's extras:"
    "$tools/ax" extras 2>&1 | sed 's/^/      /'
    return 1
  fi
  sed 's/^/    /' "$menu"
  if ! grep -qxF "item: 設定を開く…" "$menu"; then
    shot input-menu
    echo "    the input menu has no 設定を開く…"
    "$tools/type-keys" escape
    return 1
  fi
  # The item highlighted with the arrow keys, as a person might, before
  # the photo: Up from no highlight goes to the last item, and the menu
  # scrolls to it (on the runners it is long: each mode is listed for
  # every time the test registered the bundle).
  local after keys=(up)
  after=$(awk '$0 == "item: 設定を開く…" { found = 1; next } found && !/\(disabled\)$/ { n++ } END { print n + 0 }' "$menu")
  for ((; after > 0; after--)); do keys+=(up); done
  "$tools/type-keys" "${keys[@]}"
  sleep 0.5
  shot input-menu
  "$tools/ax" menuitem com.apple.TextInputMenuAgent "設定を開く…" 2>&1 | sed 's/^/    /'
  if ! wait_for 150 settings_started; then
    echo "    no settings app 15 s after 設定を開く… was chosen"
    "$tools/type-keys" escape
    return 1
  fi
  pid=$(settings_pid)
  parent=$(ps -o ppid= -p "$pid" | tr -d ' ')
  program=$(ps -o comm= -p "$pid")
  bundle=$(ps -o args= -p "$(pgrep -x tsubame | head -n 1)")
  bundle=${bundle%%/Contents/MacOS/tsubame*}
  expected="$bundle/$TSUBAME_SETTINGS_APP/Contents/MacOS/tsubame-settings"
  number=$("$tools/ax" window "$TSUBAME_SETTINGS_ID" 2>&1)
  title=$("$tools/ax" title "$TSUBAME_SETTINGS_ID" 2>&1)
  echo "    the settings app: pid $pid, parent $parent, $program; its window: $title"
  # Once it shows the host's values (as ci-settings.sh waits).
  wait_for 150 settings_settled || echo "    its window still says it is connecting to the host"
  sleep 0.5
  screencapture -x -o -l "$number" "$evidence/settings-from-menu.png" ||
    echo "    no photo of its window ($number)"
  shot settings-from-menu-screen
  "$tools/ax" texts "$TSUBAME_SETTINGS_ID" > "$evidence/settings-from-menu.txt" 2>&1
  pkill -x tsubame-settings 2> /dev/null
  local failed=0
  [ "$parent" = 1 ] || { echo "    its parent is $parent, not launchd"; failed=1; }
  [ "$program" = "$expected" ] || { echo "    it is not the one in the input method's bundle, $expected"; failed=1; }
  case "$title" in
    全般 | キー操作 | 入力 | サジェスト | 辞書と学習 | 覚えたこと | 安全のしくみ | 言語モデル | 更新) ;;
    *) echo "    its window does not have a page's title"; failed=1 ;;
  esac
  return "$failed"
}
step "the input menu: 設定を開く…"
bounded 90 menu_probe
in_menu=$?
pkill -f "$menu_state" || true
pkill -x tsubame-settings 2> /dev/null || true

# A host whose answer comes late. The input method asks the host's Mach
# service for a connection and waits 50 ms for the answer (ffi.rs); one
# that comes later is kept for its next attempt. In a release, both ends
# check the other's Developer ID signature, which the first time in a
# process took 0.1 to 0.45 s on the runners (trustd and CodeSigningHelper,
# in the log of release.yml's first macOS try, 2026-12-19), so the first
# answer came late; and the host gives up on a connection that has not
# greeted it within 2 s. The keys typed into TextEdit 5 s later found
# that connection gone and the host no longer counted as on its way: the
# first two went to the application as they were (ni本ご, on macOS 15).
# Here a new input method process asks while the host is stopped
# (SIGSTOP), and the host goes on 0.5 s after the question (SIGCONT), so
# the answer comes as late in any build. Nothing is typed for 4 s after
# that; then nihongo, Space, Return into a window that was opened before
# must give 日本語, every key composed.
late_state="$tools/late-probe.txt"
late_log="$tools/late-log.txt"
late_has() { grep -qxF "$1" "$late_state" 2> /dev/null; }
late_done() { late_has "text=日本語" && late_has "marked="; }
host_process() {
  launchctl print "gui/$(id -u)/$TSUBAME_HOST_LABEL" 2> /dev/null | awk '$1 == "pid" { print $3; exit }'
}
# The input method's questions to the Mach service, as XPC logs them.
questions() {
  local n
  n=$(grep -c "activating connection: mach=true .*name=$TSUBAME_HOST_LABEL" "$late_log" 2> /dev/null)
  echo "${n:-0}"
}
asked() { [ "$(questions)" -gt 0 ]; }
not_running() { ! running; }
# late_probe <the host's process id>
late_probe() {
  local late_host=$1 streaming before
  [ -n "$late_host" ] || { echo "    the host is not running"; return 1; }
  before=$(pgrep -x tsubame)
  log stream --style compact --predicate 'process == "tsubame"' > "$late_log" 2>&1 &
  streaming=$!
  sleep 2
  kill -STOP "$late_host"
  pkill -x tsubame
  echo "    the host ($late_host) is stopped, and the input method (${before:-none}) was ended"
  wait_for 50 not_running || echo "    the input method did not end"
  open -n "$probe" --args "$late_state"
  wait_for 100 late_has "key=true" || echo "    its window did not become the key window"
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
  if ! wait_for 150 asked; then
    kill -CONT "$late_host"
    kill "$streaming" 2> /dev/null
    wait "$streaming" 2> /dev/null
    echo "    no input method asked the host for a connection within 15 s (running: $(pgrep -x tsubame || echo none)): not checked"
    return 1
  fi
  sleep 0.5
  kill -CONT "$late_host"
  echo "    a new input method ($(pgrep -x tsubame || echo none)) asked; the host went on 0.5 s later"
  sleep 4
  "$tools/type-keys" nihongo space return
  wait_for 30 late_done
  sed 's/^/      /' "$late_state"
  shot late-host
  # Waited for, so that the shell does not report how it ended.
  kill "$streaming" 2> /dev/null
  wait "$streaming" 2> /dev/null
  cp "$late_log" "$evidence/late-host-log.txt" 2> /dev/null || true
  echo "    the input method asked the host for a connection $(questions) times"
  if late_done; then
    echo "    nihongo, Space, Return 4 s later gave 日本語"
  else
    echo "    nihongo, Space, Return 4 s later did not give 日本語"
    return 1
  fi
}
step "a host whose answer comes late"
late_host=$(host_process)
bounded 60 late_probe "$late_host"
in_late=$?
# Never left stopped, whatever happened above.
[ -n "$late_host" ] && kill -CONT "$late_host" 2> /dev/null
pkill -f "$late_state" || true

step "the host"
"$here/agent.sh" status || true

step "the input method's sandbox"
# App Sandbox makes a program's container when it first starts it: the
# input method that was typed through ran in App Sandbox (the signature's
# entitlements are compared with tsubame.entitlements by sign-bundle.sh,
# and check-inference.sh asks the kernel about the running process).
container="$HOME/Library/Containers/$TSUBAME_BUNDLE_ID"
if [ -d "$container" ]; then
  echo "    its container exists: $container"
  in_sandbox=0
else
  echo "    it has no container ($container): it did not run in App Sandbox"
  in_sandbox=1
fi

step "the log"
# Of tsubame's own processes, from the start of this script, kept with the
# evidence; the input method's part here.
log show --start "$began" --style compact \
  --predicate 'process == "tsubame" OR process == "tsubame-host"' \
  > "$evidence/log.txt" 2> /dev/null || true
grep -v 'tsubame-host\[' "$evidence/log.txt" | tail -n 40
# Who asked text-probe where its text is, one call stack of each kind.
cp "$state.stacks" "$evidence/probe-stacks.txt" 2> /dev/null || true
find "$HOME/Library/Logs/DiagnosticReports" -name 'tsubame*' -newer "$app" 2> /dev/null | head
# The input method logs each time an application took more than 20 ms to
# say where the text is (CandidateWindow.swift).
slow=$(sed -n 's/.*took \([0-9]*\) ms to say where the text is.*/\1/p' "$evidence/log.txt" | sort -n)
echo "    answers slower than 20 ms to where the text is: $(printf '%s\n' "$slow" | grep -c .)$(
  [ -n "$slow" ] && echo "; in ms: $(echo $slow)")"

step "result"
[ "$in_textedit" -eq 0 ] && echo "TextEdit: typed nihongo, Space, Return; it holds 日本語" ||
  echo "TextEdit does not hold 日本語"
[ "$in_probe" -eq 0 ] && echo "text-probe: typed nihongo, Space, Return; it holds 日本語" ||
  echo "text-probe does not hold 日本語"
[ "$in_window" -eq 0 ] && echo "the candidate window opened under the phrase, and Return chose the second candidate ($second) from it" ||
  echo "the candidate window was not as expected"
[ "$in_modes" -eq 0 ] && echo "英数 and かな switched Japanese input off and on" ||
  echo "英数 and かな did not do what they should"
[ "$in_forms" -eq 0 ] && echo "Up from the first candidate went to the block of character forms (neko, then Neko), and Return chose Neko from it" ||
  echo "Up from the first candidate did not go to the block of character forms as it should"
[ "$in_sandbox" -eq 0 ] && echo "the input method ran in App Sandbox" ||
  echo "the input method did not run in App Sandbox"
[ "$in_slow" -eq 0 ] && echo "an application slow to answer while it handles a key got every key, soon" ||
  echo "an application slow to answer while it handles a key did not get every key soon"
[ "$in_hostile" -eq 0 ] && echo "an application that answers with values that cannot be did not end the input method" ||
  echo "an application that answers with values that cannot be ended the input method, or conversion after it"
[ "$in_secure" -eq 0 ] && echo "with secure input on, keys went to the application as typed, and nothing was composed or learned" ||
  echo "with secure input on, something was composed or learned, or keys did not arrive as typed"
[ "$in_fed" -eq 0 ] && echo "keys applications made themselves did not reach the input method (M2's guard); the host learned in App Sandbox and outside it, and suggested there what was typed outside" ||
  echo "keys an application made itself reached the input method (M2's guard), or the host did not learn or suggest in App Sandbox or outside it: see the step above"
[ "$in_menu" -eq 0 ] && echo "設定を開く… in the input menu opened the settings app of the bundle, started by launchd" ||
  echo "設定を開く… in the input menu did not open the settings app of the bundle: see the step above"
[ "$in_late" -eq 0 ] && echo "a new input method whose host answered late, then nothing typed for 4 s: every key of nihongo was composed" ||
  echo "a new input method whose host answered late: the keys typed 4 s later were not all composed, or the case was not reached: see the step above"
[ "$from_library" -eq 0 ] &&
  echo "not checked: enabling the copy in /Library, for which System Settings asked nothing (the same bundle in ~/Library was allowed instead; the input method then ran from ${im_program:-nowhere})"
if [ "$process_unchecked" -eq 1 ]; then
  echo "not checked: install.sh's pattern for the input method's process"
elif [ "$in_process_name" -eq 0 ]; then
  echo "install.sh's pattern finds the input method's process"
else
  echo "install.sh's pattern does not find the input method's process"
fi
for app in terminal safari chrome; do
  status_var="in_$app"
  [ "${!status_var}" -eq 0 ] && echo "$app: 日本語 typed and committed" || echo "$app: 日本語 not found"
done
[ "$in_textedit" -eq 0 ] && [ "$in_probe" -eq 0 ] && [ "$in_window" -eq 0 ] &&
  [ "$in_modes" -eq 0 ] && [ "$in_forms" -eq 0 ] && [ "$in_sandbox" -eq 0 ] && [ "$in_slow" -eq 0 ] &&
  [ "$in_hostile" -eq 0 ] && [ "$in_secure" -eq 0 ] && [ "$in_fed" -eq 0 ] &&
  [ "$in_menu" -eq 0 ] && [ "$in_late" -eq 0 ] && [ "$in_process_name" -eq 0 ] &&
  [ "$in_terminal" -eq 0 ] && [ "$in_safari" -eq 0 ] &&
  [ "$in_chrome" -eq 0 ]
