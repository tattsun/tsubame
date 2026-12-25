#!/bin/bash
# macos.yml's job "neural lane": what the jobs of that name in ci.yml
# (Linux) and windows.yml run, without clippy with the runtime (Linux
# only), the import checks (Windows only) and the run of live conversion
# through the engine host. That includes the inference program's own tests
# (the macOS sandbox, probed from inside) and a run through the engine
# host. Nothing here uses a secret. scripts/macos-ci/lib.sh says how this
# is run.
. "$(dirname "$0")/lib.sh"

# Not "native": a cached build must run on whichever machine the next job
# lands on. Every hosted x86-64 runner has AVX2; ignored on ARM.
export TSUBAME_LLAMA_CPU=x86-64-v3
# A missing model fails the tests here instead of skipping them.
export TSUBAME_REQUIRE_MODEL=1

STEPS='
toolchain   success - - Install the pinned toolchain
fetch-llama success - - Fetch pinned llama.cpp
fetch-model success - - Fetch the pinned model
build       success - - Build
tests       success - - Tests
smoke       success - - Smoke run (typing two short sentences)
host-smoke  success - - Smoke run through the engine host
summary     always  - - Summary
'

step_toolchain() {
  scripts/ci-install-rust.sh
}

# A copy restored from a cache (macos.yml) is checked against its SHA-256
# before anything uses it.
step_fetch_llama() {
  scripts/fetch-llama.sh
}

step_fetch_model() {
  scripts/fetch-model.sh
}

step_build() {
  cargo build --release --locked -p tsubame-cli --features neural
  cargo build --release --locked -p tsubame-infer --features llama
  cargo build --release --locked -p tsubame-host
}

# tsubame-infer's tests start the inference process the way the engine host
# does: with reduced rights, the model as an open file, and a private pipe.
# They fail if the sandbox is not in force. All three run, and every binary
# in each, even after a failure (as in the job build + tests).
step_tests() {
  status=0
  cargo test --release --locked -p tsubame-neural --no-fail-fast || status=1
  cargo test --release --locked -p tsubame-infer --features llama --no-fail-fast -- --nocapture || status=1
  cargo test --release --locked -p tsubame-cli --features neural --no-fail-fast || status=1
  exit "$status"
}

# A look at the lane on this system, on the hand-written test dictionary
# (no data to download): which backend was built, and how long a
# keystroke's verification takes for a short sentence.
step_smoke() {
  target/release/tsubame dict build \
    --mozc crates/tsubame-core/tests/fixtures/mozc-mini --output mini.dic
  cat > mini.json << 'ITEMS'
[{"index": "1", "context_text": "", "input": "ネコガサカナヲタベル",
  "expected_output": ["猫が魚を食べる"]},
 {"index": "2", "context_text": "", "input": "ニホンゴヲベンキョウスル",
  "expected_output": ["日本語を勉強する"]}]
ITEMS
  target/release/tsubame bench typing --dict mini.dic --data mini.json \
    --neural --cache-items 2 --paced-items 2 | tee neural-smoke.txt
}

# The same two sentences typed into the real engine host, which starts the
# real inference process inside the macOS sandbox and pushes what the model
# verified. The frontend job does the same with the bundle's programs
# (frontend.sh, step_cost).
step_host_smoke() {
  target/release/tsubame bench typing --dict mini.dic --data mini.json \
    --through-host --paced-items 2 --starts 2 --loads 0,4 | tee neural-host-smoke.txt
  target/release/tsubame bench accuracy --dict mini.dic --data mini.json \
    --through-host | tee -a neural-host-smoke.txt
  # Both readings were verified, and the verified text was pushed.
  grep -q '  updates  *2 arrived' neural-host-smoke.txt
}

step_summary() {
  {
    for part in smoke:'two short sentences on the test dictionary' \
      host-smoke:'the same through the engine host and its inference process'; do
      [ -f "neural-${part%%:*}.txt" ] || continue
      echo "### Neural lane, ${part#*:} (shared CI runner, CPU only)"
      echo '```'
      cat "neural-${part%%:*}.txt"
      echo '```'
    done
  } >> "$GITHUB_STEP_SUMMARY"
}

macos_ci_main "$@"
