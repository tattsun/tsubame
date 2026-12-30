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
# text, a word whose last ん was typed with one n is converted whole (by
# Return and by a pause), the candidate window opens under the phrase in
# text-probe, 英数 and かな switch Japanese input off and on there, Up
# from the first candidate goes to the block of character forms at the
# bottom of the list and Return commits the one chosen there, ⇧delete takes
# a selected suggestion off for good, a window
# that is slow to say where the text is while it handles a key gets every
# key, one
# that answers with values that cannot be does not end the input method,
# one with secure input on gets every key as it was typed, with nothing
# composed or learned, no key event that an application makes itself
# reaches the input method, in App Sandbox or outside it, while the host
# learns and suggests in both, what is composed stays in its own window
# when the one before says late that it was left, every key typed at once
# into a new window or one brought back to the front is composed, and so
# is every key typed into a new application after its wait (how long
# macOS took to connect it to the input method is measured and
# reported), the input menu's プライベート モード, 発表中は履歴を出さない
# and このアプリでは直接入力 switch on and off (direct input: the keys
# reach the window as typed), its 入力履歴を消去… and 学習した内容を消去…
# ask first and clear, 設定を開く… in the input menu opens the settings
# app of the bundle the input method runs from, started by Launch
# Services (its parent is launchd), a new input method process whose
# host answered it late composes every key typed seconds later, and once
# the installer package has put its files over the tsubame typed through,
# as an update does, typing goes on without logging out, through the new
# files, in applications that were open and in a new one. What the
# candidate window selects is checked against the host's dictionary: the
# test one, or another (Mozc's).
#
# TSUBAME_CLI: the command-line tool, for the host's counts of what it
# learned (without it they are not compared).
# TSUBAME_NEW_APP_WAIT: seconds a window of an application just opened is
# given, once it has the keyboard focus, before its first key (1; see
# below).
# TSUBAME_FIRST_KEY_ROUNDS: rounds of typing as soon as a window comes to
# the front (6).
# TSUBAME_INSTALLED=1: the bundle is in /Library already, put there by the
# signed installer package (release.yml's macos-try,
# ci-try-release.sh), and is not installed again: <tsubame.app> is the
# installed one.
# TSUBAME_PKG: the installer package to install over it at the end (without
# it, one is built from <tsubame.app>).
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
# How long a window of an application just opened is given, once it has
# the keyboard focus, before its first key: macOS 15 connects an
# application to the input method a moment after its window becomes the
# key window, and keys typed before that go to the application as they
# are, never to the input method (docs/macos-frontend.md, "Keys typed
# right after an application opens"). The rounds below measure that time
# on every run and report it, with a warning if it comes to this wait
# (keys it comes too late for fail the round).
new_app_wait=${TSUBAME_NEW_APP_WAIT:-1}
new_app_wait_ms=$(awk -v s="$new_app_wait" 'BEGIN { printf "%d", s * 1000 }')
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
front_is() { [ "$("$tools/ax" front)" = "$1" ]; }
# A text field or text area has the keyboard focus in the application.
text_focused() { "$tools/ax" focus "$1" 2> /dev/null | grep -q '^AXText'; }
# The time, to the millisecond, as `log show` writes it.
clock() { perl -MPOSIX -MTime::HiRes=time -e '$t = time; printf "%s.%03d\n", strftime("%Y-%m-%d %H:%M:%S", localtime $t), ($t - int $t) * 1000'; }
# seen_before <record> <log> <from> <to>: one more line for a round that
# was not intact, if it looks like the loss that docs/macos-frontend.md
# describes ("A key lost as one window replaces another"). All three must
# be so:
#   - by the log, the input method gave back no key (round_log asks only
#     then);
#   - in the window's record, one key came back;
#   - at most 30 ms before that key's line, the application closed a
#     connection to the input method. Both of them log it, for the same
#     process: when an application ends, only the input method does.
# Otherwise it prints nothing, also when the log's times are so far off
# the record's that the connection seems closed after the key. It decides
# nothing: the round has failed already.
seen_before() {
  local after
  [ -s "$1" ] || return 0
  after=$(awk -v from="$3" -v to="$4" '
    function ms(at) { return int(((substr(at, 1, 2) * 60 + substr(at, 4, 2)) * 60 + substr(at, 7)) * 1000 + 0.5) }
    NR == FNR {
      if (/^[0-9-]+ [0-9:.]+ key / && !/ key window$/) key = ms($2)
      if (/^[0-9-]+ [0-9:.]+ came back /) { back++; pressed = key }
      next
    }
    ($1 " " $2) < from || ($1 " " $2) >= to { next }
    / text-probe\[[0-9]+:[0-9a-f]+\] \[com\.apple\.xpc:connection\] .* invalidated because the current process cancelled the connection/ {
      pid = $0; sub(/^.* text-probe\[/, "", pid); sub(/:.*/, "", pid)
      if (pressed - ms($2) >= 0 && pressed - ms($2) <= 30) application[pid] = 1
    }
    / tsubame\[[0-9]+:[0-9a-f]+\] \[com\.apple\.xpc:connection\] .* invalidated because the client process \(pid [0-9]+\) either cancelled the connection/ {
      pid = $0; sub(/^.*client process \(pid /, "", pid); sub(/\).*/, "", pid)
      if (pressed - ms($2) >= 0 && pressed - ms($2) <= 30) method[pid] = pressed - ms($2)
    }
    END {
      if (back != 1) exit
      for (pid in method) if (pid in application && (after == "" || method[pid] < after)) after = method[pid]
      print after
    }' "$1" "$2")
  [ -n "$after" ] || return 0
  echo "      seen before: the key that came back was pressed $after ms after the application closed a connection to the input method (docs/macos-frontend.md, \"A key lost as one window replaces another\")"
}
# round_log <log> <from> <to> [<process> [<record>]]: what the input
# method, and InputMethodKit in it and in the process of the window typed
# into (text-probe), wrote in the system log between the two times, every
# line of it, with the connections of both coming and going, and what that
# says of keys given back (KeysGivenBack.swift) and, given the window's
# record of the round, of a loss seen before (seen_before). The log's times
# can be some ms off the window's record: its "Setting marked text" is the
# record's "mark". Only these kinds of lines are printed, none of which
# names the computer or its user.
round_log() {
  local lines process=${4:-text-probe} came_back=""
  lines=$(awk -v from="$2" -v to="$3" -v typed="$process" \
    'BEGIN { both = " (tsubame|" typed ")\\[[0-9:a-f]+\\] " }
    ($1 " " $2) >= from && ($1 " " $2) < to && $0 ~ both &&
      (/\] \((InputMethodKit|HIToolbox)\) / ||
        / tsubame\[[0-9:a-f]+\] \[.*:input method\] / ||
        /\] \[com\.apple\.xpc:connection\] .*(invalidated|INTERRUPTED|name=com\.apple\.(xpc\.anonymous|inputmethodkit)\.)/)' "$1" |
    sed -E 's/^[0-9-]+ ([0-9:.]+) +[A-Za-z]+ +([A-Za-z -]+)\[[0-9:a-f]+\] +/\1 \2 /' | cut -c1-400)
  echo "      what the system log has of it ($(grep -c . <<< "$lines") lines):"
  sed 's/^/        /' <<< "$lines"
  [ "$process" = text-probe ] && came_back=": one of which the window says \"came back\" never came to it"
  if grep -q 'in the middle of a composition: it came without its client' <<< "$lines"; then
    echo "      by it, the input method gave back a key that came without its client"
  elif grep -q 'in the middle of a composition: ' <<< "$lines"; then
    echo "      by it, the input method gave back a key: $(sed -n 's/.*in the middle of a composition: //p' <<< "$lines" | sort -u | paste -sd ';' -)"
  else
    echo "      by it, the input method gave back no key in the middle of a composition$came_back"
    if [ -n "${5:-}" ]; then
      seen_before "$5" "$1" "$2" "$3"
    fi
  fi
}
# typed <process> <word>: types it, and keeps when, and which application
# was active and whose windows were on the screen just before and after: a
# question of macOS's own in front of them can get keys while the
# application typed into is the active one.
typed() {
  typed_process=$1 typed_word=$2 typed_from=$(clock) typed_before=$("$tools/ax" windows 2>&1)
  "$tools/type-keys" "$2"
  typed_after=$("$tools/ax" windows 2>&1)
}
# keys_handed <from>: the key presses macOS has handed to applications since
# then, as count-keys wrote them down: how many, and how many ms after it
# each came.
handed="$evidence/keys-handed.txt"
keys_handed() {
  awk -v from="$1" 'function ms(t, p) { split(t, p, "[:.]"); return ((p[1] * 60 + p[2]) * 60 + p[3]) * 1000 + p[4] }
    BEGIN { split(from, start, " ") }
    / not counting/ { print "      " $0; next }
    ($1 " " $2) >= from && $3 ~ /^[0-9]+$/ {
      if (!($3 in n)) order[++pids] = $3
      n[$3]++; at[$3] = at[$3] " " (ms($2) - ms(start[2]))
    }
    END { for (i = 1; i <= pids; i++) print order[i], n[order[i]], at[order[i]] }' "$handed" |
    while read -r pid count at; do
      case $pid in
        *[!0-9]*) echo "      $pid $count $at" ;;
        *) echo "      $count to $(basename "$(ps -o comm= -p "$pid" 2> /dev/null || echo "a process that has ended")") ($pid), ms after it: $at" ;;
      esac
    done
}
# typed_log: for a word that is not in the application, what `typed` kept
# and what was logged since.
typed_log() {
  local to log="$tools/typed-log.txt"
  to=$(clock)
  echo "    before the first key, $typed_before"
  echo "    after the last one, $typed_after"
  echo "    now, $("$tools/ax" windows 2>&1)"
  echo "    the key presses macOS handed to applications since $typed_from (the word has ${#typed_word}; the keys typed after it count too):"
  keys_handed "$typed_from"
  # The log arrives a moment late.
  sleep 2
  log show --start "${typed_from%.*}" --style compact \
    --predicate "process == \"tsubame\" OR process == \"$typed_process\"" > "$log" 2> /dev/null || true
  round_log "$log" "$typed_from" "$to" "$typed_process"
}
# probe_log <from>: for a step in text-probe that went wrong, what happened
# since then: what the window got (text-probe's .keys), what TextEdit
# behind it holds (what is composed in one window must never go into
# another), which windows are on the screen, and what was logged. Of the
# input method these are its own lines and InputMethodKit's, which never
# hold what is typed (docs/macos-frontend.md, "What the log says"); the
# window's record holds what this script typed into it.
probe_logs=0
probe_log() {
  local to log
  to=$(clock)
  probe_logs=$((probe_logs + 1))
  log="$evidence/probe-log-$probe_logs.txt"
  echo "    now, $("$tools/ax" windows 2>&1)"
  echo "    TextEdit, behind it, holds: $(textedit)"
  echo "    what the window got since $1:"
  awk -v from="$1" '($1 " " $2) >= from' "$state.keys" | sed 's/^/      /'
  # The log arrives a moment late.
  sleep 2
  log show --start "${1%.*}" --style compact \
    --predicate 'process == "tsubame" OR process == "text-probe" OR process == "TextEdit"' > "$log" 2> /dev/null || true
  round_log "$log" "$1" "$to" "text-probe|TextEdit"
}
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
for tool in tis type-keys ax count-keys; do
  swiftc -O -swift-version 5 "$here/$tool.swift" -o "$tools/$tool"
