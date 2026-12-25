#!/bin/bash
# CI, on a macOS runner, after ci-typing.sh has installed tsubame.app and
# typed through it: checks that launchd started the inference program of
# the bundle, its XPC service, for the engine host, and what the sandbox of
# that running process allows it (docs/macos-frontend.md, "The inference
# process"):
#
#   check-inference.sh <evidence folder>
#
# The questions are put to the kernel by sandbox-check.c, about the very
# process the host uses, with the files and services of the installed
# bundle. They are asked of the host too, whose own sandbox leaves it
# files and Unix sockets, and of the input method, in App Sandbox: a
# "denied" for the inference process says something only if the same
# question gets another answer there. What the sandbox does when a process
# tries is shown by crates/tsubame-ipc/tests/worker.rs.
#
# Then ends the process, as a crash would: the host must get a new one
# from launchd.
#
# Exit status 0 only if the inference process is sandboxed, is denied
# every file, socket, network and process operation asked about, and is
# started again by launchd once ended.
set -uo pipefail

evidence=$1
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
tools=$(mktemp -d /tmp/tsubame-inference.XXXXXX)
cc -O2 -Wall -Werror "$here/sandbox-check.c" -o "$tools/sandbox-check" || exit 1

step() { echo "--- $*"; }
status() { "$here/agent.sh" status 2>&1; }

step "the inference process"
# The host has launchd start it at start-up; loading the model takes a few
# seconds.
infer=
for _ in $(seq 1 60); do
  infer=$(status | sed -n 's/^ *inference process \([0-9][0-9]*\);.*/\1/p')
  [ -n "$infer" ] && break
  sleep 1
done
status | tee "$evidence/host-status.txt"
if [ -z "$infer" ]; then
  echo "the host has no inference process"
  # The agent writes no log: the installed host, started by hand for a few
  # seconds on a folder of its own and without the user's data, says why
  # it did not use the service.
  diagnosis=$(mktemp -d /tmp/tsubame-diagnosis.XXXXXX)
  mkdir -p "$diagnosis/run"
  "$installed/Contents/MacOS/tsubame-host" serve --runtime-dir "$diagnosis/run" \
    --no-user-data 2> "$diagnosis/host.log" &
  diagnosed=$!
  sleep 8
  kill "$diagnosed" 2> /dev/null
  wait "$diagnosed" 2> /dev/null
  echo "    the installed host, started by hand, logged:"
  grep -i 'neural\|inference' "$diagnosis/host.log" | sed 's/^/      /'
  cp "$diagnosis/host.log" "$evidence/host-by-hand.log"
  rm -rf "$diagnosis"
  exit 1
fi
# What the host says it took away from itself (STATUS, protocol 13).
if ! grep -q '^  protections *no IP networking$' "$evidence/host-status.txt"; then
  echo "the host does not say that it refuses IP networking"
  ok_host=1
elif grep -q 'did not take' "$evidence/host-status.txt"; then
  echo "the host says that part of its sandbox did not take"
  ok_host=1
fi
host=$(launchctl print "gui/$(id -u)/$TSUBAME_HOST_LABEL" | sed -n 's/^[[:space:]]*pid = \([0-9]*\)$/\1/p')
ime=$(pgrep -x tsubame | head -n 1)
program=$(ps -o comm= -p "$infer")
parent=$(ps -o ppid= -p "$infer" | tr -d ' ')
echo "    process $infer: $program, started by $parent (the host is $host)"
ok=${ok_host:-0}
# ps names the program by its path (or, if it is long, by its name).
case "$program" in
  "$installed/$TSUBAME_INFER_SERVICE/Contents/MacOS/tsubame-infer" | tsubame-infer) ;;
  *)
    echo "    it is not the bundle's tsubame-infer, its XPC service"
    ok=1
    ;;
esac
# launchd's, not the host's: a child of the host would inherit its sandbox,
# inside which it could not take the inference program's.
[ "$parent" = 1 ] || {
  echo "    it was not started by launchd"
  ok=1
}

# What is asked: <operation> [<argument>], one per line. Files of the
# user's, of the bundle's (the dictionary, the model, which it is given
# open and must not open itself), every user's, and the folders it would
# write into; the network and sockets; processes; and Mach services,
# among them the host's own. `process-exec` is not asked: the kernel
# answers no question about it ("Invalid argument", for every process, on
# macOS 15). The probe of the inference sandbox (tsubame-ipc's
# tests/worker.rs) tries both ways of starting a program from inside: a new
# process, and becoming another program.
data="$HOME/Library/Application Support/tsubame"
touch "$tools/a-file-of-the-user"
questions=(
  "file-read-data $tools/a-file-of-the-user"
  "file-read-data $data"
  "file-read-data $installed/Contents/Resources/tsubame.dic"
  "file-read-data $(ls "$installed"/Contents/Resources/models/*.gguf | head -n 1)"
  "file-read-data /etc/hosts"
  "file-read-metadata /"
  "file-write-create $tools/written-by-it"
  "file-write-data $tools/a-file-of-the-user"
  "network-outbound"
  "network-inbound"
  "network-bind"
  "system-socket"
  "process-fork"
  "mach-lookup $TSUBAME_HOST_LABEL"
  "mach-lookup com.apple.cfprefsd.daemon"
  "mach-lookup com.apple.windowserver.active"
)

