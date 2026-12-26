#!/bin/bash
# The updater, end to end, against a local stand-in for GitHub's releases,
# never the real ones (docs/updater.md, "macOS"; macos.yml's step
# `updater`):
#
#   ci-update.sh <test build of tsubame-update> <evidence folder>
#
# The test build (build-update-test.sh) is the shipped program's Swift and
# Rust, in the same App Sandbox, in a container of its own, with its
# configuration from the environment: update-server.py on 127.0.0.1 in
# place of github.com, a main key, a spare and a CI key made here, with a
# statement by the main key naming the CI key, and the stand-in Team ID
# 0000000000. What it keeps in its container is read through its own test
# commands (test-state, test-downloads...).
#
# The release it serves is version 9.9.9 with a package made here as
# tsubame's is (a component of its identifier in a product archive, with
# nothing in it), unsigned: so pkgutil and Gatekeeper, asked for real
# inside the sandbox, must refuse it (checks 4 and 5), and with Apple's
# checks switched off (a test build only) the package is opened in
# Installer from the container, and Installer must have it open, unless
# macOS's own check at opening holds the unsigned package (then its alert
# is kept); after that one opening, the test build takes packages as opened
# without asking Installer (`installer skip`).
#
# Every check refuses once (a changed manifest, the Windows namespace, no
# statement, a statement naming another key, revoking it, an older one, a
# version not newer, an older sequence number, a package too short, too
# long or another of the same size, the uninstaller's identifier, another
# version, a file that is no package); redirects are followed only to the
# server and at most five; the requests carry the same headers from every
# Mac; the user's switch keeps it off the network; a second run on the same
# day asks nothing; a version opened once is not opened again; three
# refused packages make it wait, and a new manifest starts again; a state
# cut short is read from its copy, and one that is lost stops it until
# Installer installed the program again. What the sandbox lets it reach is
# asked from inside (the engine host's app group container, the user's
# files), and what it lets another program of the user do to the package in
# the container is tried from here. Each run's output goes into the
# evidence.
set -uo pipefail