done
# When macOS hands a key press to which process, from here to the end, for
# typed_log. Never which key.
"$tools/count-keys" > "$handed" 2>&1 &
counting=$!
trap 'kill "$counting" 2> /dev/null' EXIT
# A copy of the command-line tool signed as tsubame's (sign-cli.sh) asks
# the host's Mach service, as the tool does on macOS. A release's host
# answers no command-line tool, which no team signs (docs/ipc-security.md),
# so with a release it is left out.
cli=
if [ -n "${TSUBAME_CLI:-}" ]; then
  built_for=$("$installed/Contents/MacOS/tsubame-host" signing | sed -n 's/^team *//p')
  case "$built_for" in
    none*)
      cli="$tools/tsubame"
      cp "$TSUBAME_CLI" "$cli" && "$here/sign-cli.sh" "$cli" || exit 1
      ;;
    *) echo "a release's host answers no command-line tool: the host's counts are not compared" ;;
  esac
fi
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
# The secure input windows are applications of their own (see below), and
# so are the windows typed into as soon as they come to the front, the
# two of which one is left for the other, and the three of the update.
secure_app="$tools/text-probe-secure.app"
secure_later_app="$tools/text-probe-secure-later.app"
first_app="$tools/text-probe-first.app"
back_app="$tools/text-probe-back.app"
windows_app="$tools/text-probe-windows.app"
left_app="$tools/text-probe-left.app"
next_app="$tools/text-probe-next.app"
updated_app="$tools/text-probe-updated.app"
updated_too_app="$tools/text-probe-updated-too.app"
after_update_app="$tools/text-probe-after-update.app"
for copy in "$secure_app" "$secure_later_app" "$first_app" "$back_app" "$windows_app" "$left_app" "$next_app" \
  "$updated_app" "$updated_too_app" "$after_update_app"; do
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
# For a copy in /Library, System Settings can open its Keyboard pane and
# show no question. So it is asked again once System Settings is quit, and
# if that fails too, the same signed bundle is typed through from
# ~/Library/Input Methods, where the question comes: the rest of the test
# still runs, and the result says so. A person logs out and in after
# installing and adds tsubame in System Settings by hand, which this
# cannot do (docs/macos-testing.md).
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
# already.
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
  # instead, macOS may start either; the pattern is not checked if it
  # starts that one.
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
# As for the other applications (type_into): its window may come later than
# the input method, which can be running already.
wait_for 150 front_is com.apple.TextEdit || echo "    TextEdit is not the active application: $("$tools/ax" front)"
wait_for 150 text_focused com.apple.TextEdit || echo "    no text field has the focus in TextEdit: $("$tools/ax" focus com.apple.TextEdit 2>&1)"
sleep "$new_app_wait"
textedit() {
  "$tools/ax" text com.apple.TextEdit || echo "(TextEdit's text could not be read)"
}
typed TextEdit nihongo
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
[ "$in_textedit" -eq 0 ] || typed_log

step "text-probe"
step_from=$(clock)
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
# TextEdit, in front until now, must have got nothing of it.
behind=$(textedit)
case "$behind" in
  "$text"?*)
    echo "    TextEdit, left with $text in it, now holds $behind"
    in_probe=1
    ;;
esac
[ "$in_probe" -eq 0 ] || probe_log "$step_from"

# What text-probe holds and has marked, and what it held when a step began:
# each step below is checked against what it added, so that one step that
# went wrong does not fail those after it.
held_text() { sed -n 's/^text=//p' "$state"; }
marked_text() { sed -n 's/^marked=//p' "$state"; }

step "a word that ends in one n: nihon, Return; nihon, a pause, Return"
# Live conversion is on by default (docs/live-conversion.md, "An `n` at the
# end"). 日本 is the first conversion of にほん in the test dictionary and in
# Mozc's; the reading without its last key, にほ, has another or none.
step_from=$(clock)
one_n_done() { [ "$(held_text)" = "${before}日本" ] && probe_has "marked="; }
one_n_shown() { probe_has "marked=日本" || one_n_done; }
one_n_probe() {
  local shown
  # Return soon after the last key: the first one shows the conversion, the
  # second commits it. (On a slow runner the pause may have shown it
  # already, and the first commits.)
  before=$(held_text)
  "$tools/type-keys" nihon return
  wait_for 30 one_n_shown
  shown=$(marked_text)
  echo "    nihon, Return: marked ${shown:-(nothing)}"
  shot one-n-return
  [ -n "$shown" ] && "$tools/type-keys" return
  wait_for 30 one_n_done || { show; return 1; }
  # Without Return: the pause converts it, and one Return commits.
  before=$(held_text)
  "$tools/type-keys" nihon
  echo "    nihon: marked $(marked_text)"
  wait_for 30 probe_has "marked=日本"
  shown=$(marked_text)
  echo "    after a pause: marked ${shown:-(nothing)}"
  shot one-n-pause
  "$tools/type-keys" return
  wait_for 30 one_n_done
  show
  [ "$shown" = 日本 ] && one_n_done
}
one_n_probe
in_one_n=$?
[ "$in_one_n" -eq 0 ] || probe_log "$step_from"

