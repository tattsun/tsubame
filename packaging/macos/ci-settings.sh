#!/bin/bash
# CI, on a macOS runner: installs tsubame.app with install.sh, as
# ci-typing.sh does, and opens its settings app (docs/macos-frontend.md,
# "The settings app") on each of its pages, in the light appearance and in
# the dark one, and photographs each:
#
#   ci-settings.sh <tsubame.app> <evidence folder>
#
# The photos are <evidence>/settings-<light|dark>-<n>-<page>.png, and what
# the Accessibility API read from the window beside each, as .txt; the
# windows the pages open (the dictionary tool, the word form, the input
# history, what was taken off the suggestions) are photographed too, from their buttons. It also turns the
# updater's switch on the 更新 page off and on again (its own preference,
# which the app writes through its one exception for it), turns live
# conversion off and on again with the switch on the 入力 page and reads
# the setting back from the host each time, and asks the kernel what the
# running settings app's sandbox allows.
#
# Before that, the command-line tool reaches the host the way it does on
# macOS, through the Mach service, signed as tsubame's (sign-cli.sh); a
# copy of it signed under another identifier is refused there, and on the
# host's socket the same tool, as any other program of the user, gets the
# status and nothing of the user's data (docs/ipc-security.md, "Unix: macOS
# and Linux").
#
# Exit status 0 only if every page opened under its own title, with the
# host's values (no error, nothing still being fetched), every photo was
# taken, the switch changed the host's setting both ways, the settings
# app ran in App Sandbox, refused the network and the user's files and
# allowed the host's Mach service, and the host answered the tool only
# through its Mach service, signed as tsubame's.
#
# Reading the window needs the Accessibility permission (ax says if it
# lacks it), as in ci-typing.sh. Changes the user's input methods and
# launch agents: for CI runners only.
#
# TSUBAME_CLI: the command-line tool, which adds a word to the user
# dictionary first (so that 辞書と学習 has one) and reads the setting back:
# copies of it are signed here, and it is left as it is.
set -uo pipefail

app=$1
evidence=$2
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
built_cli=${TSUBAME_CLI:?TSUBAME_CLI must name the command-line tool}
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
settings="$installed/$TSUBAME_SETTINGS_APP"
program="$settings/Contents/MacOS/tsubame-settings"
tools=$(mktemp -d /tmp/tsubame-settings.XXXXXX)
failed=0

# The pages, in order, as the app shows them (MAC_PAGES in
# crates/tsubame-settings/src/settings.rs): their titles and the names of
# the photos.
titles=(全般 キー操作 入力 サジェスト 辞書と学習 覚えたこと 安全のしくみ 言語モデル 更新)
names=(general keys input suggest dictionary learned safety neural updates)
# What the window says while it waits for the host, and above an error.
connecting="エンジンに接続しています。"
retry="もう一度接続する"

