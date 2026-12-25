#!/bin/bash
# A test build of the updater, for CI (packaging/macos/ci-update.sh): the
# same Swift program over its Rust core built with the feature
# test-config, which takes a configuration from the environment variable
# TSUBAME_UPDATE_TEST_CONFIG: a local server in place of GitHub, keys made
# for the test, a Team ID, and whether to ask pkgutil and Gatekeeper
# (docs/updater.md, "macOS"). It is signed ad hoc with the shipped
# updater's entitlements, so it runs in the same App Sandbox, under a
# bundle identifier of its own (TSUBAME_UPDATE_ID with "-test"), so in a
# container of its own. Never shipped: it is built into a target folder of
# its own, so that the bundle's build (build-bundle.sh) never links its
# core, and build-bundle.sh and check-release.sh refuse an updater that
# holds the variable's name.
#
#   build-update-test.sh <program>
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: build-update-test.sh <program>" >&2; exit 2; }
out=$1
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
. "$here/ids.sh"
target=aarch64-apple-darwin
minimum=15.0
built="$root/target/update-test"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cd "$root"
MACOSX_DEPLOYMENT_TARGET=$minimum CARGO_TARGET_DIR="$built" cargo build --release --locked \
  --target "$target" -p tsubame-update-macos --features test-config
mkdir -p "$(dirname "$out")"
sed -e "s/@VERSION@/$version/g" -e "s/@UPDATE_ID@/$TSUBAME_UPDATE_ID-test/g" \
  "$here/update/Info.plist.in" > "$work/Info.plist"
plutil -lint -s "$work/Info.plist"
swiftc -O -swift-version 5 -warnings-as-errors \
  -target "arm64-apple-macos$minimum" -module-name TsubameUpdate \
  -import-objc-header "$root/crates/tsubame-update-macos/include/tsubame_update.h" \
  "$root"/crates/tsubame-update-macos/swift/*.swift \
  -L "$built/$target/release" -ltsubame_update_macos \
  -framework AppKit -framework Security -framework CoreFoundation \
  -Xlinker -dead_strip \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker "$work/Info.plist" \
  -o "$out"
codesign --force --sign - --timestamp=none --options runtime --identifier "$TSUBAME_UPDATE_ID-test" \
  --entitlements "$here/tsubame-update.entitlements" "$out"
codesign --display --entitlements - "$out" 2>&1 | grep -q 'com.apple.security.app-sandbox' || {
  echo "build-update-test: $out is not in App Sandbox" >&2
  exit 1
}
grep -a -q TSUBAME_UPDATE_TEST_CONFIG "$out" || {
  echo "build-update-test: $out is not a test build" >&2
  exit 1
}
echo "build-update-test: $out (a test build, in App Sandbox as $TSUBAME_UPDATE_ID-test: never in a bundle)"