[ $# -eq 2 ] || { echo "usage: ci-update.sh <tsubame-update test build> <evidence>" >&2; exit 2; }
updater=$1
evidence=$2
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
work=$(mktemp -d /tmp/tsubame-update.XXXXXX)
server_pid=
placed=
cleanup() {
  [ -z "$server_pid" ] || kill "$server_pid" 2> /dev/null
  defaults delete "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null || true
  sudo -n rm -f "/Library/Managed Preferences/$(id -un)/$TSUBAME_UPDATE_DOMAIN.plist" 2> /dev/null || true
  [ -z "$placed" ] || sudo -n rm -rf "/Library/Application Support/$TSUBAME_UPDATE_ID.again" 2> /dev/null || true
  rm -rf "$HOME/Library/Group Containers/0000000000.$TSUBAME_GROUP_NAME" 2> /dev/null || true
  pkill -x Installer 2> /dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT
# The user's switch as a new user has it (absent: on).
defaults delete "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null
failures=0
problem() {
  echo "ci-update: FAILED: $*"
  failures=$((failures + 1))
}
note() { echo "ci-update: note: $*" | tee -a "$evidence/notes.txt"; }

version=9.9.9
www="$work/www"
latest="$www/tattsun/tsubame/releases/latest/download"
release="$www/tattsun/tsubame/releases/download/v$version"
package="tsubame-$version-macos-arm64.pkg"
manifest=tsubame-update-macos.json
mkdir -p "$latest" "$release" "$work/keys"
swiftc -O -swift-version 5 "$here/ax.swift" -o "$work/ax" || exit 1

# The keys: a main key (`owner`) and a CI key with the main key's statement
# naming it (as a rehearsal makes them), a spare, and a second CI key.
"$root/scripts/release-stand-in-keys.sh" "$work/keys/private" "$work/keys/public" > /dev/null
ssh-keygen -q -t rsa -b 4096 -N "" -C "stand-in spare" -f "$work/keys/private/spare"
ssh-keygen -q -t rsa -b 4096 -N "" -C "stand-in other" -f "$work/keys/private/other"
fingerprint() { ssh-keygen -l -E sha256 -f "$1" | awk '{ print $2 }'; }
owner_fp=$(fingerprint "$work/keys/private/owner.pub")
spare_fp=$(fingerprint "$work/keys/private/spare.pub")
# The good statement's serial: the lowest the program accepts.
serial=$(sed -n 's/^  "serial": \([0-9][0-9]*\),$/\1/p' "$work/keys/public/ci-key.json")
[ -n "$serial" ] || { echo "ci-update: the statement made here has no serial" >&2; exit 1; }

# The package, and a manifest for it naming the test's keys.
make_package() { # <identifier> <version> <out>
  pkgbuild --quiet --nopayload --identifier "$1" --version "$2" "$work/component.pkg" &&
    productbuild --quiet --package "$work/component.pkg" "$3"
}
make_package "$TSUBAME_PKG_ID" "$version" "$work/$package" || exit 1
cp "$work/$package" "$release/$package"
sequence=$(date -u +%s)
write_manifest() { # [<minimum version> [<package>]]
  python3 -I -B "$root/scripts/release-manifest.py" --version "$version" --minimum-version "${1:-0.1.0}" \
    --authenticode off --platform macos --sequence "$sequence" --output "$work/$manifest" "${2:-$work/$package}" > /dev/null
  sed -i '' -e "s|\"signing\": \"SHA256:[^\"]*\"|\"signing\": \"$owner_fp\"|" \
    -e "s|\"spare\": \"SHA256:[^\"]*\"|\"spare\": \"$spare_fp\"|" "$work/$manifest"
}
sign() { # <key> <namespace> <file>
  rm -f "$3.sig"
  ssh-keygen -q -Y sign -n "$2" -f "$work/keys/private/$1" "$3"
}
publish() { # [<namespace>]: the manifest signed by the CI key
  cp "$work/$manifest" "$latest/$manifest"
  sign ci "${1:-tsubame-update-macos}" "$latest/$manifest"
}
statement() { # <serial> <fingerprint named, or empty>
  printf '{\n  "format": 1,\n  "product": "tsubame",\n  "purpose": "update-ci-key",\n  "serial": %s,\n  "key": "%s",\n  "made": %s\n}\n' \
    "$1" "$2" "$(date -u +%s)" > "$latest/tsubame-update-key.json"
  sign owner tsubame-update-key "$latest/tsubame-update-key.json"
}
the_release() { # the good one
  write_manifest
  publish
  statement "$serial" "$(fingerprint "$work/keys/private/ci.pub")"
  cp "$work/$package" "$release/$package"
  rm -f "$www/.redirects"
}

python3 -I -B "$here/update-server.py" "$www" "$work/port" "$work/requests.log" &
server_pid=$!
for _ in $(seq 50); do [ -s "$work/port" ] && break; sleep 0.1; done
port=$(cat "$work/port")
server="http://127.0.0.1:$port"
echo "the test server: $server"

# configure [apple-checks on|off] [installed version]: the test build's
# configuration, in its environment (App Sandbox lets it read no file of
# this script's). $placed: where Installer puts the program (8c). After
# the one real opening in Installer (2.), the test build takes a package as
# opened without asking Installer ($installer, `installer skip`), so that
# the steps after it read the updater's own decisions whatever macOS's
# check at opening did with the unsigned test package.
installer=open
configure() {
  TSUBAME_UPDATE_TEST_CONFIG=$(printf 'server %s\nsigning %s\nspare %s\nteam 0000000000\ninstalled %s\napple-checks %s\ninstaller %s\ngate 1\n' \
    "$server" "$(cat "$work/keys/private/owner.pub")" "$(cat "$work/keys/private/spare.pub")" "${2:-0.1.0}" "${1:-on}" "$installer")
  [ -z "$placed" ] || TSUBAME_UPDATE_TEST_CONFIG="$TSUBAME_UPDATE_TEST_CONFIG"$'\n'"program $placed"
  export TSUBAME_UPDATE_TEST_CONFIG
}
# skipped: the run asked the test build to open the package, which it
# took as opened without asking Installer.
skipped() { grep -q "^test build: Installer not asked to open " "$evidence/$number-$name.txt"; }

number=0
# run <name> <arguments...>: runs the updater, keeps its output.
run() {
  number=$((number + 1))
  name=$1
  shift
  : > "$work/requests.log"
  "$updater" "$@" > "$evidence/$number-$name.txt" 2>&1 < /dev/null
  code=$?
  echo "exit $code" >> "$evidence/$number-$name.txt"
  echo "--- $number $name: $* (exit $code)"
  sed 's/^/    /' "$evidence/$number-$name.txt"
}
state() { "$updater" test-state 2> /dev/null; }
outcome() { state | sed -n 's/^outcome //p'; }
result() { state | sed -n 's/^result //p'; }
fresh() { "$updater" test-reset > /dev/null 2>&1; }
downloads() { "$updater" test-downloads 2> /dev/null | grep -v '^in '; }
# expect <outcome> <part of the result>
expect() {
  [ "$(outcome)" = "$1" ] || problem "$name: outcome $(outcome), not $1 ($(result))"
  case "$(result)" in *"$2"*) ;; *) problem "$name: the result does not say \"$2\": $(result)" ;; esac
}
asked() { grep -qF "GET $1" "$work/requests.log"; }
# within <seconds> <command...>: the command, ended after that long (macOS
# has no timeout(1)).
within() { perl -e 'alarm shift; exec @ARGV or die "$!\n"' "$@"; }
# set_state <sed expression>: the state with a line changed.
set_state() { "$updater" test-set-state "$(state | sed "$1" | awk '{ printf "%s\\n", $0 }')"; }