step "the candidate window: neko, Space, Space, Return"
# The dictionary the host converts with decides which candidates come
# after the first: the test dictionary (a few words, from
# crates/tsubame-core/tests/fixtures/mozc-mini), in the bundle macos.yml
# builds, has 猫 and ネコ for ねこ; Mozc's, in a release and in the package
# for trying it by hand, has 猫, ねこ, ネコ and many more.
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
step_from=$(clock)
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
[ "$in_window" -eq 0 ] || probe_log "$step_from"

step "modes: 英数, abc, かな, neko, Space, Return"
# 英数 switches Japanese input off (the keys reach the window as they
# are), かな on again.
step_from=$(clock)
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
[ "$in_modes" -eq 0 ] || probe_log "$step_from"

step "the block of character forms: neko, Space, Up, Up, Return"
# Up from the first candidate goes round to the end of the list: the block
# of character forms at its bottom (docs/candidate-list.md), すべて小文字
# last, 先頭だけ大文字 above it. Photographed with the window open on it.
converted() { [ "$(marked_text)" = "$first" ] || [ "$(marked_text)" = "$second" ]; }
step_from=$(clock)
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
[ "$in_forms" -eq 0 ] || probe_log "$step_from"

step "suggestions: niho, Tab, ⇧delete"
# The line under the list says the key that matters now: tab to select an
# entry, then ⇧delete to take it off. The window keeps its size and its place
# when the one takes the other's. The Mac's delete key is Backspace; with
# Shift it takes the selected entry off, and the entry is not offered again,
# though the dictionary has it. Photographed before and after Tab, in light
# and in dark. (Some step above committed 日本 and 日本語, so the entries come
# from the input history as well as from the dictionary.)
step_from=$(clock)
list_frame() { sed -n 's/^candidate=//p' "$state"; }
suggestions_probe() {
  local plain chosen kana offered next again dark
  before=$(held_text)
  nothing_marked() { [ "$(held_text)" = "$before" ] && probe_has "marked="; }
  "$tools/type-keys" niho
  wait_for 30 candidate_shown || { show; return 1; }
  sleep 0.5
  plain=$(list_frame)
  kana=$(marked_text)
  shot suggestions
  "$tools/type-keys" tab
  entry_marked() { [ -n "$(marked_text)" ] && [ "$(marked_text)" != "$kana" ]; }
  wait_for 30 entry_marked || { show; return 1; }
  sleep 0.5
  offered=$(marked_text)
  chosen=$(list_frame)
  shot suggestions-selected
  echo "    the list: $plain; with $offered selected: $chosen"
  if "$tools/ax" appearance dark; then
    dark=1
    sleep 1
    shot suggestions-selected-dark
  fi
  "$tools/type-keys" shift+backspace
  another_marked() { [ -n "$(marked_text)" ] && [ "$(marked_text)" != "$offered" ]; }
  wait_for 30 another_marked
  next=$(marked_text)
  "$tools/type-keys" escape escape escape
  wait_for 30 nothing_marked || { show; return 1; }
  "$tools/type-keys" niho
  sleep 1
  [ -z "${dark:-}" ] || shot suggestions-dark
  "$tools/type-keys" tab
  sleep 0.5
  again=$(marked_text)
  "$tools/type-keys" escape escape escape
  [ -z "${dark:-}" ] || "$tools/ax" appearance light
  wait_for 30 nothing_marked || { show; return 1; }
  echo "    ⇧delete on $offered: then ${next:-(nothing)}; typed again, Tab: ${again:-(nothing)}"
  [ -n "$plain" ] && [ "$plain" = "$chosen" ] || { echo "    the window did not keep its size and its place"; return 1; }
  [ "$next" != "$offered" ] && [ -n "$again" ] && [ "$again" != "$offered" ]
}
suggestions_probe
in_suggestions=$?
[ "$in_suggestions" -eq 0 ] || probe_log "$step_from"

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
  local name=$1 id=$2 shot_name=$3 wait=$4 how=$5 text process=$1
  [ "$name" = Chrome ] && process="Google Chrome"
  wait_for 150 front_is "$id" || echo "    $name is not the active application: $("$tools/ax" front)"
  if [ "$wait" = page ]; then
    wait_for 150 page_ready "$id" || echo "    the page is not there: $(held "$id" title)"
  elif ! wait_for 150 text_focused "$id"; then
    echo "    no text field has the focus in $name: $("$tools/ax" focus "$id" 2>&1)"
    "$tools/ax" click "$id" AXTextArea
    wait_for 50 text_focused "$id" || echo "    still none"
  fi
  # Each of these applications was opened for its step.
  sleep "$new_app_wait"
  [ "$wait" = focus ] && echo "    the focus: $("$tools/ax" focus "$id" 2>&1)"
  [ "$how" = title ] && echo "    the title: $(held "$id" title)"
  echo "    the input source: $("$tools/tis" current)"
  typed "$process" nihongo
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
    *"(composing)"*) ;;
    *日本語*) return 0 ;;
  esac
  typed_log
  return 1
}
# kill_tree <pid>: the process and every process it started.
kill_tree() {
  local child
  kill -STOP "$1" 2> /dev/null
  for child in $(pgrep -P "$1"); do kill_tree "$child"; done
  kill -TERM "$1" 2> /dev/null
  kill -CONT "$1" 2> /dev/null
}
# bounded <seconds> <command...>: the command, stopped if it takes longer:
# an application that hangs must not use up the job's time.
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
# handling a key, and at once otherwise, as an application may that is
# busy with the key (docs/macos-frontend.md). The input method must never
# ask while a key is handled, so all the keys arrive, and soon: nihongo,
# Space, Return with keys 50 ms apart, then 150 ms apart (a person's pace,
# slow enough for the input method's question to come between keys).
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
    typed_log
    return 1
  fi
}
step "Terminal"
bounded 90 terminal
in_terminal=$?

