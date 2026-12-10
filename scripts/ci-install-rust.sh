#!/usr/bin/env bash
# Installs the toolchain named in rust-toolchain.toml using the rustup that
# GitHub-hosted runners ship with. Spelled out (rather than relying on
# rustup's implicit installation, whose default has changed between versions)
# so that the step behaves the same on every runner image.
set -euo pipefail

cd "$(dirname "$0")/.."
channel="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
if [ -z "$channel" ]; then
  echo "error: no channel in rust-toolchain.toml" >&2
  exit 1
fi
rustup toolchain install "$channel" --profile minimal \
  --component rustfmt --component clippy --no-self-update
rustc --version
cargo --version