# 1. Every check passes but pkgutil's, which is asked for real, inside the
# sandbox: an unsigned package is refused, and not kept. The requests'
# headers are the same on every Mac. The package was downloaded into the
# program's container.
configure on
the_release
fresh
run unsigned-package scheduled --now
expect not-installed "pkgutil: the package's signature does not check (no signature)"
asked "/tattsun/tsubame/releases/download/v$version/$package" || problem "$name: the package was not downloaded"
[ -z "$(downloads)" ] || problem "$name: the refused package was kept: $(downloads)"
state | grep -qx "key-serial $serial" || problem "$name: the statement's serial was not remembered"
cp "$work/requests.log" "$evidence/requests-headers.txt"
requests=$(grep -c '^GET ' "$work/requests.log")
for header in "User-Agent: tsubame-update/" "Accept: \*/\*" "Accept-Language: en$" "Accept-Encoding: identity$" "Cookie: (none)"; do
  count=$(grep -c "^  $header" "$work/requests.log")
  [ "$count" -eq "$requests" ] || problem "$name: not every request sent \"$header\" ($count of $requests)"
done
container=$("$updater" test-downloads | sed -n 's/^in //p')
case "$container" in
  "$HOME/Library/Containers/$TSUBAME_UPDATE_ID-test/Data/"*) echo "    the downloads are in the container: $container" ;;
  *) problem "$name: the downloads are not in the program's container: $container" ;;
esac

# 2. Apple's checks off (a test build only): opened in Installer from the
# container, not in front. The package the sandboxed program made carries
# macOS's quarantine mark, so macOS checks it once more at opening
# (Gatekeeper, through CoreServicesUIAgent). A Mac that lets the unsigned
# test package through must show it in Installer, read from the container;
# one that holds it shows macOS's alert, whose words go into the evidence,
# and the opening ends unfinished (the shipped program opens a notarized
# package, which this check passes). The alert names the package; the line
# the agent logs as it takes the package up is a sign of it too, but not
# every time in the log. With neither, Installer was only slow, or did not
# open: the updater says so after a minute and leaves the package for its
# next check, so it is asked once more, and that time decides. The settings
# app's lines kept in the preferences.
held=
# opening <run's name>: the updater, asked to open the package in Installer.
# Fails if it gave up after its minute and macOS did not hold the package
# ($held).
opening() {
  local log="$evidence/$1-log.txt" texts="$evidence/$1-alert.txt"
  pkill -x Installer 2> /dev/null
  defaults delete "$TSUBAME_UPDATE_DOMAIN" LastCheck 2> /dev/null
  since=$(date '+%Y-%m-%d %H:%M:%S')
  run "$1" scheduled --now
  case "$(result)" in *"Installer did not open within a minute"*) ;; *) return 0 ;; esac
  log show --start "$since" --style compact --predicate 'process == "Installer" OR
    process == "CoreServicesUIAgent" OR process == "launchservicesd" OR process == "syspolicyd" OR
    subsystem == "com.apple.launchservices" OR eventMessage CONTAINS "tsubame-update-test"' \
    > "$log" 2>&1
  "$work/ax" texts com.apple.coreservices.uiagent > "$texts" 2>&1
  if grep -qF "$package" "$texts" || grep -q "GKQuarantineResolver" "$log"; then
    held=1
    note "macOS's check at opening (Gatekeeper) held the unsigned test package; its alert: $(tr '\n' ' ' < "$texts")"
    pkill -x CoreServicesUIAgent 2> /dev/null
    return 0
  fi
  grep -iE "error|fail|deny|denied|block|quarantine|assess|alert|timeout|timed out" "$log" |
    tail -n 40 | cut -c1-300 | sed 's/^/    log: /'
  echo "    Installer: $(pgrep -x Installer > /dev/null && echo "running" || echo "not running"); its window: $("$work/ax" title com.apple.installer 2>&1 | tr '\n' ' ')"
  return 1
}
configure off
fresh
if ! opening offered; then
  expect not-installed "Installer did not open within a minute"
  note "Installer did not open within a minute, and macOS did not hold the package: opened once more"
  opening offered-again || true
fi
if [ -n "$held" ]; then
  expect not-installed "Installer did not open within a minute"
