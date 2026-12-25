#!/bin/bash
# Checks what a program of tsubame may reach under the input method's App
# Sandbox, on macOS (CI: macos.yml's frontend job):
#
#   check-sandbox.sh <tsubame-host> <sandbox-probe> <dictionary>
#
# It loads the engine host as a launchd job under the agent's real name
# (ids.sh), signed ad hoc with the host's identifier as sign-bundle.sh signs
# it, puts the probe (crates/tsubame-ipc/examples/sandbox-probe.rs) into a
# minimal application bundle signed ad hoc with the input method's real
# entitlements (tsubame.entitlements) under an identifier of its own, and
# runs it. Inside the sandbox the probe must be refused the host's socket
# and a TCP listener on the loopback interface. Outside it, the same socket
# and listener are reached, so that a refusal inside is the sandbox's
# doing. The probe may look the Mach service up, as any program with the
# entitlement may, and the host must refuse it: it is not signed as a
# program of tsubame (the input method, which is, types through the service
# in ci-typing.sh). The host's log must say so.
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
built_host=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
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
# The settings app's entitlements are the input method's without
# InputMethodKit's connection, and with read access to the file the user
# chooses in the open panel (docs/macos-frontend.md, "The settings app"):
# what the probe is refused here, the settings app is refused too, unless
# the user chose the file.
settings_entitlements="$here/tsubame-settings.entitlements"
if ! grep -q "<string>$TSUBAME_HOST_LABEL</string>" "$settings_entitlements"; then
  echo "check-sandbox: tsubame-settings.entitlements does not name $TSUBAME_HOST_LABEL (ids.sh)" >&2
  exit 1
fi
if grep -E "<key>[^<]*(mach-register|security\.network|security\.files|security\.device)" "$settings_entitlements" |
  grep -Fvq "<key>com.apple.security.files.user-selected.read-only</key>"; then
  echo "check-sandbox: tsubame-settings.entitlements asks for more than the input method's and one chosen file" >&2
  exit 1
fi
plutil -lint "$settings_entitlements"
# The updater's preferences, and no other domain, for the settings app's
# 更新 page (docs/updater.md, "macOS"); none for the input method.
shared=com.apple.security.temporary-exception.shared-preference.read-write
domains() {
  python3 -I -c 'import plistlib, sys; print(" ".join(plistlib.load(open(sys.argv[1], "rb")).get(sys.argv[2], [])))' "$1" "$shared"
}
if [ "$(domains "$settings_entitlements")" != "$TSUBAME_UPDATE_DOMAIN" ]; then
  echo "check-sandbox: tsubame-settings.entitlements shares other preferences than $TSUBAME_UPDATE_DOMAIN's: $(domains "$settings_entitlements")" >&2
  exit 1
fi
if [ -n "$(domains "$entitlements")" ]; then
  echo "check-sandbox: tsubame.entitlements shares preferences: $(domains "$entitlements")" >&2
  exit 1
fi
# The updater's: App Sandbox, the network as a client, its preferences'
# domain (TSUBAME_UPDATE_DOMAIN) and Gatekeeper's Mach service, exactly:
# no file of the user's, no app group (docs/updater.md, "macOS").
update_entitlements="$here/tsubame-update.entitlements"
plutil -lint "$update_entitlements"
python3 -I -c '
import plistlib, sys
want = {
    "com.apple.security.app-sandbox": True,
    "com.apple.security.network.client": True,
    "com.apple.security.temporary-exception.shared-preference.read-write": [sys.argv[2]],
    "com.apple.security.temporary-exception.mach-lookup.global-name": ["com.apple.security.syspolicy"],
}
got = plistlib.load(open(sys.argv[1], "rb"))
if got != want:
    sys.exit(f"check-sandbox: tsubame-update.entitlements holds {got}, not {want}")
' "$update_entitlements" "$TSUBAME_UPDATE_DOMAIN"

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

