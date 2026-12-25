#!/bin/bash
# Builds tsubame.app, the macOS input method, with its engine host, its
# settings app and its updater, on a Mac with Xcode:
#
#   build-bundle.sh <folder> --dict <tsubame.dic> [--infer <tsubame-infer>] [--model <file.gguf>]
#
# The bundle is unsigned; sign-bundle.sh signs it (ad hoc, or with a
# Developer ID). The layout and what each program may do:
# docs/macos-frontend.md. Apple silicon only, macOS 15 and later. The
# settings app is a bundle of its own inside it ($TSUBAME_SETTINGS_APP in
# ids.sh).
#
# With --model, the neural lane is in it: the model (one of
# crates/tsubame-neural/models.lock, from scripts/fetch-model.sh) and the
# inference program, as an XPC service ($TSUBAME_INFER_SERVICE in ids.sh),
# which this script builds with llama.cpp (fetched by
# scripts/fetch-llama.sh) unless --infer names one built already. It is
# built for every Apple silicon processor (TSUBAME_LLAMA_CPU=baseline:
# the compiler's default for arm64 macOS, the M1's instructions), and
# every object of llama.cpp's must be for macOS 15 too. Without --model the
# host converts with the dictionary alone.
set -euo pipefail

usage() {
  echo "usage: build-bundle.sh <folder> --dict <tsubame.dic> [--infer <tsubame-infer>] [--model <file.gguf>]" >&2
  exit 2
}
[ $# -ge 1 ] || usage
out=$1
shift
dict= infer= model=
while [ $# -gt 0 ]; do
  case $1 in
    --dict) dict=${2:?}; shift 2 ;;
    --infer) infer=${2:?}; shift 2 ;;
    --model) model=${2:?}; shift 2 ;;
    *) usage ;;
  esac
done
[ -n "$dict" ] || usage

root=$(cd "$(dirname "$0")/../.." && pwd)
here="$root/packaging/macos"
. "$here/ids.sh"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
target=aarch64-apple-darwin
minimum=15.0

if [ -n "$model" ] && [ "${model%.gguf}" = "$model" ]; then
  echo "build-bundle: the model must be a .gguf file: $model" >&2
  exit 2
fi
if [ -n "$infer" ] && [ -z "$model" ]; then
  echo "build-bundle: --infer without --model: the inference program would have no model" >&2
  exit 2
fi

cd "$root"
MACOSX_DEPLOYMENT_TARGET=$minimum cargo build --release --locked --target "$target" \
  -p tsubame-imk -p tsubame-host -p tsubame-settings-macos -p tsubame-update-macos
release="$root/target/$target/release"

if [ -n "$model" ] && [ -z "$infer" ]; then
  # A build directory of its own: one configured for another processor
  # or macOS version is not reused.
  llama="$root/target/tsubame-llama-bundle"
  MACOSX_DEPLOYMENT_TARGET=$minimum TSUBAME_LLAMA_CPU=${TSUBAME_LLAMA_CPU:-baseline} \
    TSUBAME_LLAMA_BUILD_DIR="$llama" \
    cargo build --release --locked --target "$target" -p tsubame-infer --features llama
  infer="$release/tsubame-infer"
  # Each object of llama.cpp's static libraries says which macOS it was
  # compiled for; one for a newer one could call what macOS 15 lacks.
  versions=$(find "$llama" -name '*.a' -print0 | xargs -0 otool -l |
    awk '$1 == "minos" { print $2 }' | sort -u)
  if [ "$versions" != "$minimum" ]; then
    echo "build-bundle: llama.cpp's objects are for macOS $(echo $versions), not only $minimum" >&2
    exit 1
  fi
  echo "build-bundle: llama.cpp's objects are all for macOS $minimum"
fi