else
  expect offered "is downloaded and checked, and open in Installer"
  opened=
  for _ in $(seq 50); do pgrep -x Installer > /dev/null && { opened=1; break; }; sleep 0.2; done
  [ -n "$opened" ] || problem "$name: Installer is not running"
  sleep 3
  "$work/ax" title com.apple.installer > "$evidence/installer-title.txt" 2>&1
  "$work/ax" texts com.apple.installer > "$evidence/installer-texts.txt" 2>&1
  window=$("$work/ax" window com.apple.installer 2> /dev/null) &&
    screencapture -x -o -l "$window" "$evidence/installer.png" 2> /dev/null
  echo "    Installer's window: $(tr '\n' ' ' < "$evidence/installer-title.txt")"
  sed 's/^/      /' "$evidence/installer-texts.txt" | head -20
  if grep -qiE "can.t be opened|couldn.t be opened|cannot be opened|開けません|not permitted|denied" \
    "$evidence/installer-title.txt" "$evidence/installer-texts.txt"; then
    problem "$name: Installer could not read the package in the container"
  fi
  grep -qiE "install|インストール" "$evidence/installer-title.txt" "$evidence/installer-texts.txt" ||
    problem "$name: Installer's window does not show the package"
fi
pkill -x Installer 2> /dev/null
defaults read "$TSUBAME_UPDATE_DOMAIN" LastCheck > "$evidence/last-check.txt" 2>&1
opening_outcome=offered
[ -z "$held" ] || opening_outcome=not-installed
grep -q "outcome $opening_outcome" "$evidence/last-check.txt" ||
  problem "$name: LastCheck is not in the preferences: $(cat "$evidence/last-check.txt")"
downloads | grep -qx "$package" || problem "$name: the checked package is not kept"

# Gatekeeper and pkgutil, as the program asks them inside its sandbox, on
# the unsigned package in its container: Gatekeeper's own verdict, with
# its source, read as a refusal by check 5 (on a Mac with its assessments
# switched off, the verdict before the override). The same question from a
# copy of the test build outside App Sandbox (signed without entitlements)
# must get the same answer. An assessment without a verdict has the
# system's log of it kept and shown, and a process that ends by a signal
# its crash report too.
assess() { # <program> <evidence name>
  local program=$1 name=$2 status=0 since
  since=$(date '+%Y-%m-%d %H:%M:%S')
  touch "$work/since"
  "$program" test-assess "$container/$package" > "$evidence/$name.txt" 2>&1 || status=$?
  echo "    $name: $(tr '\n' ' ' < "$evidence/$name.txt")(exit $status)"
  [ "$status" -lt 128 ] && grep -q '^read as: ' "$evidence/$name.txt" && return 0
  local process report=
  process=$(basename "$program")
  if [ "$status" -ge 128 ]; then
    for _ in $(seq 60); do
      report=$(find "$HOME/Library/Logs/DiagnosticReports" -maxdepth 1 -name "$process*.ips" \
        -newer "$work/since" 2> /dev/null | sort | tail -n 1)
      [ -n "$report" ] && break
      sleep 0.5
    done
  fi
  log show --start "$since" --style compact --predicate \
    "process == \"$process\" OR eventMessage CONTAINS \"$process\" OR process == \"syspolicyd\"" \
    > "$evidence/$name-log.txt" 2>&1
  grep -iE "deny|sandbox|assess|syspolicy|fault|error|crash" "$evidence/$name-log.txt" | tail -n 25 | cut -c1-300 | sed 's/^/      log: /'
  if [ -z "$report" ]; then
    [ "$status" -lt 128 ] || echo "      no crash report of $process"
    return 0
  fi
  cp "$report" "$evidence/$name.ips"
  # A crash report: a line of JSON (the header), then one JSON object.
  python3 -I - "$report" << 'END' | head -n 45 | sed 's/^/      /'
import json, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
body = json.loads(text[text.index("\n") + 1:])
print("exception:", json.dumps(body.get("exception")))
print("termination:", json.dumps(body.get("termination")))
for key in ("asi", "ktriageinfo"):
    if key in body:
        print(f"{key}:", json.dumps(body[key])[:1500])
images = body.get("usedImages", [])
for thread in body.get("threads", []):
    if not thread.get("triggered"):
        continue
    for frame in thread.get("frames", [])[:30]:
        index = frame.get("imageIndex")
        image = images[index].get("name", "?") if index is not None and index < len(images) else "?"
        print(f"  {image}: {frame.get('symbol', '?')} +{frame.get('symbolLocation', frame.get('imageOffset'))}")
END
}
assess "$updater" assess-unsigned
cp "$updater" "$work/tsubame-update-unsandboxed"
codesign --force --sign - "$work/tsubame-update-unsandboxed" 2> /dev/null
assess "$work/tsubame-update-unsandboxed" assess-unsigned-unsandboxed
"$updater" test-pkgutil "$container/$package" > "$evidence/pkgutil-unsigned.txt" 2>&1
echo "    pkgutil, run from inside: $(tr '\n' ' ' < "$evidence/pkgutil-unsigned.txt")"
grep -q '^read as: Refused("Gatekeeper: the package is not accepted (source: ' "$evidence/assess-unsigned.txt" ||
  problem "$name: Gatekeeper, asked from the sandbox, gave no verdict of its own refusing the unsigned package"
