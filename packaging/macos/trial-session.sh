# Not for main. Sourced: the tools, and the installed input method enabled
# and selected.
here=$(cd "$(dirname "$0")" && pwd)
. "$here/ids.sh"
mkdir -p "$evidence"
installed="$TSUBAME_INPUT_METHODS/tsubame.app"
own="$HOME/Library/Input Methods/tsubame.app"
tools=$(mktemp -d /tmp/restarts.XXXXXX)

wait_for() { # <tenths of a second> <command...>
  local end=$((SECONDS + ($1 + 9) / 10 + 1))
  shift
  while :; do
    "$@" && return 0
    [ "$SECONDS" -ge "$end" ] && return 1
    sleep 0.1
  done
}
ms() { perl -MTime::HiRes=time -e 'printf "%d\n", time * 1000'; }
running() { pgrep -x tsubame > /dev/null; }
not_running() { ! running; }

echo "--- tools"
sw_vers | tr '\n' ' '
for tool in tis type-keys ax; do
  swiftc -O -swift-version 5 "$here/$tool.swift" -o "$tools/$tool" || exit 1
done
probe="$tools/text-probe.app"
mkdir -p "$probe/Contents/MacOS"
swiftc -O -swift-version 5 "$here/text-probe.swift" -o "$probe/Contents/MacOS/text-probe" || exit 1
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

echo "--- enable"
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
    mkdir -p "$HOME/Library/Input Methods"
    ditto "$installed" "$own"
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