mkdir -p "$out"
app="$(cd "$out" && pwd)/tsubame.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/models"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The input method: the Swift layer over the Rust core's static library.
# -dead_strip, which rustc passes for its own programs: without it the
# linker keeps all of Rust's standard library that the static library
# holds, getaddrinfo and process spawning included, which
# scripts/check-macho-imports.py refuses.
swiftc -O -swift-version 5 -warnings-as-errors \
  -target "arm64-apple-macos$minimum" -module-name tsubame \
  -import-objc-header "$root/crates/tsubame-imk/include/tsubame_imk.h" \
  "$root"/crates/tsubame-imk/swift/*.swift \
  -L "$release" -ltsubame_imk \
  -framework Cocoa -framework InputMethodKit -framework Carbon \
  -Xlinker -dead_strip \
  -o "$app/Contents/MacOS/tsubame"

# The settings app, in SwiftUI over its Rust core's static library, which
# -dead_strip keeps as small as the input method's.
settings="$app/$TSUBAME_SETTINGS_APP"
mkdir -p "$settings/Contents/MacOS" "$settings/Contents/Resources"
swiftc -O -swift-version 5 -warnings-as-errors -parse-as-library \
  -target "arm64-apple-macos$minimum" -module-name TsubameSettings \
  -import-objc-header "$root/crates/tsubame-settings-macos/include/tsubame_settings.h" \
  "$root"/crates/tsubame-settings-macos/swift/*.swift \
  -L "$release" -ltsubame_settings_macos \
  -framework SwiftUI -framework AppKit \
  -Xlinker -dead_strip \
  -o "$settings/Contents/MacOS/tsubame-settings"
sed -e "s/@VERSION@/$version/g" -e "s/@SETTINGS_ID@/$TSUBAME_SETTINGS_ID/g" \
  -e "s/@HOST_LABEL@/$TSUBAME_HOST_LABEL/g" \
  "$here/settings/Info.plist.in" > "$settings/Contents/Info.plist"
plutil -lint -s "$settings/Contents/Info.plist"
for language in ja en; do
  mkdir -p "$settings/Contents/Resources/$language.lproj"
  cp "$here/settings/$language.lproj/InfoPlist.strings" "$settings/Contents/Resources/$language.lproj/"
  plutil -lint -s "$settings/Contents/Resources/$language.lproj/InfoPlist.strings"
done
printf 'APPL????' > "$settings/Contents/PkgInfo"

# The updater, in Swift over its Rust core's static library: URLSession,
# NSWorkspace for Installer, the Security framework for the signatures
# (docs/updater.md, "macOS"), with its Info.plist built into the program
# (App Sandbox names its container by the bundle identifier). Never a test
# build's core (feature test-config, built elsewhere by
# build-update-test.sh): its configuration variable must not be in the
# program.
sed -e "s/@VERSION@/$version/g" -e "s/@UPDATE_ID@/$TSUBAME_UPDATE_ID/g" \
  "$here/update/Info.plist.in" > "$work/update-Info.plist"
plutil -lint -s "$work/update-Info.plist"
swiftc -O -swift-version 5 -warnings-as-errors \
  -target "arm64-apple-macos$minimum" -module-name TsubameUpdate \
  -import-objc-header "$root/crates/tsubame-update-macos/include/tsubame_update.h" \
  "$root"/crates/tsubame-update-macos/swift/*.swift \
  -L "$release" -ltsubame_update_macos \
  -framework AppKit -framework Security -framework CoreFoundation \
  -Xlinker -dead_strip \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker "$work/update-Info.plist" \
  -o "$app/Contents/MacOS/tsubame-update"
if grep -a -q TSUBAME_UPDATE_TEST_CONFIG "$app/Contents/MacOS/tsubame-update"; then
  echo "build-bundle: the updater was built with a test build's core" >&2
  exit 1
fi

cp "$release/tsubame-host" "$app/Contents/MacOS/tsubame-host"
if [ -n "$infer" ]; then
  # An XPC service of the bundle, which launchd starts for the host.
  service="$app/$TSUBAME_INFER_SERVICE"
  mkdir -p "$service/Contents/MacOS"
  cp "$infer" "$service/Contents/MacOS/tsubame-infer"
  sed -e "s/@VERSION@/$version/g" -e "s/@INFER_ID@/$TSUBAME_INFER_ID/g" \
    "$here/infer/Info.plist.in" > "$service/Contents/Info.plist"
  plutil -lint -s "$service/Contents/Info.plist"
fi
cp "$dict" "$app/Contents/Resources/tsubame.dic"
if [ -n "$model" ]; then
  cp "$model" "$app/Contents/Resources/models/"
fi

# The input modes' icons, drawn by AppKit.
swiftc -O -swift-version 5 -target "arm64-apple-macos$minimum" \
  "$here/make-icons.swift" -o "$work/make-icons"
"$work/make-icons" "$app/Contents/Resources"

sed -e "s/@VERSION@/$version/g" -e "s/@BUNDLE_ID@/$TSUBAME_BUNDLE_ID/g" \
  -e "s/@HOST_LABEL@/$TSUBAME_HOST_LABEL/g" \
  -e "s|@SETTINGS_APP@|$TSUBAME_SETTINGS_APP|g" -e "s/@SETTINGS_ID@/$TSUBAME_SETTINGS_ID/g" \
  "$here/Info.plist.in" > "$app/Contents/Info.plist"
plutil -lint -s "$app/Contents/Info.plist"
# The names of the input method and its modes, in Japanese and English.
for language in ja en; do
  mkdir -p "$app/Contents/Resources/$language.lproj"
  sed -e "s/@BUNDLE_ID@/$TSUBAME_BUNDLE_ID/g" "$here/$language.lproj/InfoPlist.strings" \
    > "$app/Contents/Resources/$language.lproj/InfoPlist.strings"
  plutil -lint -s "$app/Contents/Resources/$language.lproj/InfoPlist.strings"
done
printf 'APPL????' > "$app/Contents/PkgInfo"

echo "build-bundle: $app ($version)"