cmp -s "$evidence/assess-unsigned.txt" "$evidence/assess-unsigned-unsandboxed.txt" ||
  problem "$name: Gatekeeper answers the sandboxed program otherwise than the same program outside App Sandbox"
grep -q 'no signature' "$evidence/pkgutil-unsigned.txt" ||
  problem "$name: pkgutil, run from the sandbox, did not read the package"

# The package in the container, as another program of the user would try
# to replace it (the CI shell, which is not the updater); and installd,
# which installs what Installer opened, reading it there (as root, through
# installer(8), which asks installd). It leaves no receipt, having no
# files; should it, a real tsubame's is not touched.
staged="$container/$package"
receipt=$(pkgutil --pkg-info "$TSUBAME_PKG_ID" 2> /dev/null)
head -c 1000 /dev/urandom > "$work/other.pkg"
if within 20 cp "$work/other.pkg" "$staged" 2> "$work/cp.txt"; then
  note "another program of the user replaced the package in the updater's container (macOS did not refuse it here)"
  echo "replaced" > "$evidence/container-write.txt"
else
  echo "    another program of the user could not replace the package: $(cat "$work/cp.txt")"
  echo "refused: $(cat "$work/cp.txt")" > "$evidence/container-write.txt"
fi
# From here on, Installer is not asked: the test build takes the package
# as opened, and says so.
installer=skip
configure off
run reopened scheduled --now
expect offered "open in Installer"
skipped || problem "$name: the package was not opened again by hand"
if sudo -n true 2> /dev/null; then
  if within 60 sudo installer -pkg "$staged" -target / > "$work/installer.txt" 2>&1; then
    echo "    installd read and installed the package from the container"
  else
    note "installer(8) could not install the package from the container: $(tr '\n' ' ' < "$work/installer.txt")"
  fi
  cat "$work/installer.txt" > "$evidence/installer-cli.txt"
  [ -n "$receipt" ] || sudo pkgutil --forget "$TSUBAME_PKG_ID" > /dev/null 2>&1
fi

# 3. The same day: nothing asked.
run same-day scheduled
[ -s "$work/requests.log" ] && problem "$name: asked the server again: $(grep '^GET' "$work/requests.log" | tr '\n' ' ')"

# 4. A day on: checked again, and the version opened before is not opened
# again; it waits to be installed.
set_state 's/^checked-at .*/checked-at 1/'
pkill -x Installer 2> /dev/null
run next-day scheduled
expect offered "waits to be installed"
asked "/tattsun/tsubame/releases/latest/download/$manifest" || problem "$name: the manifest was not checked"
asked "/tattsun/tsubame/releases/download/v$version/$package" && problem "$name: the package was downloaded again"
skipped && problem "$name: the package was opened again"

# 5. The user's switch off: nothing asked, by hand either.
defaults write "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks -bool false
run switched-off scheduled --now
grep -qx "automatic updates are off" "$evidence/$number-$name.txt" || problem "$name: it did not say it is off"
[ -s "$work/requests.log" ] && problem "$name: asked the server: $(grep '^GET' "$work/requests.log" | tr '\n' ' ')"
defaults delete "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks

