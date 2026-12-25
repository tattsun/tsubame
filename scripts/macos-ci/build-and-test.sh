#!/bin/bash
# macos.yml's job "build + tests": the workspace built and tested on macOS,
# and the cost of the process boundary measured. scripts/macos-ci/lib.sh
# says how this is run.
. "$(dirname "$0")/lib.sh"

STEPS='
toolchain success - - Install the pinned toolchain
build     success - - Build
tests     success - - Tests
ipc       success - - IPC round trip
downloads failure-too - - Downloads that fail are tried again
'

step_toolchain() {
  scripts/ci-install-rust.sh
}

step_build() {
  cargo build --workspace --all-targets --locked
}

# Every test binary runs even after one fails: this is the only place where
# the workspace's tests run on macOS, and a failing binary must not hide
# the crates after it. TSUBAME_TEST_SUDO enables the access-control tests
# that need a second user.
step_tests() {
  TSUBAME_TEST_SUDO=1 cargo test --workspace --locked --no-fail-fast
}

# The cost of the process boundary differs by OS (Unix socket, named pipe),
# so it is measured on each. The fixture dictionary makes the conversion
# itself negligible.
step_ipc() {
  cargo build --release --locked -p tsubame-cli -p tsubame-host
  target/release/tsubame dict build \
    --mozc crates/tsubame-core/tests/fixtures/mozc-mini --output target/mini.dic
  target/release/tsubame bench ipc --dict target/mini.dic --rounds 200 | tee ipc.txt
  {
    echo '### IPC round trip (fixture dictionary; shared CI runner, expect noise)'
    echo '```'
    cat ipc.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
}

# scripts/download.sh with macOS's own curl, bash, awk and date, against a
# local server that fails (docs/ci.md, "Downloads"): macOS's curl can end
# differently from the one of the Linux checks after the same answer.
step_downloads() {
  python3 -I -B scripts/ci-download-test.py
}

macos_ci_main "$@"