# TSUBAME_TERMINAL_ROUNDS more times (CI's input terminal_rounds; none by
# default): TextEdit to the front and Terminal back, then at once
# nihongo, Space, Return, Return, as above, each round a fresh start:
# Terminal can lose keys typed while it says where the text is
# (docs/macos-frontend.md, "The candidate window"). A round is intact if
# the shell ran 日本語 as a command. Every other round types at a person's
# pace, 150 ms from key to key, so that the input method's question of
# where the text is (asked once the keys pause for 50 ms) falls between
# keys; the others at type-keys' 50 ms.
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
  # Asked through the Accessibility API, it does not say that the page's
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
secure_has() { grep -qxF "$1" "$secure_state" 2> /dev/null; }
marks() { sed -n 's/^marks=//p' "$secure_state"; }
learned() {
  [ -n "$cli" ] || return 0
  { "$cli" learning status; "$cli" suggest status; } 2>&1 | grep -E '^(learned|history entries)'
}
# What the window holds while secure input is on depends on more than
# tsubame: macOS takes a Japanese input source away when secure input comes
# on, and selects an ASCII one. So the test selects tsubame again while
# secure input is on, as a person could from the input menu, and says
# whether macOS let it: only then do the keys reach tsubame's own check (it
# asks for every key, and composes, sends and learns nothing while secure
# input is on). Once secure input is off again, macOS may not give that
# application's windows to the input method again even with tsubame
# selected (no activateServer in the log); other applications get it. So
# each case is an application of its own, and the one that needs the input
# method comes first.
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
  # An application just opened: typed at once, the first keys can reach it
  # unconverted, before macOS has connected it to the input method.
  sleep "$new_app_wait"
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
# events they make and hand on in each of the ways an application has: to
# their own input context, to their own event queue, to their own window,
# and as Quartz events posted to their own process. The input method must
# never get them. If it did, an application could have tsubame suggest
# what was typed in other applications and read it back, or teach the host
# what to offer everywhere. macOS does not hand them on, and that is why
# applications in App Sandbox learn and get suggestions on macOS like any
# other (docs/macos-frontend.md, "Applications in App Sandbox"). So this
# step is a guard: if macOS ever gives an application's own keys to the
# input method, it fails and says why that matters. The window outside App
# Sandbox first commits a phrase typed with key events, so that its own
# keys would find it among the suggestions; the one in App Sandbox checks
# that the host learns there and suggests that phrase.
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
  # An application just opened, as in the secure input step.
  sleep "$new_app_wait"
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
      echo "    the input method did not get them"
      continue
    fi
    echo "    GUARD FAILED: the input method got key events the application made itself ($how)."
    echo "    An application could so read what was typed in other applications through the suggestions, and teach the host what to offer everywhere."
    echo "    Applications in App Sandbox learn and get suggestions on macOS only because this did not happen: see docs/macos-frontend.md, Applications in App Sandbox, before anything else."
    failed=1
    # Nothing left marked for the next way.
    "$tools/type-keys" escape escape
    wait_for 30 fed_has "marked=" || true
  done
  return "$failed"
}
fed_probe() {
  local pid before after phrase failed=0
  # Without the tool, the suggestion in App Sandbox below still shows that
  # the host learned what was typed outside it.
  [ -n "$cli" ] || echo "    no command-line tool: the host's counts are not compared"

  echo "    outside App Sandbox"
  fed_state="$tools/self-probe.txt"
  pid=$(fed_window "$probe") || return 1
  before=$(learned)
  "$tools/type-keys" sakanawotaberu space return
  wait_for 30 fed_matches "text=.+" && wait_for 30 fed_has "marked="
  phrase=$(fed_value text)
  after=$(learned)
  echo "    sakanawotaberu, Space, Return gave $phrase; the host: $(echo $before) before, $(echo $after) after"
  if [ -z "$phrase" ]; then
    echo "    nothing was committed in an application outside App Sandbox"
    failed=1
  elif [ -n "$cli" ] && [ "$after" = "$before" ]; then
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
  if [ -z "$cli" ]; then
    :
  elif [ "$after" != "$before" ]; then
    echo "    the host learned here too: $(echo $before) before, $(echo $after) after"
  else
    echo "    the host learned nothing in App Sandbox: $(echo $after)"
    failed=1
  fi
  # The phrase committed outside, offered here: sakanawota, then Tab,
  # which selects the first suggestion (the Kotoeri key table). Only that
  # phrase begins with さかなをた: the commit's other history entries are
  # shorter (魚を, which sakanawo would offer), and the test dictionary has
  # no such word. Without a suggestion, Tab converts (into something like
  # 魚をた).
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

# Keys typed as soon as a window comes to the front (docs/macos-frontend.md,
# "Keys typed right after an application opens"): TSUBAME_FIRST_KEY_ROUNDS
# rounds (6 by default) of nihongo, Space, Return, in turn into
#   - a new application: a text-probe opened for the round, as the secure
#     input step does. macOS connects a new application to the input
#     method a moment after its window becomes the key window, and keys
#     typed before that go to the application as they are; these rounds
#     are given the new application's wait first, as the other steps, and
#     measure the moment: from the window's becoming the key window (in
#     text-probe's .keys) to the input method's activation for it (in
#     tsubame's log), the last one from the round's start to the window's
#     first key. Not the first one after the window's line: macOS 26
#     activates the input method as it makes the window key, so the
#     activation can be logged some ms before the window writes that it is
#     key. An activation later than the wait is reported with its numbers,
#     and fails nothing by itself: a key it came too late for is a key
#     lost, which fails the round;
#   - a new window of an application in front: text-probe in `windows`
#     mode, which opens one in place of its window, as a new document;
#   - a window brought back to the front after TextEdit, as Command-Tab
#     does.
# The last two are typed as soon as the window says it is the key window
# (within 0.15 s: it writes its file every 50 ms, read every 0.1 s). A
# round is intact if the input method put in the first text of the round
# (text-probe's .keys says who did: the input method, or the key
# bindings, for a key that went to the application itself) and the window
# holds 日本語 more than before, with nothing marked. Every round shows
# the input method's activations and its line about its first key after
# one (Session.swift); a round that is not intact also shows what the
# window got and all the input method logged (round_log). The log of
# tsubame and of the windows' processes goes to the evidence.
first_rounds=${TSUBAME_FIRST_KEY_ROUNDS:-6}
back_state="$tools/first-back.txt"
windows_state="$tools/first-windows.txt"
first_has() { grep -qxF "$2" "$1" 2> /dev/null; }
first_value() { sed -n "s/^$2=//p" "$1" 2> /dev/null; }
# ms_between <time> <later time>, both as clock writes them, on one day;
# negative if the second is the earlier, rounded to the millisecond.
ms_between() {
  awk -v a="$1" -v b="$2" 'function s(x, t) { split(substr(x, 12), t, ":"); return t[1] * 3600 + t[2] * 60 + t[3] }
    BEGIN { d = (s(b) - s(a)) * 1000; if (d < 0) d -= 0.5; else d += 0.5; printf "%d\n", d }'
}
# first_kind <round>: new, window or back.
first_kind() {
  case $(($1 % 3)) in
    1) echo new ;;
    2) echo window ;;
    *) echo back ;;
  esac
}
first_words() {
  case $1 in
    new) echo "a new application" ;;
    window) echo "a new window of the application in front" ;;
    *) echo "a window back in front" ;;
  esac
}
# first_round <round>
first_round() {
  local round=$1 kind file before seen windows pid first_text finished
  kind=$(first_kind "$round")
  case $kind in
    new)
      file="$tools/first-tsubame-new-$round.txt"
      open -n "$first_app" --args "$file"
      ;;
    window)
      file=$windows_state
      open "$windows_app"
      wait_for 50 first_has "$file" "key=true" || echo "    round $round: the window of the application in front is not the key window"
      # Settled in front before the new window opens.
      sleep 1
      windows=$(first_value "$file" window)
      pid=$(pgrep -f "$windows_state" | head -n 1)
      kill -USR1 "$pid"
      wait_for 30 first_has "$file" "window=$((windows + 1))" || echo "    round $round: no new window"
      ;;
    back)
      file=$back_state
      open -a TextEdit
      wait_for 50 front_is com.apple.TextEdit || echo "    round $round: TextEdit did not come to the front"
      wait_for 30 first_has "$file" "key=false" || echo "    round $round: the window is still the key window"
      open "$back_app"
      ;;
  esac
  before=$(first_value "$file" text)
  seen=0
  [ -f "$file.keys" ] && seen=$(wc -l < "$file.keys")
  if ! wait_for 100 first_has "$file" "key=true"; then
    echo "    round $round ($(first_words "$kind")): its window did not become the key window"
    return 1
  fi
  [ "$kind" = new ] && sleep "$new_app_wait"
  "$tools/type-keys" nihongo space return
  sleep 1
  first_text=$(tail -n +$((seen + 1)) "$file.keys" 2> /dev/null | grep -E '^[0-9-]+ [0-9:.]+ (insert|mark) ' | head -n 1)
  wait_for 50 first_has "$file" "text=${before}日本語" && wait_for 10 first_has "$file" "marked="
  finished=$?
  if [ "$finished" -eq 0 ] && [ "${first_text%by the input method}" != "$first_text" ]; then
    echo "    round $round ($(first_words "$kind")): $(first_value "$file" text | sed "s/^$before//")"
    return 0
  fi
  echo "    round $round ($(first_words "$kind")): not intact: $(grep -E '^(text|marked|source)=' "$file" | tr '\n' ' ')"
  echo "      what the window got:"
  tail -n +$((seen + 1)) "$file.keys" 2> /dev/null | tee "$tools/first-lost-tsubame-$round.keys" | sed 's/^/        /'
  return 1
}
first_keys() {
  local round kind from lost=0 late=0 log="$evidence/first-keys-tsubame-log.txt"
  local lost_new=0 lost_window=0 lost_back=0 keys key pressed activated gap lead gaps="" leads=""
  local lost_rounds=""
  # The applications whose windows come back, opened and left alone first.
  open -n "$back_app" --args "$back_state"
  wait_for 100 first_has "$back_state" "key=true" || echo "    the window to bring back did not open"
  open -n "$windows_app" --args "$windows_state" windows
  wait_for 100 first_has "$windows_state" "key=true" || echo "    the application that opens windows did not open"
  sleep 1
  from=$(clock)
  local marks=()
  for ((round = 1; round <= first_rounds; round++)); do
    marks+=("$(clock)")
    kind=$(first_kind "$round")
    if ! first_round "$round"; then
      lost=$((lost + 1))
      lost_rounds="$lost_rounds $round"
      case $kind in
        new) lost_new=$((lost_new + 1)) ;;
        window) lost_window=$((lost_window + 1)) ;;
        *) lost_back=$((lost_back + 1)) ;;
      esac
    fi
    [ "$kind" = new ] && pkill -f "$tools/first-tsubame-new-$round.txt"
  done
  marks+=("$(clock)")
  pkill -f "$back_state" || true
  pkill -f "$windows_state" || true
  # The log arrives a moment late.
  sleep 2
  log show --start "${from%.*}" --style compact \
    --predicate 'process == "tsubame" OR process == "text-probe"' \
    > "$log" 2> /dev/null || true
  echo "    the input method's activations and its lines about the first key, each round:"
  for ((round = 1; round <= first_rounds; round++)); do
    awk -v from="${marks[round - 1]}" -v to="${marks[round]}" \
      '($1 " " $2) >= from && ($1 " " $2) < to && !/text-probe\[/ && /first key|not activated|Activate Server|Deactivate Server/' "$log" |
      sed -E 's/^[0-9-]+ ([0-9:.]+) +[A-Za-z]+ +([A-Za-z-]+)\[[0-9:a-f]+\] +/\1 \2 /' | cut -c1-400 |
      sed "s/^/      round $round: /"
  done
  for round in $lost_rounds; do
    echo "    round $round ($(first_words "$(first_kind "$round")")), not intact:"
    round_log "$log" "${marks[round - 1]}" "${marks[round]}" text-probe "$tools/first-lost-tsubame-$round.keys"
  done
  # In each new application: the input method's activation for its
  # window, the last one from the round's start to the window's first key
  # (an activation logged a few ms before the window wrote that it was
  # key is that window's), how long after the window became the key
  # window it came (negative: logged before), and how long before the
  # first key.
  for ((round = 1; round <= first_rounds; round++)); do
    [ "$(first_kind "$round")" = new ] || continue
    keys="$tools/first-tsubame-new-$round.txt.keys"
    cp "$keys" "$evidence/first-keys-tsubame-new-$round.txt" 2> /dev/null
    key=$(grep -m 1 ' key window$' "$keys" 2> /dev/null | cut -c1-23)
    pressed=$(grep -m 1 -E '^[0-9-]+ [0-9:.]+ key .* pressed ' "$keys" 2> /dev/null | cut -c1-23)
    activated=""
    [ -n "$pressed" ] && activated=$(awk -v from="${marks[round - 1]}" -v to="$pressed" \
      '($1 " " $2) >= from && ($1 " " $2) < to && !/text-probe\[/ && /Activate Server/ { last = $1 " " $2 } END { if (last != "") print last }' "$log")
    if [ -z "$key" ] || [ -z "$activated" ]; then
      echo "    round $round: no activation of an input method was logged from the round's start to the window's first key (the window became the key window at ${key:-?}, its first key at ${pressed:-?})"
      late=$((late + 1))
      continue
    fi
    gap=$(ms_between "$key" "$activated")
    lead=$(ms_between "$activated" "$pressed")
    gaps="$gaps $gap"
    leads="$leads $lead"
    if [ "$gap" -ge "$new_app_wait_ms" ]; then
      echo "    round $round: macOS activated the input method $gap ms after the window became the key window, later than the $new_app_wait s wait the steps give a new application ($lead ms before the first key)"
      late=$((late + 1))
    fi
  done
  cp "$back_state.keys" "$evidence/first-keys-tsubame-back.txt" 2> /dev/null || true
  cp "$windows_state.keys" "$evidence/first-keys-tsubame-windows.txt" 2> /dev/null || true
  echo "    in each new application, the input method was activated this many ms after its window became the key window:$gaps"
  echo "    and this many ms before the window's first key:$leads"
  local new=$(((first_rounds + 2) / 3)) window=$(((first_rounds + 1) / 3)) back=$((first_rounds / 3))
  echo "    $first_rounds rounds, $((first_rounds - lost)) intact: $((new - lost_new)) of $new into a new application, $((window - lost_window)) of $window into a new window of the application in front, $((back - lost_back)) of $back into a window back in front"
  if [ "$late" -gt 0 ]; then
    echo "    warning: in $late of $new new applications the activation came later than the wait or was not seen (fails nothing by itself: see the rounds)"
  fi
  [ "$lost" -eq 0 ]
}
step "keys typed as soon as a window comes to the front, $first_rounds rounds"
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
bounded $((40 + 12 * first_rounds)) first_keys
in_first=$?
pkill -f "$tools/first-" || true