# 5b. An organisation's choice, as a configuration profile leaves it in
# the managed preferences: a value that is not a Boolean is off, whatever
# the user's own preference says. Written by hand here (no profile can be
# installed without a person); when macOS does not take it as forced
# (asked independently, through NSUserDefaults), that is said and the case
# is left to the check by hand with a real profile (docs/macos-testing.md).
managed="/Library/Managed Preferences/$(id -un)"
forced() {
  osascript -l JavaScript -e "ObjC.import('Foundation'); \$.NSUserDefaults.alloc.initWithSuiteName('$TSUBAME_UPDATE_DOMAIN').objectIsForcedForKey('AutomaticChecks')" 2> /dev/null
}
if sudo -n true 2> /dev/null; then
  sudo mkdir -p "$managed"
  # A string, and a number (which Swift's `as? Bool` would read as true).
  for value in "-string yes" "-int 1"; do
    # shellcheck disable=SC2086 # the type and the value, two words
    sudo defaults write "$managed/$TSUBAME_UPDATE_DOMAIN" AutomaticChecks $value
    sudo killall cfprefsd 2> /dev/null
    sleep 1
    defaults write "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks -bool true
    if [ "$(forced)" = true ]; then
      run "organisation-off-$(printf %s "${value#-}" | tr " " -)" scheduled --now
      grep -qx "automatic updates are off by the organisation's settings" "$evidence/$number-$name.txt" ||
        problem "$name: a forced value that is not a Boolean ($value) did not switch it off"
      [ -s "$work/requests.log" ] && problem "$name: asked the server"
    else
      note "macOS did not take the managed preference written by hand ($value) as forced: a real profile has to be tried by hand"
    fi
  done
  sudo rm -f "$managed/$TSUBAME_UPDATE_DOMAIN.plist"
  sudo killall cfprefsd 2> /dev/null
  sleep 1
  defaults delete "$TSUBAME_UPDATE_DOMAIN" AutomaticChecks
fi

# 6. Check 1, each refusal.
configure on
the_release
fresh
printf ' ' >> "$latest/$manifest"
run changed-manifest scheduled --now
expect refused "does not match"
the_release
publish tsubame-update
run windows-namespace scheduled --now
expect refused "namespace"
the_release
rm "$latest/tsubame-update-key.json" "$latest/tsubame-update-key.json.sig"
run no-statement scheduled --now
expect refused "no statement naming a CI key"
the_release
statement "$serial" "$(fingerprint "$work/keys/private/other.pub")"
run other-key scheduled --now
expect refused "not the CI key the statement names"
the_release
statement $((serial + 1)) ""
run revoked scheduled --now
expect refused "names no CI key"
state | grep -qx "key-serial $((serial + 1))" || problem "$name: the revoking statement was not remembered"
the_release
run older-statement scheduled --now
expect refused "older (number $serial) than one seen before ($((serial + 1)))"
fresh
the_release
rm "$latest/$manifest.sig"
statement $((serial + 1)) "$(fingerprint "$work/keys/private/ci.pub")"
run not-signed scheduled --now
expect not-signed "not signed"
state | grep -qx "key-serial $((serial + 1))" || problem "$name: the statement was not remembered"
rm "$latest/$manifest"
statement $((serial + 2)) ""
run no-manifest scheduled --now
expect no-release "no macOS manifest"
state | grep -qx "key-serial $((serial + 2))" || problem "$name: the statement was not remembered"
the_release
run older-than-both scheduled --now
expect refused "older (number $serial) than one seen before ($((serial + 2)))"

# 7. Check 2: the version, the sequence number.
configure on "$version"
the_release
fresh
run same-version scheduled --now
expect up-to-date "up to date"
asked "/tattsun/tsubame/releases/download/v$version/$package" && problem "$name: downloaded the package"
configure on
"$updater" test-set-state 'sequence 9999999999\nfailures 0\nchecked-at 1\n' > /dev/null
run older-sequence scheduled --now
expect not-installed "older"
fresh
write_manifest 9.0.0
publish
run too-old scheduled --now
expect install-by-hand "install it by hand"

# 8. Check 3: a package that is not the manifest's.
configure off
the_release
fresh
head -c 100 "$work/$package" > "$release/$package"
run short-package scheduled --now
expect not-installed "bytes, the manifest says"
cp "$work/$package" "$release/$package"
printf 'x' >> "$release/$package"
# Cut off as it arrives: the connection's trouble, not counted (as on
# Windows).
run long-package scheduled --now
expect not-installed "longer than"
cp "$work/$package" "$release/$package"
python3 -I -c 'import sys; p = sys.argv[1]; b = bytearray(open(p, "rb").read()); b[-1] ^= 1; open(p, "wb").write(b)' \
  "$release/$package"
run other-package scheduled --now
expect not-installed "SHA-256"
state | grep -qx "failures 2" || problem "$name: two refused packages were not counted"
head -c 100 "$work/$package" > "$release/$package"
run short-again scheduled --now
state | grep -qx "failures 3" || problem "$name: three refused packages were not counted"
# The same manifest the next day: checked, the package not downloaded.
set_state 's/^checked-at .*/checked-at 1/'
run waiting scheduled
expect waiting "the next release, or a run by hand, tries again"
asked "/tattsun/tsubame/releases/latest/download/$manifest" || problem "$name: the manifest was not checked"
asked "/tattsun/tsubame/releases/download/v$version/$package" && problem "$name: the package was downloaded while waiting"
# A new manifest starts again.
cp "$work/$package" "$release/$package"
sequence=$((sequence + 10))
the_release
set_state 's/^checked-at .*/checked-at 1/'
run new-manifest scheduled
expect offered "open in Installer"
skipped || problem "$name: the package was not opened"
state | grep -qx "failures 0" || problem "$name: the count did not start again"

# 8b. Check 6: what the package is, read from it. The uninstaller's
# identifier and another version are refused; a file that is no package
# cannot be checked, and is kept.
mkdir -p "$work/other"
other_package() { # serves $work/other's package, with a manifest for it
  cp "$work/other/$package" "$release/$package"
  write_manifest 0.1.0 "$work/other/$package"
  publish
}
the_release
fresh
make_package "$TSUBAME_UNINSTALL_PKG_ID" "$version" "$work/other/$package"
other_package
run uninstaller scheduled --now
expect not-installed "not tsubame's installer package"
make_package "$TSUBAME_PKG_ID" 9.9.8 "$work/other/$package"
other_package
run other-version scheduled --now
expect not-installed "the package is of version 9.9.8, the manifest's is $version"
[ -z "$(downloads)" ] || problem "$name: the refused package was kept: $(downloads)"
state | grep -qx "failures 2" || problem "$name: two refused packages were not counted"
head -c 5000 /dev/urandom > "$work/other/$package"
other_package
run no-package scheduled --now
expect cannot-check "what the package is"
downloads | grep -qx "$package" || problem "$name: the package that could not be read was not kept"
skipped && problem "$name: the package was opened"

# 8c. The state: cut short, it is read from its copy; with both cut short
# nothing is checked, until Installer installed the program again.
the_release
statement $((serial + 4)) "$(fingerprint "$work/keys/private/ci.pub")"
fresh
run state-kept scheduled --now
expect offered "open in Installer"
"$updater" test-set-state 'format 2\nsequence 1' > /dev/null
the_release
run state-from-its-copy scheduled --now
expect refused "older (number $serial) than one seen before ($((serial + 4)))"
state | grep -qx "end [0-9]*" || problem "$name: the state was not written whole again"
lose_state() {
  "$updater" test-set-state 'format 2\nsequence 1' > /dev/null
  "$updater" test-set-copy '' > /dev/null
}
# stopped <name> <outcome>: a run that asks nothing, and what the settings
# app is told of it.
stopped() {
  run "$1" scheduled --now
  grep -q "^not checked: the state cannot be read" "$evidence/$number-$name.txt" || problem "$name: it did not say so"
  [ -s "$work/requests.log" ] && problem "$name: asked the server: $(grep '^GET' "$work/requests.log" | tr '\n' ' ')"
  defaults read "$TSUBAME_UPDATE_DOMAIN" LastCheck | grep -q "outcome $2" || problem "$name: the settings app is not told $2"
}
lose_state
stopped state-lost broken # Installer never put this program anywhere.

# The program in a small bundle, installed as tsubame's is (build-pkg.sh),
# into a folder of its own: root's, by Installer. That one stops too, and
# says what mends it; the same program elsewhere, or as another version,
# changes nothing; the same package installed again puts a new file there,
# which starts afresh.
if sudo -n true 2> /dev/null; then
  app="$work/again/root/tsubame-update-test-again.app/Contents"
  mkdir -p "$app/MacOS"
  cp /usr/bin/true "$app/MacOS/again"
  cp "$updater" "$app/MacOS/tsubame-update-test"
  printf '%s\n' '<?xml version="1.0" encoding="UTF-8"?>' '<plist version="1.0"><dict>' \
    "<key>CFBundleIdentifier</key><string>$TSUBAME_UPDATE_ID.again</string>" \
    '<key>CFBundleExecutable</key><string>again</string><key>CFBundlePackageType</key><string>APPL</string>' \
    '<key>CFBundleShortVersionString</key><string>1.0.0</string><key>CFBundleVersion</key><string>1.0.0</string>' \
    '</dict></plist>' > "$app/Info.plist"
  chmod -R go-w,a+rX "$work/again/root"
  pkgbuild --quiet --analyze --root "$work/again/root" "$work/again/component.plist"
  plutil -replace 0.BundleIsRelocatable -bool NO "$work/again/component.plist"
  plutil -replace 0.BundleIsVersionChecked -bool NO "$work/again/component.plist"
  target="/Library/Application Support/$TSUBAME_UPDATE_ID.again"
  pkgbuild --quiet --root "$work/again/root" --component-plist "$work/again/component.plist" \
    --identifier "$TSUBAME_UPDATE_ID.again" --version 1.0.0 --install-location "$target" "$work/again/again.pkg"
  built=$updater
  placed="$target/tsubame-update-test-again.app/Contents/MacOS/tsubame-update-test"
  install_it() {
    sudo installer -pkg "$work/again/again.pkg" -target / > "$evidence/installed-again.txt" 2>&1 ||
      problem "the small bundle did not install: $(tr '\n' ' ' < "$evidence/installed-again.txt")"
    echo "    installed: $(stat -f '%Su, %Sp, file number %i' "$placed")"
  }
  install_it
  first=$(stat -f %i "$placed")
  configure off
  updater=$placed
  stopped installed-state-lost state-unreadable
  updater=$built
  stopped elsewhere broken
  configure off 0.1.1
  stopped elsewhere-another-version broken
  configure off
  updater=$placed
  stopped installed-still-lost state-unreadable
  install_it
  [ "$(stat -f %i "$placed")" != "$first" ] || problem "installing the same version again kept the program's file"
  run installed-again scheduled --now
  expect offered "open in Installer"
  state | grep -qx "key-serial $serial" || problem "$name: the state did not start afresh"
  lose_state
  stopped installed-lost-again state-unreadable
  updater=$built
  placed=
  configure off
  sudo rm -rf "$target"
  sudo pkgutil --forget "$TSUBAME_UPDATE_ID.again" > /dev/null 2>&1
else
  note "no sudo without a password: the program was not installed again"
fi

# 9. Redirects: to the server, followed; elsewhere, or more than five, not.
the_release
fresh
mkdir -p "$www/elsewhere"
cp "$latest/$manifest" "$www/elsewhere/$manifest"
echo "/tattsun/tsubame/releases/latest/download/$manifest $server/elsewhere/$manifest" > "$www/.redirects"
run redirect scheduled --now
expect offered "open in Installer"
skipped || problem "$name: the package was not opened"
fresh
echo "/tattsun/tsubame/releases/latest/download/$manifest http://localhost:$port/elsewhere/$manifest" > "$www/.redirects"
run redirect-elsewhere scheduled --now
expect check-failed "a redirect the updater does not follow"
fresh
{
  echo "/tattsun/tsubame/releases/latest/download/$manifest $server/r1"
  for i in 1 2 3 4 5; do echo "/r$i $server/r$((i + 1))"; done
  echo "/r6 $server/elsewhere/$manifest"
} > "$www/.redirects"
run six-redirects scheduled --now
expect check-failed "more than 5 redirects"

# 10. What App Sandbox lets the updater reach, asked from inside: not the
# engine host's app group container (one made here under the stand-in
# team's name), not the user's data folder of a development build, not
# the user's files; and it may write nothing outside its container.
group="$HOME/Library/Group Containers/0000000000.$TSUBAME_GROUP_NAME"
mkdir -p "$group" "$HOME/Library/Application Support/tsubame"
echo "the user's data" > "$group/learning.bin"
echo "the user's data" > "$HOME/Library/Application Support/tsubame/probe.txt"
for path in "$group/learning.bin" "$group" "$HOME/Library/Application Support/tsubame/probe.txt" \
  "$HOME/Documents" "$HOME/Library/Preferences"; do
  said=$("$updater" test-read "$path" 2>&1)
  echo "    $said"
  case "$said" in denied:*) ;; *) problem "the updater can read $path" ;; esac
