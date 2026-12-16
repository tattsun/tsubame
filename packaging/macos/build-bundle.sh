#!/bin/bash
# Builds tsubame.app, the macOS input method, on a Mac with Xcode:
#
#   build-bundle.sh <folder> --dict <tsubame.dic> [--infer <tsubame-infer>] [--model <file.gguf>]
#
# The bundle is unsigned; sign-bundle.sh signs it (ad hoc, or with a
# Developer ID). The layout and what each program may do:
# docs/macos-frontend.md. Apple silicon only (the proposed beta), macOS 15
# and later.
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

cd "$root"
MACOSX_DEPLOYMENT_TARGET=$minimum cargo build --release --locked --target "$target" \
  -p tsubame-imk -p tsubame-host
release="$root/target/$target/release"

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

cp "$release/tsubame-host" "$app/Contents/MacOS/tsubame-host"
if [ -n "$infer" ]; then
  cp "$infer" "$app/Contents/MacOS/tsubame-infer"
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