# A window left for another keeps what was composed in it, and gets nothing
# of what is composed in the other, however late its application says that
# it was left (ClientInUse.swift). Every application says that on its own,
# so one that is busy as the user turns to another says it when that one is
# typed into already. Two applications, each a text-probe:
#   - in time: neko in the first, then the second to the front;
#   - late, with nothing composed in the first, then with neko: the first
#     is stopped (SIGSTOP) as the second comes to the front, and goes on
#     (SIGCONT) once nihongo is composed there. Space and Return must give
#     日本語 in the second, and the first must hold its own text alone.
left_state="$tools/left-probe.txt"
next_state="$tools/next-probe.txt"
left_value() { sed -n "s/^$2=//p" "$1" 2> /dev/null; }
left_has() { grep -qxF "$2" "$1" 2> /dev/null; }
left_marked() { [ -n "$(left_value "$1" marked)" ]; }
# left_neko <text before>: the first window holds what neko was composed to
# besides, with live conversion or without, and nothing is marked.
left_neko() {
  local added
  added=$(left_value "$left_state" text)
  added=${added#"$1"}
  left_has "$left_state" "marked=" && { [ "$added" = ねこ ] || [ "$added" = 猫 ] || [ "$added" = ネコ ]; }
}
# left_front <app> <state>: brings the application's window to the front.
left_front() {
  open "$1"
  wait_for 50 left_has "$2" "key=true" || { echo "    $(basename "$1" .app) did not come to the front"; return 1; }
  sleep "$new_app_wait"
}
# left_turn <what is composed in the first: neko, or nothing>
left_turn() {
  local pid before other failed=0
  left_front "$left_app" "$left_state" || return 1
  before=$(left_value "$left_state" text)
  if [ -n "$1" ]; then
    "$tools/type-keys" "$1"
    wait_for 30 left_marked "$left_state" || { echo "    $1 was not composed in the first window"; return 1; }
  fi
  # The input method's question of where the text is, answered.
  sleep 0.5
  pid=$(pgrep -f "$left_state" | head -n 1)
  other=$(left_value "$next_state" text)
  kill -STOP "$pid"
  if left_front "$next_app" "$next_state"; then
    "$tools/type-keys" nihongo
    wait_for 30 left_marked "$next_state" || echo "    nihongo was not composed in the second window"
  else
    failed=1
  fi
  echo "    the second window before the first says that it was left: marked $(left_value "$next_state" marked)"
  kill -CONT "$pid"
  wait_for 50 left_has "$left_state" "key=false" || echo "    the first window is still the key window"
  sleep 1
  "$tools/type-keys" space return
  wait_for 30 left_has "$next_state" "text=${other}日本語"
  echo "    the second window holds $(left_value "$next_state" text) (before: ${other:-nothing}); the first, $(left_value "$left_state" text) (before: ${before:-nothing})"
  left_has "$next_state" "text=${other}日本語" && left_has "$next_state" "marked=" ||
    { echo "    the second window does not hold what was composed in it"; failed=1; }
  if [ -n "$1" ]; then
    wait_for 30 left_neko "$before" || { echo "    the first window does not hold what was composed in it, and that alone"; failed=1; }
  else
    left_has "$left_state" "text=$before" && left_has "$left_state" "marked=" ||
      { echo "    the first window got what was not composed in it"; failed=1; }
  fi
  return "$failed"
}
left_probe() {
  local from to before failed=0 log="$evidence/left-log.txt"
  from=$(clock)
  open -n "$next_app" --args "$next_state"
  wait_for 100 left_has "$next_state" "key=true" || echo "    the second window did not open"
  open -n "$left_app" --args "$left_state"
  wait_for 100 left_has "$left_state" "key=true" || echo "    the first window did not open"
  sleep "$new_app_wait"

  echo "    left in time, with neko composed"
  before=$(left_value "$left_state" text)
  "$tools/type-keys" neko
  wait_for 30 left_marked "$left_state" || echo "    neko was not composed in the first window"
  left_front "$next_app" "$next_state" || failed=1
  if wait_for 30 left_neko "$before" && left_has "$next_state" "text="; then
    echo "    the first window holds $(left_value "$left_state" text), the second nothing"
  else
    echo "    the first window holds $(left_value "$left_state" text), marked $(left_value "$left_state" marked); the second $(left_value "$next_state" text)"
    failed=1
  fi

  echo "    left late, with nothing composed"
  left_turn "" || failed=1
  echo "    left late, with neko composed"
  left_turn neko || failed=1
  shot left-probe
  to=$(clock)
  cp "$left_state.keys" "$evidence/left-probe-keys.txt" 2> /dev/null
  cp "$next_state.keys" "$evidence/left-next-keys.txt" 2> /dev/null
  # The log arrives a moment late.
  sleep 2
  log show --start "${from%.*}" --style compact \
    --predicate 'process == "tsubame" OR process == "text-probe"' > "$log" 2> /dev/null || true
  # Whether the first window was left late at all: an activation with
  # another before it that no deactivation has followed yet.
  awk -v from="$from" -v to="$to" '($1 " " $2) >= from && ($1 " " $2) < to && !/text-probe\[/ && /Activate Server|Deactivate Server|Inserting text/' "$log" |
    sed -E 's/^[0-9-]+ ([0-9:.]+) +[A-Za-z]+ +tsubame\[[0-9:a-f]+\] +/      \1 /'
  if [ "$failed" -ne 0 ]; then
    echo "    what the first window got:"
    sed 's/^/      /' "$left_state.keys"
    echo "    what the second window got:"
    sed 's/^/      /' "$next_state.keys"
    round_log "$log" "$from" "$to"
  fi
  return "$failed"
}
step "a window left for another, in time and late"
"$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese" > /dev/null 2>&1
bounded 120 left_probe
in_left=$?
# Never left stopped, whatever happened above.
pkill -CONT -f "$left_state" || true
pkill -f "$left_state" || true
pkill -f "$next_state" || true

# The input method's own items in the input menu (InputMenu.swift,
# src/menu.rs, Question.swift), chosen through the Accessibility API with
# text-probe in front and tsubame selected, as a person chooses them.
# Each switch has its check mark the next time the menu opens, and loses
# it when chosen again: プライベート モード (with it on, 日本語 is still
# converted and the host keeps nothing of it), 発表中は履歴を出さない, and
# このアプリでは直接入力 (with it on, the keys reach text-probe as typed,
# nothing marked or kept; off again, they are converted). The two items
# that clear ask first, in a window of the input method's own: キャンセル
# leaves everything as it was, 消去 clears, and a second window says so.
# With the command-line tool, the host's settings and counts are compared
# too; without it (a release's host answers none), the menu's marks and
# the windows' words are what is checked.
privacy_state="$tools/privacy-probe.txt"
privacy_has() { grep -qxF "$1" "$privacy_state" 2> /dev/null; }
privacy_text() { sed -n 's/^text=//p' "$privacy_state"; }
privacy_marks() { sed -n 's/^marks=//p' "$privacy_state"; }
# menu_open <file>: opens the input menu and writes its items to the file.
menu_open() {
  "$tools/ax" menuextra com.apple.TextInputMenuAgent > "$1" 2>&1 && return 0
  sed 's/^/    /' "$1"
  return 1
}
# item_state <file> <title>: on (it has a check mark), off, disabled or
# missing.
item_state() {
  local line
  line=$(grep -E "^item: $2( \(checked\))?( \(disabled\))?\$" "$1" | head -n 1)
  case "$line" in
    "") echo missing ;;
    *"(disabled)") echo disabled ;;
    *"(checked)") echo on ;;
    *) echo off ;;
  esac
}
# menu_pick <title>: opens the input menu and chooses the item.
menu_pick() {
  menu_open "$tools/input-menu-now.txt" || return 1
  "$tools/ax" menuitem com.apple.TextInputMenuAgent "$1" 2>&1 | sed 's/^/    /'
  sleep 0.5
}
# marked_now <title> <shot>: the item's state when the menu opens next;
# photographed with it open, then closed with Escape. A key typed at once
# after that may reach neither text-probe nor the input method, so the menu
# is given a moment to close.
marked_now() {
  local menu="$tools/input-menu-now.txt"
  menu_open "$menu" || { echo missing; return; }
  [ -z "$2" ] || shot "$2"
  "$tools/type-keys" escape > /dev/null 2>&1
  sleep 1
  item_state "$menu" "$1"
}
host_setting() { [ -z "$cli" ] || "$cli" settings get "$1" 2> /dev/null; }
host_is() { [ -z "$cli" ] || [ "$(host_setting "$1")" = "$2" ]; }
direct_listed() { tr ' ' '\n' <<< "$(host_setting direct.apps)" | grep -qxF "$TSUBAME_BUNDLE_ID.text-probe"; }
direct_unlisted() { [ -z "$cli" ] || ! direct_listed; }
# switch_item <title> <setting> <value with the mark> <value without>
# <shot>: chooses the item twice, and checks its mark and the setting
# after each.
switch_item() {
  local now failed=0
  menu_pick "$1" || return 1
  now=$(marked_now "$1" "$5")
  if [ "$now" = on ] && wait_for 30 host_is "$2" "$3"; then
    echo "    $1: chosen, it has its check mark${cli:+, and $2 is $3}"
  else
    echo "    $1: chosen, the item is $now${cli:+, and $2 is $(host_setting "$2")}; expected on${cli:+ and $3}"
    failed=1
  fi
  menu_pick "$1" || return 1
  now=$(marked_now "$1" "")
  if [ "$now" = off ] && wait_for 30 host_is "$2" "$4"; then
    echo "    $1: chosen again, no check mark${cli:+, and $2 is $4}"
  else
    echo "    $1: chosen again, the item is $now${cli:+, and $2 is $(host_setting "$2")}; expected off${cli:+ and $4}"
    failed=1
  fi
  return "$failed"
}
# pressed <title> <file>: ax's output in the file says it pressed the
# button.
pressed() { grep -qE "^ax: (pressed $1( .*)?|AXPress said .*; clicked $1 at .*)\$" "$2"; }
# clear_item <title> <said> <shot>: the item's question answered キャンセル,
# then 消去; what the windows said.
clear_item() {
  local answer="$tools/question.txt"
  menu_pick "$1" || return 1
  "$tools/ax" press "$TSUBAME_BUNDLE_ID" キャンセル > "$answer" 2>&1
  sed 's/^/    /' "$answer"
  pressed キャンセル "$answer" || { echo "    $1 asked nothing that could be answered キャンセル"; return 1; }
  [ "$(learned)" = "$before" ] || { echo "    $1, キャンセル: the host's counts changed: $(echo $before) before, $(echo $(learned)) after"; return 1; }
  menu_pick "$1" || return 1
  sleep 0.5
  shot "$3"
  "$tools/ax" press "$TSUBAME_BUNDLE_ID" 消去 > "$answer" 2>&1
  sed 's/^/    /' "$answer"
  pressed 消去 "$answer" || { echo "    $1 had no 消去 to press"; return 1; }
  sleep 0.5
  shot "$3-done"
  "$tools/ax" press "$TSUBAME_BUNDLE_ID" OK > "$answer" 2>&1
  sed 's/^/    /' "$answer"
  grep -qF "the dialog says: $2" "$answer" || { echo "    $1: no window said $2"; return 1; }
}
privacy_probe() {
  local menu="$tools/input-menu-privacy.txt" title before after failed=0
  [ -n "$cli" ] || echo "    no command-line tool: the host's settings and counts are not compared"
  open -n "$probe" --args "$privacy_state"
  wait_for 100 privacy_has "key=true" || echo "    text-probe's window did not become the key window"
  sleep "$new_app_wait"
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
  sleep 1
  menu_open "$menu" || { shot input-menu-privacy; return 1; }
  "$tools/type-keys" escape > /dev/null 2>&1
  for title in "プライベート モード" 発表中は履歴を出さない このアプリでは直接入力 入力履歴を消去… 学習した内容を消去…; do
    if [ "$(item_state "$menu" "$title")" != off ]; then
      echo "    the input menu: $title is $(item_state "$menu" "$title"), not there to be chosen without a check mark"
      failed=1
    fi
  done
  grep -E '^item: (プライベート モード|発表中は|このアプリでは|入力履歴を|学習した内容を|設定を開く)' "$menu" | sed 's/^/    /'
  [ "$failed" -eq 0 ] || return 1

  switch_item "プライベート モード" private on off menu-private || failed=1
  switch_item 発表中は履歴を出さない suggest.history off on menu-presenting || failed=1

  echo "    プライベート モード on: nihongo, Space, Return"
  menu_pick "プライベート モード" || return 1
  before=$(learned)
  title=$(privacy_text)
  "$tools/type-keys" nihongo space return
  if wait_for 50 privacy_has "text=${title}日本語" && privacy_has "marked=" && [ "$(learned)" = "$before" ]; then
    echo "    converted to 日本語, and the host kept nothing${cli:+ ($(echo $before))}"
  else
    echo "    the window holds $(privacy_text); the host: $(echo $before) before, $(echo $(learned)) after"
    failed=1
  fi
  menu_pick "プライベート モード" || return 1
  wait_for 30 host_is private off || { echo "    private mode did not go off"; failed=1; }

  # Typed as soon as the item is chosen, as a person would; the check
  # mark is looked at afterwards.
  echo "    このアプリでは直接入力"
  before=$(learned)
  title=$(privacy_text)
  after=$(privacy_marks)
  menu_pick このアプリでは直接入力 || return 1
  "$tools/type-keys" nihongo space
  if wait_for 50 privacy_has "text=${title}nihongo " && privacy_has "marked=" && [ "$(privacy_marks)" = "$after" ] &&
    [ "$(learned)" = "$before" ]; then
    echo "    nihongo, Space reached text-probe as typed, nothing marked${cli:+ or kept}"
  else
    echo "    the window holds $(privacy_text), marked $(($(privacy_marks) - after)) times; the host: $(echo $before) before, $(echo $(learned)) after"
    failed=1
  fi
  shot direct-input
  if [ "$(marked_now このアプリでは直接入力 menu-direct)" != on ] || ! { [ -z "$cli" ] || wait_for 30 direct_listed; }; then
    echo "    chosen, but the item has no check mark${cli:+ or direct.apps does not list text-probe ($(host_setting direct.apps))}"
    failed=1
  fi
  title=$(privacy_text)
  menu_pick このアプリでは直接入力 || return 1
  "$tools/type-keys" nihongo space return
  if wait_for 50 privacy_has "text=${title}日本語" && privacy_has "marked="; then
    echo "    off again: nihongo, Space, Return gave 日本語"
  else
    echo "    off again, the window holds $(privacy_text)"
    failed=1
  fi
  if [ "$(marked_now このアプリでは直接入力 "")" != off ] || ! wait_for 30 direct_unlisted; then
    echo "    chosen again, but the item still has its check mark${cli:+ or direct.apps lists text-probe ($(host_setting direct.apps))}"
    failed=1
  fi

  before=$(learned)
  echo "    入力履歴を消去… (the host: $(echo $before))"
  if clear_item 入力履歴を消去… 入力履歴を消去しました。 clear-history; then
    after=$(learned)
    if [ -n "$cli" ] && ! grep -qE '^history entries +0$' <<< "$after"; then
      echo "    the host still has input history: $(echo $after)"
      failed=1
    fi
  else
    failed=1
  fi
  before=$(learned)
  echo "    学習した内容を消去… (the host: $(echo $before))"
  if clear_item 学習した内容を消去… 学習した内容を消去しました。 clear-learning; then
    after=$(learned)
    if [ -n "$cli" ] && ! grep -qE '^learned +0 ' <<< "$after"; then
      echo "    the host still has what it learned: $(echo $after)"
      failed=1
    fi
  else
    failed=1
  fi
  return "$failed"
}
step "the input menu: tsubame's items"
bounded 240 privacy_probe
in_privacy=$?
# Each key text-probe was given, and each text inserted or marked.
cp "$privacy_state.keys" "$evidence/privacy-probe-keys.txt" 2> /dev/null || true
pkill -f "$privacy_state" || true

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
# check the other's Developer ID signature, which takes longer than that
# the first time in a process (trustd, CodeSigningHelper), so the first
# answer comes late; and the host gives up on a connection that has not
# greeted it within 2 s. Keys typed seconds later must not find that
# connection gone and go to the application as they are.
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
# why_not_started <time>: what there is to see when macOS has not started the
# input method again after that time: the input source chosen, what the
# window says, and what macOS's agent for input methods logged. The agent
# starts them when an application asks for one, and says when it cannot. It
# also stops starting one that ended too often in some minutes, so what it
# says of ends counts from the start of this script.
why_not_started() {
  local log="$evidence/late-host-agent.txt"
  echo "    the input source chosen: $("$tools/tis" current)"
  echo "    the window:"
  sed 's/^/      /' "$late_state" 2> /dev/null
  shot late-host-not-started
  log show --start "$began" --style compact --predicate 'process == "imklaunchagent"' > "$log" 2> /dev/null || true
  echo "    macOS's agent for input methods, of ends and of starts that failed ($(grep -c IMDiedCallback "$log") lines of ends since this script began):"
  grep -E "IMDiedCallback|died too many times|LaunchInputMethod" "$log" | tail -n 12 | cut -c1-240 | sed 's/^/      /'
  echo "    and of being asked for one, since the input method was ended:"
  awk -v from="$1" '($1 " " $2) >= from' "$log" | grep -E "LAUNCH:|IMKXPCEndpoint" |
    tail -n 20 | cut -c1-240 | sed 's/^/      /'
}
# late_probe <the host's process id>
late_probe() {
  local late_host=$1 streaming before ended
  [ -n "$late_host" ] || { echo "    the host is not running"; return 1; }
  before=$(pgrep -x tsubame)
  log stream --style compact --predicate 'process == "tsubame"' > "$late_log" 2>&1 &
  streaming=$!
  sleep 2
  kill -STOP "$late_host"
  ended=$(clock)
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
    why_not_started "$ended"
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

# An update: the installer package puts its files over the tsubame that is
# typed through. The user must be able to go on without logging out
# (docs/macos-installer.md, "Updating without logging out"), in
# applications that were open and in one opened afterwards, with tsubame
# still selected, and through the program just installed.
# First the state of a user who has logged in since tsubame was installed:
# only the copy in /Library, and macOS's agent that starts input methods
# begun anew, which counts how often one ended (the steps above ended it).
bundle="$TSUBAME_INPUT_METHODS/tsubame.app"
key_window_of() { grep -qxF "key=true" "$tools/$1.txt" 2> /dev/null; }
# All of the text: a Return that no input method took puts a line break in.
text_in() { sed -n '/^text=/,/^marked=/p' "$tools/$1.txt" 2> /dev/null | sed '$d'; }
words_in() { text_in "$1" | grep -o 日本語 | grep -c .; }
more_words_in() { [ "$(words_in "$1")" -gt "$2" ]; }
# typed_on <application>: opens it or brings it to the front, as the Dock
# does, and types nihongo, Space, Return until that gives 日本語, for at
# most 10 s.
typed_on() {
  local name before from=$SECONDS tries=0
  name=$(basename "$1" .app)
  open "$1" --args "$tools/$name.txt"
  wait_for 100 key_window_of "$name" || echo "    $name: its window did not become the key window"
  sleep "$new_app_wait"
  while [ $((SECONDS - from)) -lt 10 ]; do
    tries=$((tries + 1))
    before=$(words_in "$name")
    "$tools/type-keys" nihongo space return
    if wait_for 10 more_words_in "$name" "$before"; then
      echo "    $name: 日本語, at try $tries, $((SECONDS - from)) s after it came to the front"
      return 0
    fi
  done
  echo "    $name: no 日本語 in 10 s; it holds $(text_in "$name")"
  return 1
}
# The program file of the input method's process, and the one installed, by
# their numbers in the file system: the path stays the same.
program_running() {
  lsof -a -p "$(pgrep -x tsubame | head -n 1)" -d txt -F in 2> /dev/null |
    awk '/^i/ { file = substr($0, 2) } /^n.*\/Contents\/MacOS\/tsubame$/ { print file; exit }'
}
program_installed() { stat -f %i "$bundle/Contents/MacOS/tsubame"; }
# macOS's agent for input methods begun anew, and tsubame typed through in
# two applications opened after that. (Now and then an application keeps the
# U.S. source selected in between, before anything is updated.)
as_after_login() {
  pkill -f "$tools/text-probe"
  rm -f "$tools/$(basename "$updated_app" .app).txt" "$tools/$(basename "$updated_too_app" .app).txt"
  "$tools/tis" select com.apple.keylayout.US
  launchctl kickstart -k "gui/$(id -u)/com.apple.imklaunchagent" 2> /dev/null || killall imklaunchagent
  pkill -x tsubame
  sleep 1
  "$tools/tis" select "$TSUBAME_BUNDLE_ID.Japanese"
  typed_on "$updated_too_app" && typed_on "$updated_app"
}
update_probe() {
  local pkg=${TSUBAME_PKG:-} from failed=0
  if [ -z "$pkg" ]; then
    pkg="$tools/update.pkg"
    "$here/build-pkg.sh" "$app" "$pkg" > "$tools/build-pkg.txt" 2>&1 ||
      { cat "$tools/build-pkg.txt"; echo "    the package was not built"; return 1; }
  fi
  rm -rf "$HOME/Library/Input Methods/tsubame.app"
  "$tools/tis" register "$bundle"
  as_after_login || { echo "    again, from the start"; as_after_login; } ||
    { echo "    not reached: tsubame could not be typed through before the update"; return 1; }
  # Installer has the front while it puts the files in place.
  open -a Finder
  sleep 1
  from=$(clock)
  echo "    the input method runs file $(program_running) (process $(pgrep -x tsubame)); installing"
  sudo installer -pkg "$pkg" -target / > "$evidence/update-installer.txt" 2>&1 ||
    { cat "$evidence/update-installer.txt"; echo "    installer refused or failed"; return 1; }
  typed_on "$updated_app" || failed=1
  typed_on "$updated_too_app" || failed=1
  typed_on "$after_update_app" || failed=1
  echo "    the input method runs file $(program_running) (process $(pgrep -x tsubame || echo none)); installed is file $(program_installed)"
  [ "$(program_running)" = "$(program_installed)" ] || { echo "    it does not run the program just installed"; failed=1; }
  case "$("$tools/tis" current)" in
    "$TSUBAME_BUNDLE_ID.Japanese "*) ;;
    *) echo "    tsubame is no longer selected, but $("$tools/tis" current)"; failed=1 ;;
  esac
  if [ "$failed" -ne 0 ]; then
    shot update
    echo "    tsubame's input sources, as macOS lists them now:"
    "$tools/tis" list "$TSUBAME_BUNDLE_ID" 2>&1 | sed 's/^/      /'
    log show --start "${from%.*}" --style compact --predicate 'process == "imklaunchagent"' > "$evidence/update-agent.txt" 2> /dev/null || true
    echo "    macOS's agent for input methods since the update:"
    grep -E "IMDiedCallback|died too many times|LaunchInputMethod|LAUNCH:" "$evidence/update-agent.txt" |
      tail -n 12 | cut -c1-240 | sed 's/^/      /'
  fi
  return "$failed"
}
step "an update: the installer package over the tsubame typed through"
bounded 150 update_probe
in_update=$?
pkill -f "$tools/text-probe" || true

