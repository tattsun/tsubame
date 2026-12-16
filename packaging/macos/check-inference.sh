#!/bin/bash
# CI, on a macOS runner, after ci-typing.sh has installed tsubame.app and
# typed through it: checks that the engine host started the inference
# program of the bundle, and what the sandbox of that running process
# allows it (docs/macos-frontend.md, "The inference process"):
#
#   check-inference.sh <evidence folder>
#
# The questions are put to the kernel by sandbox-check.c, about the very
# process the host started, with the files and services of the installed
# bundle. They are asked of the host too, which has no sandbox, and of the
# input method, which is in App Sandbox: a "denied" for the inference
# process is a finding only if the same question gets another answer
# there. What the sandbox does when a process tries is shown by
# crates/tsubame-ipc/tests/worker.rs, which CI runs before this.
#
# Exit status 0 only if the inference process is sandboxed and is denied
# every file, socket, network and process operation asked about.
set -uo pipefail

evidence=$1
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$HOME/Library/Input Methods/tsubame.app"
tools=$(mktemp -d /tmp/tsubame-inference.XXXXXX)
cc -O2 -Wall -Werror "$here/sandbox-check.c" -o "$tools/sandbox-check" || exit 1

step() { echo "--- $*"; }
status() { "$here/agent.sh" status 2>&1; }

step "the inference process"
# The host starts it at start-up; loading the model takes a few seconds.
infer=
for _ in $(seq 1 60); do
  infer=$(status | sed -n 's/^ *inference process \([0-9][0-9]*\);.*/\1/p')
  [ -n "$infer" ] && break
  sleep 1
done
status | tee "$evidence/host-status.txt"
if [ -z "$infer" ]; then
  echo "the host has no inference process"
  exit 1
fi
host=$(launchctl print "gui/$(id -u)/$TSUBAME_HOST_LABEL" | sed -n 's/^[[:space:]]*pid = \([0-9]*\)$/\1/p')
ime=$(pgrep -x tsubame | head -n 1)
program=$(ps -o comm= -p "$infer")
parent=$(ps -o ppid= -p "$infer" | tr -d ' ')
echo "    process $infer: $program, started by $parent (the host is $host)"
ok=0
# ps names the program by its path (or, if it is long, by its name).
case "$program" in
  "$installed/Contents/MacOS/tsubame-infer" | tsubame-infer) ;;
  *)
    echo "    it is not the bundle's tsubame-infer"
    ok=1
    ;;
esac
[ "$parent" = "$host" ] || {
  echo "    it was not started by the host"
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
[ "$(ask "$host" sandboxed)" = "not sandboxed" ] || ok=1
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

step "what it costs, now"
ps -o pid=,rss=,time=,comm= -p "$infer" -p "$host" | while read -r pid rss time command; do
  echo "    $(basename "$command") ($pid): $((rss / 1024)) MB resident, $time of processor time"
done

step "result"
if [ "$ok" -eq 0 ]; then
  echo "the bundle's inference process runs in its own sandbox and is denied every operation asked about"
else
  echo "the inference process is not as it should be"
fi
exit "$ok"