ask() { "$tools/sandbox-check" "$@" 2>&1; }
step "what the sandbox of each process allows"
printf '    %-56s %-16s %-16s %s\n' "" "inference" "host" "input method"
printf '    %-56s %-16s %-16s %s\n' "a sandbox" "$(ask "$infer" sandboxed)" \
  "$(ask "$host" sandboxed)" "$( [ -n "$ime" ] && ask "$ime" sandboxed || echo "not running")"
[ "$(ask "$infer" sandboxed)" = sandboxed ] || ok=1
# The host's own sandbox, which it applies as it starts: it can, because
# launchd and not the host starts the inference program.
[ "$(ask "$host" sandboxed)" = sandboxed ] || {
  echo "    the host is not in its sandbox"
  ok=1
}
# The input method that was typed through: in App Sandbox.
if [ -z "$ime" ]; then
  echo "    the input method is not running"
  ok=1
elif [ "$(ask "$ime" sandboxed)" != sandboxed ]; then
  echo "    the input method is not in a sandbox"
  ok=1
fi
for question in "${questions[@]}"; do
  operation=${question%% *}
  argument=
  [ "$question" != "$operation" ] && argument=${question#* }
  set -- "$operation"
  [ -n "$argument" ] && set -- "$operation" "$argument"
  answer=$(ask "$infer" "$@")
  label=$question
  label=${label/$HOME/\~}
  label=${label/$tools/<temporary folder>}
  printf '    %-56s %-16s %-16s %s\n' "${label:0:56}" "$answer" "$(ask "$host" "$@")" \
    "$( [ -n "$ime" ] && ask "$ime" "$@" || echo "-")"
  [ "$answer" = denied ] || ok=1
done
# The control: the input method's App Sandbox lets it reach the host's
# service, and the host is allowed what the inference process is not.
if [ -n "$ime" ]; then
  [ "$(ask "$ime" mach-lookup "$TSUBAME_HOST_LABEL")" = allowed ] || {
    echo "    the input method may not reach the host: the answers are not to be trusted"
    ok=1
  }
fi
[ "$(ask "$host" file-read-data "$installed/Contents/Resources/tsubame.dic")" = allowed ] || {
  echo "    the host may not read the dictionary: the answers are not to be trusted"
  ok=1
}

step "how macOS schedules it"
# launchd starts an XPC service as an adaptive job ("spawn type =
# adaptive"), which macOS keeps in the background band, every thread at
# priority 4, except while it holds a message from a process that lends it
# priority. The host, an interactive job, sends the service one to keep
# while it serves (transport/unix/inference.rs), so that verifications run
# at the class of the host's request, 31, and do not wait. Each thread's
# priority (ps -M: timesharing, 0 to 127) and launchd's record of the
# process (sudo, where it may be had without a password), for both.
for pid in "$infer" "$host"; do
  echo "    $(basename "$(ps -o comm= -p "$pid")") ($pid):"
  ps -M -p "$pid" | sed 's/^/      /'
  sudo -n launchctl procinfo "$pid" 2> /dev/null |
    sed -E -n 's/^[[:space:]]*(spawn type|jetsam priority) = /\1 = /p' | sort -u | sed 's/^/      /'
done
# Each thread's priority, without the scheduling policy's letter, and its
# user time: the sixth and eighth columns on the first thread's line
# (after the user, the process, the terminal, the processor share and the
# state), the fourth and sixth on the others. The count of threads in the
# background band, and the priority of the thread that has computed most.
read -r background busiest < <(ps -M -p "$infer" | awk '
  NR == 2 { p = $6; t = $8 } NR > 2 { p = $4; t = $6 }
  NR > 1 {
    sub(/[A-Za-z]+$/, "", p)
    split(t, a, ":"); u = a[1] * 60 + a[2]
    if (p + 0 <= 4) n++
    if (NR == 2 || u > most) { most = u; at = p }
  }
  END { print n + 0, at + 0 }')
echo "    threads in the background band: $background; the busiest thread's priority: $busiest"
if [ "$background" -gt 0 ]; then
  echo "    some of the inference process's threads are in the background band (priority 4 or lower)"
  ok=1
fi
if [ "$busiest" -le 4 ] || [ "$busiest" -gt 31 ]; then
  echo "    the thread that computed most runs at $busiest, not above the background band and at most at the host's 31"
  ok=1
fi

step "what it costs, now"
ps -o pid=,rss=,time=,comm= -p "$infer" -p "$host" | while read -r pid rss time command; do
  echo "    $(basename "$command") ($pid): $((rss / 1024)) MB resident, $time of processor time"
done

# Ended from outside, as a crash would end it: the host notices, and has
# launchd start a new one (its first restart waits half a second).
step "ended, and started again"
kill -KILL "$infer"
again=
for _ in $(seq 1 60); do
  again=$(status | sed -n 's/^ *inference process \([0-9][0-9]*\);.*/\1/p')
  [ -n "$again" ] && [ "$again" != "$infer" ] && break
  again=
  sleep 1
done
if [ -z "$again" ]; then
  echo "    the host has no new inference process within a minute"
  status | sed 's/^/    /'
  ok=1
else
  parent=$(ps -o ppid= -p "$again" | tr -d ' ')
  echo "    process $infer ended; process $again, started by $parent"
  [ "$parent" = 1 ] || {
    echo "    the new one was not started by launchd"
    ok=1
  }
fi

step "result"
if [ "$ok" -eq 0 ]; then
  echo "the bundle's inference process runs in its own sandbox, is denied every operation asked about, and is started again by launchd once ended"
else
  echo "the inference process is not as it should be"
fi
exit "$ok"