step "the host"
"$here/agent.sh" status || true

step "the input method's sandbox"
# App Sandbox makes a program's container when it first starts it: the
# input method that was typed through ran in App Sandbox (the signature's
# entitlements are compared with tsubame.entitlements by
# check-entitlements.py, and check-inference.sh asks the kernel about the
# running process).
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
[ "$in_one_n" -eq 0 ] && echo "nihon with one n at the end was converted to 日本, by Return and by a pause" ||
  echo "nihon with one n at the end was not converted to 日本: see the step above"
[ "$in_window" -eq 0 ] && echo "the candidate window opened under the phrase, and Return chose the second candidate ($second) from it" ||
  echo "the candidate window was not as expected"
[ "$in_modes" -eq 0 ] && echo "英数 and かな switched Japanese input off and on" ||
  echo "英数 and かな did not do what they should"
[ "$in_forms" -eq 0 ] && echo "Up from the first candidate went to the block of character forms (neko, then Neko), and Return chose Neko from it" ||
  echo "Up from the first candidate did not go to the block of character forms as it should"
[ "$in_suggestions" -eq 0 ] && echo "the list of suggestions kept its size and place when an entry was selected, and ⇧delete took the entry off for good" ||
  echo "the list of suggestions, or ⇧delete in it, did not do what it should: see the step above"
