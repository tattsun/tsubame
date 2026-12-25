#!/bin/bash
# macos.yml's job "settings app" (docs/macos-frontend.md, "The settings
# app"): its core's tests against a host in the test's own process, then
# the bundle without the neural lane, signed ad hoc and installed, and the
# app opened on each of its pages in the light and the dark appearance and
# photographed (ci-settings.sh).
# scripts/macos-ci/lib.sh says how this is run.
. "$(dirname "$0")/lib.sh"

STEPS='
toolchain success      -  -   Install the pinned toolchain
runner    success      -  -   The runner
build     success      -  -   Build
tests     success      -  -   Tests of the settings app'"'"'s core
bundle    success      -  -   The bundle with the settings app
photos    after:bundle 15 gui The settings app, page by page, in light and dark
'

step_toolchain() {
  scripts/ci-install-rust.sh
}

step_runner() {
  sw_vers
  xcodebuild -version
  swift --version
}

step_build() {
  cargo build --release --locked -p tsubame-cli
  target/release/tsubame dict build \
    --mozc crates/tsubame-core/tests/fixtures/mozc-mini --output target/mini.dic
}

step_tests() {
  cargo test --release --locked -p tsubame-settings -p tsubame-settings-macos
}

# What the settings app links (otool, before the check that judges it), its
# entitlements as signed, and the import check of the whole bundle with it.
step_bundle() {
  packaging/macos/build-bundle.sh target/bundle --dict target/mini.dic
  packaging/macos/sign-bundle.sh target/bundle/tsubame.app
  settings="target/bundle/tsubame.app/Contents/Helpers/tsubame Settings.app"
  otool -L "$settings/Contents/MacOS/tsubame-settings"
  ls -l "$settings/Contents/MacOS"
  codesign --display --entitlements - "$settings"
  python3 -I scripts/check-macho-imports.py --cross-check --minos 15.0 \
    target/bundle/tsubame.app
  if packaging/macos/check-release.sh target/bundle/tsubame.app 0000000000; then
    echo "a development build passed check-release.sh"
    exit 1
  fi
}

step_photos() {
  export TSUBAME_CLI=$PWD/target/release/tsubame
  packaging/macos/ci-settings.sh target/bundle/tsubame.app target/evidence
}

macos_ci_main "$@"
