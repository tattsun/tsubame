#!/bin/bash
# Not for main. Builds two versions of the bundle for compare-typing.sh, on
# one runner with one toolchain:
#
#   compare-build.sh <folder> <label>=<commit> <label>=<commit>
#
# Each gets the same line in the system log for every key that comes to the
# input method: a number, when it came after its press and how long it took,
# never which key. Run from a copy outside the checkout, which it changes.
set -euo pipefail
out=$1
shift
mkdir -p "$out"
for pair in "$@"; do
  label=${pair%%=*} commit=${pair#*=}
  echo "--- $label: $commit"
  git checkout -q -f --detach "$commit"
  git log -1 --format='%H %s'
  python3 -I - "$label" << 'PY'
import sys
path = "crates/tsubame-imk/swift/Controller.swift"
text = open(path, encoding="utf-8").read()
old = """    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
"""
new = """    private static var counted = 0

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        let came = ProcessInfo.processInfo.systemUptime
        TsubameInputController.counted += 1
        let number = TsubameInputController.counted
        let pressed: TimeInterval = event?.timestamp ?? came
        defer {
            let took = Int((ProcessInfo.processInfo.systemUptime - came) * 1_000_000)
            Log.note("counted @LABEL@ \\(number) after \\(Int((came - pressed) * 1000)) ms took \\(took) us")
        }
""".replace("@LABEL@", sys.argv[1])
assert text.count(old) == 1
open(path, "w", encoding="utf-8").write(text.replace(old, new))
PY
  cargo build --release --locked -p tsubame-cli
  target/release/tsubame dict build \
    --mozc crates/tsubame-core/tests/fixtures/mozc-mini --output "target/mini-$label.dic"
  packaging/macos/build-bundle.sh "$out/$label" --dict "target/mini-$label.dic" \
    --model data/models/zenz-v3.2-small.gguf
  packaging/macos/sign-bundle.sh "$out/$label/tsubame.app"
  codesign --verify --strict "$out/$label/tsubame.app"
  git checkout -q -f .
done