# The host signed as sign-bundle.sh signs it: the programs of tsubame accept
# no other as the host. A host that serves a Mach service reads the
# dictionary of its own bundle and no other, so it goes into a bundle of the
# check's with the test dictionary (signed first, as a program of its own:
# a bundle this small has no Info.plist to seal).
host="$work/h.app/Contents/MacOS/tsubame-host"
mkdir -p "$work/h.app/Contents/MacOS" "$work/h.app/Contents/Resources"
cp "$built_host" "$work/tsubame-host"
codesign --force --sign - --identifier "$TSUBAME_HOST_ID" --options runtime "$work/tsubame-host"
mv "$work/tsubame-host" "$host"
cp "$dictionary" "$work/h.app/Contents/Resources/tsubame.dic"

# The host, as the agent runs it, but with its own socket directory and
# the test dictionary of its bundle.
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

# Why a program died at launch: the reason App Sandbox gives is in the
# crash report the system writes (its "asi" field), and in the log.
# Reports older than the file $work/started are not this run's.
explain() {
  local name=$1 since=$2 report=
  for _ in $(seq 20); do
    report=$(find "$HOME/Library/Logs/DiagnosticReports" -name "$name*.ips" \
      -newer "$work/started" 2>/dev/null | head -n 1 || true)
    if [ -n "$report" ]; then break; fi
    sleep 0.5
  done
  echo "--- why $name stopped"
  if [ -n "$report" ]; then
    python3 -I - "$report" <<'PY'
import json, sys
text = open(sys.argv[1], encoding="utf-8").read()
report = json.loads(text.partition("\n")[2])
for key in ("exception", "termination", "asi"):
    if key in report:
        print(key + ":", json.dumps(report[key], ensure_ascii=False))
images = report.get("usedImages", [])
for thread in report.get("threads", []):
    if thread.get("triggered"):
        for frame in thread.get("frames", [])[:12]:
            index = frame.get("imageIndex")
            image = images[index].get("name", "?") if index is not None and index < len(images) else "?"
            print("  frame:", image, frame.get("symbol", "?"))
PY
  else
    echo "no crash report"
  fi
  log show --style compact --start "$since" \
    --predicate "process == \"$name\" OR eventMessage CONTAINS \"$name\"" 2>/dev/null | tail -n 40 || true
}

# Inside: the probe in an application bundle, as the input method is,
# signed ad hoc with the input method's entitlements under an identifier of
# its own (its container is named after it). Outside a bundle App Sandbox
# does not start at all: it needs the bundle identifier from an Info.plist,
# and stops the program at launch without one.
app="$work/sandbox-probe.app"
mkdir -p "$app/Contents/MacOS"
cp "$probe" "$app/Contents/MacOS/sandbox-probe"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>$TSUBAME_BUNDLE_ID.sandbox-probe</string>
  <key>CFBundleExecutable</key>
  <string>sandbox-probe</string>
  <key>CFBundleName</key>
  <string>sandbox-probe</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>CFBundleShortVersionString</key>
  <string>1</string>
  <key>LSUIElement</key>
  <true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - --entitlements "$entitlements" "$app"
codesign --display --verbose=2 "$app" 2>&1 | grep -E '^(Identifier|Format|Signature|TeamIdentifier)='
codesign --display --entitlements - "$app"

echo "--- inside the sandbox"
since=$(date '+%Y-%m-%d %H:%M:%S')
touch "$work/started"
status=0
"$app/Contents/MacOS/sandbox-probe" --service "$TSUBAME_HOST_LABEL" --service-refused \
  --socket "$socket" --tcp "$port" || status=$?
if [ "$status" -ne 0 ]; then
  explain sandbox-probe "$since"
  echo "check-sandbox: FAILED (status $status)" >&2
  exit 1
fi
ls -d "$HOME/Library/Containers/$TSUBAME_BUNDLE_ID.sandbox-probe"
refused=$(grep -c 'client rejected: the peer is not signed as a program of tsubame' "$work/host.log" || true)
echo "--- the host refused the probe by its signature: $refused times (repeats in a row are counted once)"
if [ "$refused" -eq 0 ]; then
  echo "check-sandbox: FAILED: the host's log has no refusal of the probe" >&2
  exit 1
fi
echo "check-sandbox: passed"
