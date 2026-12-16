#!/bin/bash
# Checks what a program of tsubame may reach under the input method's App
# Sandbox, on macOS (CI: macos-frontend.yml):
#
#   check-sandbox.sh <tsubame-host> <sandbox-probe> <dictionary>
#
# It loads the engine host as a launchd job under the agent's real name
# (ids.sh), signs a copy of the probe (crates/tsubame-ipc/examples/
# sandbox-probe.rs) ad hoc with the input method's real entitlements
# (tsubame.entitlements), and runs it. Inside the sandbox the probe must
# reach the host through its Mach service, and be refused the host's
# socket and a TCP listener on the loopback interface. Outside it, the
# same socket and listener are reached, so that a refusal inside is the
# sandbox's doing.
#
# It needs the agent's name for itself: it stops if a job of that name is
# loaded (an installed tsubame), and unloads its own at the end.
set -euo pipefail

if [ $# -ne 3 ]; then
  echo "usage: check-sandbox.sh <tsubame-host> <sandbox-probe> <dictionary>" >&2
  exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
host=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
probe=$2
dictionary=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
entitlements="$here/tsubame.entitlements"

uid=$(id -u)
domain="gui/$uid"
job="$domain/$TSUBAME_HOST_LABEL"
if launchctl print "$job" >/dev/null 2>&1; then
  echo "check-sandbox: $job is loaded already (an installed tsubame?); this check needs its name" >&2
  exit 2
fi

# The entitlements must name what ids.sh names.
for name in "${TSUBAME_BUNDLE_ID}_Connection" "$TSUBAME_HOST_LABEL"; do
  if ! grep -q "<string>$name</string>" "$entitlements"; then
    echo "check-sandbox: tsubame.entitlements does not name $name (ids.sh)" >&2
    exit 1
  fi
done
plutil -lint "$entitlements"

# Short: a socket's path must fit in 103 bytes.
work=$(mktemp -d /tmp/tsc.XXXXXX)
listener=
cleanup() {
  launchctl bootout "$job" 2>/dev/null || true
  if [ -n "$listener" ]; then kill "$listener" 2>/dev/null || true; fi
  if [ -f "$work/host.log" ]; then
    echo "--- the host's log"
    cat "$work/host.log"
  fi
  rm -rf "$work"
}
trap cleanup EXIT

# The host, as the agent runs it, but with its own socket directory and
# the test dictionary.
cat > "$work/job.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$TSUBAME_HOST_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$host</string>
    <string>serve</string>
    <string>--dict</string>
    <string>$dictionary</string>
    <string>--no-neural</string>
    <string>--instance</string>
    <string>check</string>
    <string>--runtime-dir</string>
    <string>$work/run</string>
    <string>--mach-service</string>
    <string>$TSUBAME_HOST_LABEL</string>
  </array>
  <key>MachServices</key>
  <dict>
    <key>$TSUBAME_HOST_LABEL</key>
    <true/>
  </dict>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardErrorPath</key>
  <string>$work/host.log</string>
</dict>
</plist>
PLIST
plutil -lint "$work/job.plist"
mkdir -m 700 "$work/run"
launchctl bootstrap "$domain" "$work/job.plist"

# Outside the sandbox, through the Mach service (which has launchd start
# the host) and through the socket.
for _ in $(seq 100); do
  if "$host" status --mach-service "$TSUBAME_HOST_LABEL" >/dev/null 2>&1; then break; fi
  sleep 0.2
done
echo "--- outside the sandbox, through the Mach service"
"$host" status --mach-service "$TSUBAME_HOST_LABEL"
echo "--- outside the sandbox, through the socket"
"$host" status --instance check --runtime-dir "$work/run"
sockets=("$work"/run/tsubame-"$uid"*/host-check.sock)
socket=${sockets[0]}
if [ ! -S "$socket" ]; then
  echo "check-sandbox: no socket at $socket" >&2
  exit 1
fi

# A TCP listener on the loopback interface, reached from outside.
port=
for _ in $(seq 20); do
  candidate=$((20000 + RANDOM % 20000))
  nc -lk 127.0.0.1 "$candidate" >/dev/null 2>&1 &
  listener=$!
  sleep 0.3
  if nc -z -G 2 127.0.0.1 "$candidate"; then
    port=$candidate
    break
  fi
  kill "$listener" 2>/dev/null || true
  listener=
done
if [ -z "$port" ]; then
  echo "check-sandbox: no TCP listener could be started" >&2
  exit 1
fi
echo "--- outside the sandbox: socket $socket and 127.0.0.1:$port are reached"

# Inside: a copy of the probe, signed with the input method's entitlements
# under an identifier of its own (its container is named after it).
cp "$probe" "$work/sandbox-probe"
codesign --force --sign - --identifier "$TSUBAME_BUNDLE_ID.sandbox-probe" \
  --entitlements "$entitlements" "$work/sandbox-probe"
codesign --display --entitlements - "$work/sandbox-probe"
echo "--- inside the sandbox"
"$work/sandbox-probe" --service "$TSUBAME_HOST_LABEL" --socket "$socket" --tcp "$port"
echo "check-sandbox: passed"