step() { echo "--- $*"; }
problem() {
  echo "    PROBLEM: $*"
  failed=1
}
# wait_for <tenths of a second> <command...>, as in ci-typing.sh.
wait_for() {
  local end=$((SECONDS + ($1 + 9) / 10 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}
running() { pgrep -f "^$program( |\$)" > /dev/null; }
stopped() { ! running; }
quit() {
  pkill -TERM -f "^$program( |\$)" 2> /dev/null
  wait_for 50 stopped || pkill -KILL -f "^$program( |\$)" 2> /dev/null
}
trap 'quit; rm -rf "$tools"; defaults delete "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null' EXIT

# What the updater last found, as it leaves it in its preferences, for the
# 更新 page and its photos; its switch as a new user has it (absent: on).
# The page words it in sentences of its own: the result's words, which any
# program of the user could write there, are not shown. Three weeks ago, so
# that the photos have the notice of a check that is long ago too.
defaults delete "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null
checked=$(($(date +%s) - 21 * 24 * 60 * 60))
defaults write "$TSUBAME_UPDATE_DOMAIN" LastCheck \
  "$(printf 'checked %s\noutcome offered\nversion 0.9.9\nresult opened in Installer, see example.com' \
    "$(date -u -r "$checked" +%Y-%m-%dT%H:%M:%SZ)")"

step "install"
"$here/install.sh" "$app" || exit 1
codesign --display --verbose=2 "$settings" 2>&1 | grep -E '^(Identifier|Format|CodeDirectory|Signature)='
codesign --display --entitlements - --xml "$settings" > "$tools/entitlements.plist" 2> /dev/null
plutil -p "$tools/entitlements.plist"
plutil -extract TsubameHostCodeHash raw -o - "$settings/Contents/Info.plist" |
  sed 's/^/the host'"'"'s code hash the settings app requires: /'

step "tools"
swiftc -O -swift-version 5 "$here/ax.swift" -o "$tools/ax" || exit 1
cc -O2 -Wall -Werror "$here/sandbox-check.c" -o "$tools/sandbox-check" || exit 1
ax() { "$tools/ax" "$@"; }
cli="$tools/tsubame"
cp "$built_cli" "$cli" && "$here/sign-cli.sh" "$cli" || exit 1
other="$tools/other/tsubame"
mkdir -p "$tools/other"
cp "$built_cli" "$other" && codesign --force --sign - --identifier "$TSUBAME_CLI_ID.other" "$other" || exit 1

step "the host, and a word in the user dictionary"
# The Mach service has launchd start the host; the command-line tool
# reaches it there too.
if ! wait_for 300 "$installed/Contents/MacOS/tsubame-host" status --mach-service "$TSUBAME_HOST_LABEL" > /dev/null 2>&1; then
  echo "the host did not start"
  "$here/agent.sh" status
  exit 1
fi
"$cli" userdict add つばめ 燕 --comment "CI" || problem "the word was not added"
# sed reads to the end: head would close the pipe on the program.
"$cli" userdict list | sed -n 1,5p
"$cli" userdict list | grep -q '燕' || problem "the word is not in the host's user dictionary"
# For the list 「サジェストから消した候補」, as ⇧delete on it would.
"$cli" suggest forget つばめ 燕 || problem "the word was not taken off the suggestions"

# Signed under another identifier, the tool is refused by the Mach
# service. Pointed at the host's socket (the folder the host keeps it in,
# named, makes the tool use the socket), the signed tool, like any program
# of the user, is answered the status and refused the user's data.
step "the host refuses the tool unless it is signed as tsubame's, and on its socket"
if "$other" userdict list > "$tools/other.txt" 2>&1; then
  problem "the Mach service answered a tool signed as $TSUBAME_CLI_ID.other"
  sed 's/^/    /' "$tools/other.txt"
elif grep -qF "did not answer through its Mach service" "$tools/other.txt"; then
  echo "    signed as $TSUBAME_CLI_ID.other: refused by the Mach service"
else
  problem "the tool signed as $TSUBAME_CLI_ID.other failed for another reason"
  sed 's/^/    /' "$tools/other.txt"
fi
runtime=$(getconf DARWIN_USER_TEMP_DIR)
socket_status=$("$installed/Contents/MacOS/tsubame-host" status --runtime-dir "$runtime" 2>&1)
if grep -q '^tsubame-host .*: ready$' <<< "$socket_status" && ! grep -q '^  user data' <<< "$socket_status"; then
  echo "    on the socket: the status, without the user's data"
else
  problem "the socket did not answer the status alone"
  sed 's/^/    /' <<< "$socket_status"
fi
for request in "userdict list" "learning status" "suggest status" "settings get live"; do
  # shellcheck disable=SC2086 # the request's words
  if "$cli" $request --runtime-dir "$runtime" > "$tools/socket.txt" 2>&1; then
    problem "on the socket, '$request' was answered"
    sed 's/^/    /' "$tools/socket.txt"
  elif grep -qF "refused this request on its socket" "$tools/socket.txt"; then
    echo "    on the socket, '$request': refused"
  else
    problem "on the socket, '$request' failed for another reason"
    sed 's/^/    /' "$tools/socket.txt"
  fi
done

# open_page <page, from 1> <light|dark>: starts the settings app on that
# page, as a person would open it, with Launch Services; in a time zone
# that is not UTC, by which the 更新 page dates the last check.
zone=Asia/Tokyo
open_page() {
  quit
  open -n --env TZ="$zone" "$settings" --args -TsubamePage "$1" -TsubameAppearance "$2"
  wait_for 100 running
}
# The texts of the app's window, once it has the host's values.
texts() { ax texts "$TSUBAME_SETTINGS_ID" 2> /dev/null; }
settled() {
  local now
  now=$(texts) || return 1
  [ -n "$now" ] && ! grep -qF "$connecting" <<< "$now"
}

# opened <look> <name> <button> <title>: presses the page's button, and
# photographs the window it opens, which must have that title.
opened() {
  local name="settings-$1-window-$2" window shown
  ax press "$TSUBAME_SETTINGS_ID" "$3" > /dev/null || {
    problem "no button $3"
    return 1
  }
  front_is() { [ "$(ax title "$TSUBAME_SETTINGS_ID" 2> /dev/null)" = "$1" ]; }
  if ! wait_for 100 front_is "$4"; then
    problem "$3 opened no window titled $4 (the front one: $(ax title "$TSUBAME_SETTINGS_ID" 2>&1))"
    return 1
  fi
  wait_for 100 settled || problem "the window $4 still says $connecting"
  texts > "$evidence/$name.txt"
  sleep 0.5
  window=$(ax window "$TSUBAME_SETTINGS_ID") || {
    problem "no window number for $4"
    return 1
  }
  screencapture -x -o -l "$window" "$evidence/$name.png" || problem "no photo of $4"
  echo "    $4: photographed"
}

# The open panel of the import window: App Sandbox shows it only to an app
# that has the entitlement for a file the user chooses. Photographed, with
# the texts the Accessibility API reads; whether it was found is said, not
# required, because another process draws the panel.
panel() {
  local name="settings-$1-window-panel"
  ax press "$TSUBAME_SETTINGS_ID" "ファイルを選ぶ…" > /dev/null || {
    problem "no button ファイルを選ぶ…"
    return 1
  }
  sleep 3
  texts > "$evidence/$name.txt"
  screencapture -x "$evidence/$name.png" || problem "no photo of the open panel"
  if grep -qE "キャンセル|Cancel" "$evidence/$name.txt"; then
    echo "    the open panel: shown"
  else
    echo "    note: no open panel found through the Accessibility API (see $name.png)"
  fi
}

for look in light dark; do
  for index in "${!titles[@]}"; do
    n=$((index + 1))
    title=${titles[$index]}
    name="settings-$look-$n-${names[$index]}"
    step "$look, page $n: $title"
    if ! open_page "$n" "$look"; then
      problem "the settings app did not start"
      continue
    fi
    window=$(ax window "$TSUBAME_SETTINGS_ID") || {
      problem "no window"
      continue
    }
    wait_for 150 settled || problem "the window still says $connecting after 15 s"
    shown=$(ax title "$TSUBAME_SETTINGS_ID" 2>&1)
    [ "$shown" = "$title" ] || problem "the window's title is '$shown', not '$title'"
    texts > "$evidence/$name.txt"
    if grep -qF "$retry" "$evidence/$name.txt"; then
      problem "the window says it cannot reach the host:"
      grep -F -B 2 "$retry" "$evidence/$name.txt" | sed 's/^/      /'
    fi
    grep -qF "$title" "$evidence/$name.txt" || problem "the window does not say $title"
    # Drawn: a moment for the last frame after the texts came.
    sleep 0.5
    if ! screencapture -x -o -l "$window" "$evidence/$name.png"; then
      problem "no photo of window $window; the whole screen instead"
      screencapture -x "$evidence/$name.png" || true
    fi
    ls -l "$evidence/$name.png" 2> /dev/null | awk '{ print "    " $5 " bytes: " $NF }'
    case "$n" in
      5)
        opened "$look" dictionary "辞書ツール…" "辞書ツール" &&
          { grep -qF "燕" "$evidence/settings-$look-window-dictionary.txt" ||
            problem "the dictionary tool does not show the word added"; }
        opened "$look" word "単語の登録…" "単語の登録"
        if opened "$look" import "ほかの IME の辞書を取り込む…" "辞書の取り込み"; then
          grep -qF "ファイルがまだ選ばれていません" "$evidence/settings-$look-window-import.txt" ||
            problem "the import window does not say that no file is chosen yet"
          panel "$look"
        fi
        ;;
      6)
        opened "$look" history "入力履歴を表示する…" "入力履歴"
        opened "$look" hidden "サジェストから消した候補を表示する…" "サジェストから消した候補" &&
          { grep -qF "燕" "$evidence/settings-$look-window-hidden.txt" ||
            problem "the list of what was taken off the suggestions does not show the word"; }
        ;;
    esac
  done
