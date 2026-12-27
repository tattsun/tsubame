#!/bin/bash
# macos.yml's job "the package for trying it by hand, installed and typed
# through": the testers' package of the frontend job, whose bundle has
# Mozc's dictionary, put in place as a release's is and typed through on a
# machine where tsubame was never installed, as release.yml's macos-try
# does with the signed package.
# Before it runs, the package is in target/download/tsubame-macos.tar.gz.
# scripts/macos-ci/lib.sh says how this is run.
. "$(dirname "$0")/lib.sh"

STEPS='
toolchain success - -   Install the pinned toolchain
cli       success - -   The command-line tool
typed     success 20 gui Installed, typed through and removed
'

step_toolchain() {
  scripts/ci-install-rust.sh
}

# For the host's counts of what was learned (ci-typing.sh signs a copy of
# the tool as tsubame's, for the host's Mach service). macos-try cannot
# compare them: a release's host answers no command-line tool.
step_cli() {
  cargo build --release --locked -p tsubame-cli
}

# An installer package made around the bundle (build-pkg.sh), installed by
# macOS's installer as root, typed through as it was installed (ci-typing.sh
# with TSUBAME_INSTALLED=1) and removed by the uninstaller package.
step_typed() {
  export TSUBAME_CLI=$PWD/target/release/tsubame
  set -uo pipefail
  . packaging/macos/ids.sh
  work=target/package-typed
  mkdir -p "$work"
  tar -xzf target/download/tsubame-macos.tar.gz -C "$work"
  packaging/macos/build-pkg.sh "$work/tsubame-macos/tsubame.app" "$work/tsubame.pkg"
  packaging/macos/build-pkg.sh --uninstaller "$work/tsubame-uninstall.pkg"
  sudo installer -pkg "$work/tsubame.pkg" -target /
  installed="$TSUBAME_INPUT_METHODS/tsubame.app"
  host="$installed/Contents/MacOS/tsubame-host"
  for _ in $(seq 100); do
    "$host" status --mach-service "$TSUBAME_HOST_LABEL" > /dev/null 2>&1 && break
    sleep 0.2
  done
  # sed reads to the end: head would close the pipe on the host.
  "$host" status --mach-service "$TSUBAME_HOST_LABEL" 2>&1 | sed -n 1,5p
  status=0
  TSUBAME_INSTALLED=1 TSUBAME_PKG="$PWD/$work/tsubame.pkg" packaging/macos/ci-typing.sh "$installed" target/evidence || status=1
  sudo installer -pkg "$work/tsubame-uninstall.pkg" -target / || status=1
  [ ! -e "$installed" ] || { echo "$installed is still there"; status=1; }
  exit "$status"
}

macos_ci_main "$@"
