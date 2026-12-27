#!/bin/bash
# Builds tsubame's installer package, or its uninstaller package, unsigned,
# on a Mac (docs/macos-installer.md):
#
#   build-pkg.sh <tsubame.app> <out.pkg>     the installer
#   build-pkg.sh --uninstaller <out.pkg>     the uninstaller
#
# The installer puts the bundle, as it is, into /Library/Input Methods and
# the launchd agents of the engine host and of the updater (agent-plist.sh)
# into /Library/LaunchAgents, owned by root; its scripts (pkg/scripts) stop
# an earlier engine host first, and afterwards load the agents into each
# graphical session and have the input method start again. The uninstaller
# has no files, only a script that removes all of that. Both run on the
# Mac's own disk, on Apple silicon with macOS 15 or later, and show pages
# in Japanese and English (pkg/install, pkg/uninstall).
#
# Whatever programs the bundle holds go in with it: sign the bundle before
# (sign-programs.sh), because a package's signature does not cover the code
# inside, and sign the package after (productsign,
# scripts/release-sign-macos.sh).
# The version is the repository's (Cargo.toml), and the bundle must have it.
set -euo pipefail

usage() {
  echo "usage: build-pkg.sh <tsubame.app> <out.pkg> | --uninstaller <out.pkg>" >&2
  exit 2
}
[ $# -eq 2 ] || usage
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
. "$here/ids.sh"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
[ -n "$version" ] || { echo "build-pkg: no version in Cargo.toml" >&2; exit 1; }

fail() {
  echo "build-pkg: $*" >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/scripts" "$work/packages"
cp "$here/ids.sh" "$here/pkg/scripts/sessions.sh" "$work/scripts/"

if [ "$1" = --uninstaller ]; then
  out=$2
  kind=uninstall
  id=$TSUBAME_UNINSTALL_PKG_ID
  cp "$here/pkg/scripts/uninstall" "$work/scripts/postinstall"
  chmod 755 "$work/scripts/postinstall"
  pkgbuild --nopayload --scripts "$work/scripts" --identifier "$id" --version "$version" \
    --min-os-version 15.0 "$work/packages/tsubame-uninstall.pkg"
else
  app=$1
  out=$2
  kind=install
  id=$TSUBAME_PKG_ID
  [ -d "$app/Contents/MacOS" ] || fail "no bundle at $app"
  plist="$app/Contents/Info.plist"
  [ "$(plutil -extract CFBundleIdentifier raw -o - "$plist")" = "$TSUBAME_BUNDLE_ID" ] ||
    fail "$app is not tsubame's input method ($TSUBAME_BUNDLE_ID)"
  bundled=$(plutil -extract CFBundleShortVersionString raw -o - "$plist")
  [ "$bundled" = "$version" ] || fail "the bundle is version $bundled, the repository $version"
  [ -x "$app/Contents/MacOS/tsubame-host" ] || fail "the bundle has no engine host"
  [ -x "$app/Contents/MacOS/tsubame-update" ] || fail "the bundle has no updater"

  # What Installer puts in place, as it is to be: nothing writable but by
  # its owner, which pkgbuild makes root (--ownership recommended).
  # Extended attributes (a download's quarantine mark) stay behind.
  payload="$work/root"
  methods="$payload$TSUBAME_INPUT_METHODS"
  agents="$payload$TSUBAME_LAUNCH_AGENTS"
  mkdir -p "$methods" "$agents"
  ditto --noextattr --noqtn --noacl "$app" "$methods/tsubame.app"
  chmod -R go-w,a+rX "$methods/tsubame.app"
  "$here/agent-plist.sh" "$TSUBAME_INPUT_METHODS/tsubame.app/Contents/MacOS/tsubame-host" \
    > "$agents/$TSUBAME_HOST_LABEL.plist"
  # The updater's agent (docs/updater.md, "macOS").
  "$here/agent-plist.sh" --update "$TSUBAME_INPUT_METHODS/tsubame.app/Contents/MacOS/tsubame-update" \
    > "$agents/$TSUBAME_UPDATE_ID.plist"
  for list in "$agents/$TSUBAME_HOST_LABEL.plist" "$agents/$TSUBAME_UPDATE_ID.plist"; do
    chmod 644 "$list"
    plutil -lint -s "$list"
  done

  # The bundle goes into the package as plain files and folders, not as a
  # bundle (no entry in the component list): Installer would take the
  # folder of an installed one away and put the new one in its place, and
  # macOS, which looks at its input methods just then, would drop tsubame
  # from them until the next login (docs/macos-installer.md, "Updating
  # without logging out"). Nor does Installer then put it wherever it finds
  # another copy with the same identifier. What only an earlier version had
  # stays behind that way: postinstall deletes what this list does not name.
  # The seals are not in it, so that it is the same for the bundle before
  # and after it is signed (compare-pkg.py).
  (cd "$methods/tsubame.app" && find . -mindepth 1 ! -path '*/_CodeSignature' ! -path '*/_CodeSignature/*') |
    LC_ALL=C sort > "$work/scripts/bundle-files.txt"
  grep -qxF ./Contents/MacOS/tsubame "$work/scripts/bundle-files.txt" || fail "the list of the bundle's files does not name the input method"
  cat > "$work/component.plist" << PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array/>
</plist>
PLIST
  plutil -lint -s "$work/component.plist"
  cp "$here/pkg/scripts/preinstall" "$here/pkg/scripts/postinstall" "$work/scripts/"
  chmod 755 "$work/scripts/preinstall" "$work/scripts/postinstall"
  pkgbuild --root "$payload" --component-plist "$work/component.plist" --scripts "$work/scripts" \
    --identifier "$id" --version "$version" --install-location / --ownership recommended \
    --min-os-version 15.0 "$work/packages/tsubame.pkg"
fi

# The product archive: the Distribution and the pages around the one
# component package.
resources="$work/resources"
cp -R "$here/pkg/$kind" "$resources"
rm "$resources/distribution.xml.in"
for strings in "$resources"/*.lproj/Localizable.strings; do
  plutil -lint -s "$strings"
done
sed -e "s/@PKG_ID@/$id/g" -e "s/@VERSION@/$version/g" "$here/pkg/$kind/distribution.xml.in" \
  > "$work/distribution.xml"
mkdir -p "$(dirname "$out")"
rm -f "$out"
productbuild --distribution "$work/distribution.xml" --resources "$resources" \
  --package-path "$work/packages" "$out"

# What Installer shows of it, as a check that the Distribution was read:
# its title is looked up in Localizable.strings.
title=$(installer -pkginfo -pkg "$out" | head -n 1)
case "$title" in
  "" | SU_TITLE) fail "Installer does not read the package's title ($title)" ;;
esac
echo "build-pkg: $out ($kind, $version, \"$title\", $(du -h "$out" | cut -f 1), unsigned)"
