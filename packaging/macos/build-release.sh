#!/bin/bash
# Builds the files of a macOS release, unsigned, on a Mac with Xcode
# (docs/release.md, "macOS"):
#
#   build-release.sh <folder> --team <Team ID> --data <data folder>
#
# <data folder> is what scripts/fetch-data.sh, scripts/fetch-model.sh and
# `tsubame dict build` made: tsubame.dic, mozc/ (for its notices),
# postal/edition.txt, and one model in models/. Into <folder>/out it
# writes, for the version in Cargo.toml:
#
#   tsubame-<version>-macos-arm64-unsigned.tar.gz   tsubame.app, unsigned
#   tsubame-<version>-macos-arm64-unsigned.pkg      the installer package
#   tsubame-uninstall-unsigned.pkg                  the uninstaller package
#
# The bundle is built for the team (TSUBAME_TEAM_ID), so that once it is
# signed with that team's Developer ID its programs accept each other;
# until then they do not, and it is not for use. The release workflow
# signs, packages, notarizes and staples from these files
# (scripts/release-sign-macos.sh; scripts/sign-macos.sh by hand). The Team
# ID is given here and never kept in the repository. The bundle holds the
# licences and notices of what it is made from, and BUILD-INFO.txt.
set -euo pipefail

usage() {
  echo "usage: build-release.sh <folder> --team <Team ID> --data <data folder>" >&2
  exit 2
}
[ $# -ge 1 ] || usage
folder=$1
shift
team= data=
while [ $# -gt 0 ]; do
  case $1 in
    --team) team=${2:?}; shift 2 ;;
    --data) data=${2:?}; shift 2 ;;
    *) usage ;;
  esac
done
[ -n "$team" ] && [ -n "$data" ] || usage
case "$team" in
  [A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9][A-Z0-9]) ;;
  *) echo "build-release: a Team ID is ten upper-case letters and digits" >&2; exit 2 ;;
esac

fail() {
  echo "build-release: $*" >&2
  exit 1
}

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
data=$(cd "$data" && pwd)
[ -f "$data/tsubame.dic" ] || fail "no tsubame.dic in $data"
[ -f "$data/mozc/LICENSE" ] || fail "no mozc/LICENSE in $data"
[ -f "$data/postal/edition.txt" ] || fail "no postal/edition.txt in $data"
models=("$data"/models/*.gguf)
[ ${#models[@]} -eq 1 ] && [ -f "${models[0]}" ] || fail "expected one model in $data/models"

mkdir -p "$folder"
folder=$(cd "$folder" && pwd)
rm -rf "$folder/bundle" "$folder/out"
mkdir -p "$folder/out"
TSUBAME_TEAM_ID=$team "$here/build-bundle.sh" "$folder/bundle" --dict "$data/tsubame.dic" \
  --model "${models[0]}"
app="$folder/bundle/tsubame.app"

# Built for the team: the host says so first. All it says is read (sed,
# not head, which leaves after the line and closes the pipe on the host).
first=$("$app/Contents/MacOS/tsubame-host" signing | sed -n 1p)
[ "$first" = "team      $team" ] || fail "the host was not built for the team (it says: $first)"

# Then check-release.sh, as far as it can go before anything is signed. It
# refuses this bundle, which has no signature yet, and must refuse it for
# that alone: none of its programs may be found built for another team or
# for none. Signing adds signatures and changes nothing those checks read,
# so a bundle that passes here passes them again once it is signed
# (scripts/release-sign-macos.sh runs check-release.sh in full then).
status=0
"$here/check-release.sh" "$app" "$team" > "$folder/check-release.txt" 2>&1 || status=$?
[ "$status" -eq 1 ] || {
  cat "$folder/check-release.txt" >&2
  fail "check-release.sh ended with $status on the unsigned bundle; 1, not a release, was expected"
}
if grep -E "not built for team|is a test build" "$folder/check-release.txt" >&2; then
  fail "check-release.sh would refuse this bundle even once it is signed (all it said: $folder/check-release.txt)"
fi
echo "build-release: check-release.sh finds every program built for team $team; the rest waits for the signatures"

# What it is made from travels with it, as in the Windows installer.
resources="$app/Contents/Resources"
mkdir -p "$resources/licenses"
cp "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$root/THIRD_PARTY_NOTICES" "$resources/licenses/"
cp "$data/mozc/LICENSE" "$resources/licenses/MOZC-LICENSE.txt"
cp "$data/mozc/README.txt" "$resources/licenses/MOZC-DICTIONARY-README.txt"
commit=$(git -C "$root" rev-parse HEAD)
{
  echo "tsubame $version"
  echo "commit $commit"
  [ -n "${GITHUB_RUN_ID:-}" ] && echo "workflow run $GITHUB_RUN_ID"
  echo "built on $(sw_vers -productName) $(sw_vers -productVersion), Xcode $(xcodebuild -version | sed -n '1s/^Xcode //p'), for Apple silicon, macOS 15 and later"
  echo "a release build for team $team: unsigned until the release signs it"
  echo "model: $(basename "${models[0]}")"
  echo "postal codes: Japan Post's edition of $(cat "$data/postal/edition.txt")"
} > "$resources/BUILD-INFO.txt"

# The macOS counterpart of the Windows import check
# (scripts/check-pe-imports.py), on what is released.
python3 -I -B "$root/scripts/check-macho-imports.py" --cross-check --minos 15.0 "$app"

out="$folder/out"
stem="tsubame-$version-macos-arm64-unsigned"
# As a tar file, which keeps modes; this bundle is the one that is signed.
tar -czf "$out/$stem.tar.gz" -C "$folder/bundle" tsubame.app
"$here/build-pkg.sh" "$app" "$out/$stem.pkg"
"$here/build-pkg.sh" --uninstaller "$out/tsubame-uninstall-unsigned.pkg"
ls -l "$out"
echo "build-release: tsubame $version for team $team, unsigned, in $out"