done
quit

step "a switch, and the host's setting"
live() { "$cli" settings get live 2> /dev/null; }
before=$(live)
other() { [ "$(live)" != "$before" ]; }
again() { [ "$(live)" = "$before" ]; }
echo "    live conversion: $before"
if open_page 3 light && wait_for 150 settled; then
  for expected in other again; do
    value=$(ax switch "$TSUBAME_SETTINGS_ID" toggle:live 2>&1) || {
      problem "the switch: $value"
      break
    }
    if wait_for 50 "$expected"; then
      echo "    pressed (the switch is now $value): the host says $(live)"
    else
      problem "pressed (the switch is now $value), and the host still says $(live)"
    fi
  done
else
  problem "the 入力 page did not open with the host's values"
fi

# The updater's switch on the 更新 page: the app writes the updater's own
# preference (outside its container, through its one exception for that
# domain), and the page says what the updater last found.
step "the updater's switch"
automatic() { defaults read "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks 2> /dev/null; }
if open_page 9 light && wait_for 150 settled; then
  texts > "$tools/updates.txt"
  grep -qF "0.9.9 をダウンロードして確かめ、インストーラーで開きました。インストールを待っています。" "$tools/updates.txt" ||
    { sed 's/^/      /' "$tools/updates.txt"; problem "the 更新 page does not say what the updater last found"; }
  # (Its lines are one text; ax.swift writes " / " between them.)
  dated="最後の確認: $(TZ=$zone date -r "$checked" "+%Y-%m-%d %H:%M") / "
  grep -qF "$dated" "$tools/updates.txt" ||
    problem "the 更新 page does not date the last check by the clock ($dated)"
  grep -qF "example.com" "$tools/updates.txt" && problem "the 更新 page shows the words of the updater's result"
  for expected in 0 1; do
    value=$(ax switch "$TSUBAME_SETTINGS_ID" updates 2>&1) || {
      problem "the switch: $value"
      break
    }
    if wait_for 50 sh -c "[ \"\$(defaults read $TSUBAME_UPDATE_DOMAIN AutomaticChecks 2> /dev/null)\" = $expected ]"; then
      echo "    pressed (the switch is now $value): AutomaticChecks is $(automatic)"
    else
      problem "pressed (the switch is now $value), and AutomaticChecks is $(automatic), not $expected"
    fi
  done
else
  problem "the 更新 page did not open with the host's values"
fi

# (The app stays open for the next step, which asks the kernel about it.)
step "what the sandbox of the settings app allows"
pid=$(pgrep -f "^$program( |\$)" | head -n 1)
data="$HOME/Library/Application Support/tsubame"
touch "$tools/a-file-of-the-user"
ask() { "$tools/sandbox-check" "$pid" "$@" 2>&1; }
if [ -z "$pid" ]; then
  problem "the settings app is not running"
else
  answer=$(ask sandboxed)
  echo "    $answer"
  [ "$answer" = sandboxed ] || problem "the settings app is not in a sandbox"
  for question in \
    "file-read-data $tools/a-file-of-the-user" \
    "file-read-data $data" \
    "file-read-data $HOME/Documents" \
    "file-write-create $tools/written-by-it" \
    "network-outbound" \
    "network-bind"; do
    operation=${question%% *}
    argument=
    [ "$question" != "$operation" ] && argument=${question#* }
    set -- "$operation"
    [ -n "$argument" ] && set -- "$operation" "$argument"
    answer=$(ask "$@")
    label=${question/$HOME/\~}
    printf '    %-60s %s\n' "${label/$tools/<temporary folder>}" "$answer"
    [ "$answer" = denied ] || problem "$question is not denied"
  done
  # The controls: it may read the Mac's time zone, which it dates the last
  # check by, and reach the host's service.
  answer=$(ask file-read-data "$(realpath /etc/localtime)")
  printf '    %-60s %s\n' "file-read-data (the file of the Mac's time zone)" "$answer"
  [ "$answer" = allowed ] || problem "the settings app may not read the time zone"
  answer=$(ask mach-lookup "$TSUBAME_HOST_LABEL")
  printf '    %-60s %s\n' "mach-lookup $TSUBAME_HOST_LABEL" "$answer"
  [ "$answer" = allowed ] || problem "the settings app may not reach the host: the answers are not to be trusted"
fi
quit

"$cli" suggest restore つばめ 燕 > /dev/null || true
"$cli" userdict remove つばめ 燕 > /dev/null || true
if [ "$failed" -ne 0 ]; then
  echo "ci-settings.sh: a problem above"
  exit 1
fi
echo "ci-settings.sh: every page opened and was photographed, in light and dark"
