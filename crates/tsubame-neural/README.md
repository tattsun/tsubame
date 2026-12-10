# tsubame-neural

The neural verification lane of [tsubame](../../README.md): a small local
language model reads the dictionary lane's draft and corrects it through
prefix constraints on the lattice. The crate documentation (`cargo doc -p
tsubame-neural --open`) describes the loop and the API; this file is about
building it.

## Two builds

| | Needs | Gives |
| --- | --- | --- |
| default | Rust only | The verification loop, the worker lane, the model pinning, and a stand-in scorer for tests. No C or C++ is compiled. |
| `--features llama` | CMake 3.16+, a C++17 compiler, the llama.cpp source | `LlamaScorer`: inference through llama.cpp. |

The workspace's default build and `cargo test --workspace` use the first.
The command-line tool turns the second on with its `neural` feature.

## Building with llama.cpp

```sh
scripts/fetch-llama.sh        # the pinned source, to third_party/llama.cpp
scripts/fetch-model.sh        # the pinned model, to data/models/
cargo build --release -p tsubame-cli --features neural
target/release/tsubame convert --neural きょうはいいてんきですね
```

Nothing is downloaded during the build, and the engine never downloads
anything.

**The source.** [`llama.cpp.lock`](llama.cpp.lock) names one upstream commit,
the paths of it that are compiled (the library, not its tools, server or
examples), and the SHA-256 of an archive of exactly those paths.
`scripts/fetch-llama.sh` fetches the commit with git, writes the archive,
checks the hash, and unpacks the archive: the tree that gets compiled is the
bytes that were hashed. The build script refuses a source directory the fetch
script did not verify against the current lock file. No prebuilt binaries are
used anywhere.

**The build.** `build.rs` runs CMake on [`native/CMakeLists.txt`](native/CMakeLists.txt),
which builds llama.cpp's `llama` and `ggml` libraries statically, with
everything optional switched off (tools, server, the `common` library and
its HTTP client, OpenMP, BLAS, dynamic backend loading), plus
[`native/tsubame_llama.cpp`](native/tsubame_llama.cpp): a shim of about
350 lines that is the only code calling llama.cpp. Rust sees the shim's C
interface (opaque pointers, integers, byte buffers; declared by hand in
`src/llama.rs`), never llama.cpp's own headers, so no binding generator and
no binding crate are involved.

Environment variables read by the build:

| Variable | Meaning | Default |
| --- | --- | --- |
| `TSUBAME_LLAMA_CPU` | Instruction sets the CPU backend may use: `native` (what the build machine has), `x86-64-v3` (AVX2, FMA, F16C, BMI2), or `baseline` (SSE4.2). Ignored on ARM. | `native` |
| `TSUBAME_LLAMA_SRC` | The verified source directory. | `third_party/llama.cpp` |
| `TSUBAME_LLAMA_BUILD_DIR` | Where CMake builds. | `target/tsubame-llama/<cpu>` |
| `CMAKE` | The CMake executable. | `cmake` |

A build made with `native` or `x86-64-v3` will crash with an illegal
instruction on a CPU that lacks those instructions; tsubame itself never
requires AVX2, and `baseline` runs on any x86-64 CPU from the last fifteen
years. There is no run-time dispatch between instruction sets yet (see the
main README).

Only the CPU backend is built, on every system (on macOS with Apple's
Accelerate). The model runs in a process that is allowed nothing but
computation, and from there a GPU cannot be reached; a Metal backend that is
merely compiled in is initialised anyway and fails. `--gpu-layers` is still
accepted by the command-line tool and has no effect in this build.

## Models

[`models.lock`](models.lock) lists the models tsubame knows: name, prompt
format, size, SHA-256, and the URL of one file at an immutable upstream
revision. `scripts/fetch-model.sh` downloads one and checks it. The engine
hashes the file again on every load, through the same open file handle the
runtime then reads from, and refuses a file that is not the one named: the
parser never sees bytes that were not checked.

Another model of the zenz family can be tried without editing the lock file
by naming its hash:

```sh
tsubame convert --neural --model path/to/model.gguf \
    --model-name my-model --model-format zenz-v3 --model-sha256 <hex> よみ
```

The default is `zenz-v3.2-small` (a GPT-2 of about 95M parameters by
Miwa-Keita, quantized to Q5_K_M, 74 MB, CC BY-SA 4.0).

## Tests

```sh
cargo test -p tsubame-neural                     # the loop, with a stand-in model
cargo test -p tsubame-neural --features llama    # plus the runtime and the real model
```

The tests that need the model look for it at `$TSUBAME_MODEL` or in
`data/models/` and are skipped when it is not there. Set
`TSUBAME_REQUIRE_MODEL=1` to make its absence a failure, as CI does.