[ "$in_sandbox" -eq 0 ] && echo "the input method ran in App Sandbox" ||
  echo "the input method did not run in App Sandbox"
[ "$in_slow" -eq 0 ] && echo "an application slow to answer while it handles a key got every key, soon" ||
  echo "an application slow to answer while it handles a key did not get every key soon"
[ "$in_hostile" -eq 0 ] && echo "an application that answers with values that cannot be did not end the input method" ||
  echo "an application that answers with values that cannot be ended the input method, or conversion after it"
[ "$in_secure" -eq 0 ] && echo "with secure input on, keys went to the application as typed, and nothing was composed or learned" ||
  echo "with secure input on, something was composed or learned, or keys did not arrive as typed"
[ "$in_fed" -eq 0 ] && echo "keys applications made themselves did not reach the input method; the host learned in App Sandbox and outside it, and suggested there what was typed outside" ||
  echo "keys an application made itself reached the input method, or the host did not learn or suggest in App Sandbox or outside it: see the step above"
[ "$in_first" -eq 0 ] && echo "keys typed at once into a new window or one brought back to the front, and into a new application after its wait, were all composed ($first_rounds rounds; when macOS activated the input method in each new application is in the step above)" ||
  echo "keys typed as soon as a window came to the front were not all composed: see the step above"