done
rm -f "$HOME/Library/Application Support/tsubame/probe.txt"
for path in "$HOME/written-by-the-updater" "/tmp/written-by-the-updater" "$HOME/Library/LaunchAgents/written-by-the-updater"; do
  said=$("$updater" test-write "$path" 2>&1)
  echo "    $said"
  case "$said" in denied:*) ;; *) problem "the updater can write $path"; rm -f "$path" ;; esac
done

# 11. A release's files, offline, as the release workflow checks them:
# sent on standard input, which App Sandbox lets the program read.
the_release
stream() {
  for file in "$@"; do
    printf '%s\n%s\n' "$(basename "$file")" "$(stat -f %z "$file")"
    cat "$file"
  done
}
files=("$latest/$manifest" "$latest/$manifest.sig" "$latest/tsubame-update-key.json"
  "$latest/tsubame-update-key.json.sig" "$work/$package")
configure on
number=$((number + 1))
name=verify-release
stream "${files[@]}" | "$updater" verify-release - 0.1.0 > "$evidence/$number-$name.txt" 2>&1
echo "--- $number $name: verify-release - 0.1.0 (exit $?)"
sed 's/^/    /' "$evidence/$number-$name.txt"
grep -q "refused: $package: pkgutil:" "$evidence/$number-$name.txt" || problem "$name: pkgutil did not refuse the unsigned package"
grep -q "signed by the CI key, which statement $serial names" "$evidence/$number-$name.txt" || problem "$name: the chain was not checked"
configure off
number=$((number + 1))
name=verify-release-unchecked
stream "${files[@]}" | "$updater" verify-release - 0.1.0 > "$evidence/$number-$name.txt" 2>&1
echo "--- $number $name: verify-release - 0.1.0 (exit $?)"
sed 's/^/    /' "$evidence/$number-$name.txt"
grep -q "would open it" "$evidence/$number-$name.txt" || problem "$name: the release's files were not accepted"
grep -q "$package: tsubame's installer package, $version" "$evidence/$number-$name.txt" || problem "$name: what the package is was not read"

cp "$work/requests.log" "$evidence/requests-last.log" 2> /dev/null
if [ "$failures" -ne 0 ]; then
  echo "ci-update: $failures problems"
  exit 1
fi
echo "ci-update: every check refuses what it should, and a package that passes is opened in Installer"
