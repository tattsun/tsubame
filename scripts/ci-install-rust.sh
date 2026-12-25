#!/usr/bin/env bash
# Installs the toolchain named in rust-toolchain.toml using the rustup that
# GitHub-hosted runners ship with. Spelled out (rather than relying on
# rustup's implicit installation, whose default has changed between versions)
# so that the step behaves the same on every runner image.
#
#     scripts/ci-install-rust.sh [--from-image] [target...]
#
# Targets named are added to it. With `--from-image` (the jobs of
# .github/workflows/checks.yml) nothing is downloaded when the
# stable toolchain on the runner's image is the version named: it is the
# same release from the same place, and the steps that follow use it.
set -euo pipefail

cd "$(dirname "$0")/.."
channel="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
if [ -z "$channel" ]; then
  echo "error: no channel in rust-toolchain.toml" >&2
  exit 1
fi
from_image=false
if [ "${1:-}" = --from-image ]; then
  from_image=true
  shift
fi
# `rustc 1.100.1 (hash date)`, and the two components the checks use.
if [ "$from_image" = true ] &&
  [ "$(rustc +stable --version 2>/dev/null | cut -d ' ' -f 2)" = "$channel" ] &&
  cargo +stable fmt --version > /dev/null 2>&1 &&
  cargo +stable clippy --version > /dev/null 2>&1; then
  export RUSTUP_TOOLCHAIN=stable
  echo "RUSTUP_TOOLCHAIN=stable" >> "$GITHUB_ENV"
  echo "the image's stable toolchain is $channel"
else
  rustup toolchain install "$channel" --profile minimal \
    --component rustfmt --component clippy --no-self-update
fi
if [ $# -gt 0 ]; then
  rustup target add "$@"
fi
rustc --version
cargo --version