[ "$in_left" -eq 0 ] && echo "a window left for another, in time or late, kept what was composed in it, and got nothing of what was composed in the other" ||
  echo "what was composed in a window was lost, or went into another, as one was left for the other: see the step above"
[ "$in_privacy" -eq 0 ] && echo "the input menu's プライベート モード, 発表中は履歴を出さない and このアプリでは直接入力 switched on and off, and its two items that clear asked first and cleared" ||
  echo "the input menu's items of tsubame's own did not all do what they should: see the step above"
[ "$in_menu" -eq 0 ] && echo "設定を開く… in the input menu opened the settings app of the bundle, started by launchd" ||
  echo "設定を開く… in the input menu did not open the settings app of the bundle: see the step above"
[ "$in_late" -eq 0 ] && echo "a new input method whose host answered late, then nothing typed for 4 s: every key of nihongo was composed" ||
  echo "a new input method whose host answered late: the keys typed 4 s later were not all composed, or the case was not reached: see the step above"
[ "$in_update" -eq 0 ] && echo "after the installer package was put over it, as an update is, typing went on without logging out, through the new program, in the applications that were open and in a new one" ||
  echo "after the installer package was put over it, as an update is, typing did not go on as it should: see the step above"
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
[ "$in_textedit" -eq 0 ] && [ "$in_probe" -eq 0 ] && [ "$in_one_n" -eq 0 ] && [ "$in_window" -eq 0 ] &&
  [ "$in_modes" -eq 0 ] && [ "$in_forms" -eq 0 ] && [ "$in_suggestions" -eq 0 ] && [ "$in_sandbox" -eq 0 ] && [ "$in_slow" -eq 0 ] &&
  [ "$in_hostile" -eq 0 ] && [ "$in_secure" -eq 0 ] && [ "$in_fed" -eq 0 ] &&
  [ "$in_first" -eq 0 ] && [ "$in_left" -eq 0 ] && [ "$in_privacy" -eq 0 ] && [ "$in_menu" -eq 0 ] && [ "$in_late" -eq 0 ] &&
  [ "$in_update" -eq 0 ] && [ "$in_process_name" -eq 0 ] &&
  [ "$in_terminal" -eq 0 ] && [ "$in_safari" -eq 0 ] &&
  [ "$in_chrome" -eq 0 ]
