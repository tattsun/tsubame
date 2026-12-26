#!/bin/bash
# Not for main. When does macOS stop starting the input method? Its agent
# (imklaunchagent) logs "died too many times recently, macOS system will
# prohibit it to be launched for any of the processes that are currently
# running".
#
#   count-ends.sh <evidence> apps <how many> <kill|install> <rounds> <quiet s>
#       that many applications have been typed into; the input method ends
#       once (or tsubame is installed again, as an update does); then the
#       user goes on in each of them
#   count-ends.sh <evidence> gap <seconds between two ends> <most ends>
#       one application; the input method ends again and again, until macOS
#       stops; then how long that lasts
set -u
[ "${GITHUB_ACTIONS:-}" = true ] || { echo "for a runner of CI alone"; exit 2; }
evidence=$1 what=$2
shift 2
here=$(cd "$(dirname "$0")" && pwd)
. "$here/trial-session.sh"

began=$(date '+%Y-%m-%d %H:%M:%S')
now() { date +%H:%M:%S; }
app() { echo "$tools/app$1/text-probe-$1.app"; }
make_app() { # <number>: an application of its own, by its identifier too
  mkdir -p "$tools/app$1"
  cp -R "$probe" "$(app "$1")"
  sed -i '' -e "s|text-probe</string>|text-probe-$1</string>|" "$(app "$1")/Contents/Info.plist"
  sed -i '' -e "s|<key>CFBundleExecutable</key><string>text-probe-$1</string>|<key>CFBundleExecutable</key><string>text-probe</string>|" "$(app "$1")/Contents/Info.plist"
  codesign --force --sign - "$(app "$1")" 2> /dev/null
}
state_of() { echo "$tools/state-$1.txt"; }
is_key() { grep -qxF "key=true" "$(state_of "$1")" 2> /dev/null; }
open_app() { # <number>
  [ -d "$(app "$1")" ] || make_app "$1"
  open "$(app "$1")" --args "$(state_of "$1")"
  wait_for 100 is_key "$1" || echo "    $1: its window did not become the key window"
  sleep 0.7
}
go_to() { # <number>: as with the Dock
  open "$(app "$1")"
  wait_for 50 is_key "$1" || echo "    $1: its window did not become the key window again"
  sleep 0.7
}
text() { sed -n 's/^text=//p' "$(state_of "$1")" | head -n 1; }
words() { grep "^text=" "$(state_of "$1")" 2> /dev/null | grep -o 日本語 | grep -c .; }
# type_into <number>: a word; 0 if it was converted.
type_into() {
  local before
  before=$(words "$1")
  "$tools/type-keys" nihongo space return
  sleep 0.8
  [ "$(words "$1")" -gt "$before" ]
}
logged() { # what macOS's agent said since the start
  log show --start "$began" --style compact --predicate 'process == "imklaunchagent"' 2> /dev/null > "$evidence/agent.txt"
}
count_since() { # <time>: how many ends it counted, and whether it stopped
  logged
  awk -v from="$1" '$2 >= from' "$evidence/agent.txt" > "$tools/since.txt"
  echo "ends told $(grep -c IMDiedCallback "$tools/since.txt"), \"died too many times\" $(grep -c "died too many times" "$tools/since.txt")"
}
stopped_since() { count_since "$1" | grep -qv '"died too many times" 0'; }
end_it() { # <kill|install>
  if [ "$1" = install ]; then
    sudo installer -pkg target/typed/tsubame.pkg -target / > /dev/null 2>&1 || echo "    installing failed"
  else
    pkill -x tsubame
    wait_for 50 not_running || echo "    it did not end"
  fi
}

apps() { # <how many> <kill|install> <rounds> <quiet>
  local many=$1 how=$2 rounds=$3 quiet=$4 i round from bad good
  for i in $(seq "$many"); do
    open_app "$i"
    type_into "$i" || { sleep 2; type_into "$i"; } || echo "    $i: not converted at first: $(text "$i")"
  done
  echo "$(now) $many applications typed into; tsubame: $(pgrep -x tsubame | tr '\n' ' ')"
  for round in $(seq "$rounds"); do
    [ "$round" = 1 ] || sleep "$quiet"
    from=$(date +%H:%M:%S)
    end_it "$how"
    sleep 1
    bad="" good=0
    for i in $(seq "$many"); do
      go_to "$i"
      if type_into "$i"; then good=$((good + 1)); else
        # The first word may meet it still starting: a second one.
        sleep 3
        if type_into "$i"; then good=$((good + 1)); bad="$bad $i:second"; else bad="$bad $i"; fi
      fi
    done
    echo "$(now) round $round, $how: $good of $many go on;${bad:+ not at once or not at all:$bad;} $(count_since "$from")"
    if ! running; then
      echo "    it is not running; the first application holds: $(text 1)"
      open_app "new$round"
      type_into "new$round" && echo "    an application opened now is typed into" || echo "    an application opened now is not either: $(text "new$round")"
      go_to 1
      type_into 1 && echo "    after that, the first one is too" || echo "    after that, the first one is still not"
      sleep 60
      go_to 1
      type_into 1 && echo "    a minute later, it is" || echo "    nor a minute later"
    fi
  done
}

gap() { # <seconds between two ends> <most ends>
  local seconds=$1 most=$2 n last quiet
  open_app 1
  type_into 1 || echo "    not converted at first: $(text 1)"
  for n in $(seq "$most"); do
    last=$SECONDS
    from=$(date +%H:%M:%S)
    end_it kill
    open -a Finder
    sleep 1
    go_to 1
    if ! wait_for 60 running; then
      echo "$(now) end $n, ${seconds} s apart: it was not started again; $(count_since "$from")"
      break
    fi
    while [ $((SECONDS - last)) -lt "$seconds" ]; do sleep 0.2; done
  done
  running && { echo "$(now) $most ends, $seconds s apart, and it was started again each time; $(count_since "$from")"; return; }
  # How long that lasts: in the application, and for one more end.
  for quiet in 60 120; do
    sleep "$quiet"
    go_to 1
    type_into 1
    running && echo "$(now) after $quiet s more, it is started for the application" || echo "$(now) after $quiet s more, still not for the application"
    open_app "after$quiet"
    type_into "after$quiet" && echo "    an application opened now is typed into" || echo "    an application opened now is not"
    from=$(date +%H:%M:%S)
    end_it kill
    open -a Finder
    sleep 1
    go_to "after$quiet"
    wait_for 60 running && echo "    ended once more: started again" || echo "    ended once more: not started again"
    echo "    $(count_since "$from")"
  done
}

"$what" "$@"
logged
echo "--- the ends, as macOS's agent counted them"
grep -E "IMDiedCallback|died too many" "$evidence/agent.txt" | cut -c12-23,24-200 | sed -E 's/ macOS system will prohibit.*//' | tail -n 80
pkill -f "$tools/app" 2> /dev/null
true
