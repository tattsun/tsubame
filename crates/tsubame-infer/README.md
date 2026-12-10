# tsubame-infer

The inference process of [tsubame](../../README.md): the language model
behind a pipe.

```text
tsubame-infer --model <name> [--threads <n>]
```

It is not a program to run by hand. The engine host starts it, with a
private pipe as its standard input and the model file, already open, as its
standard output, and with as few rights as the operating system lets a
process be started with; the program gives up what is left (files, sockets,
other processes) before it reads a byte of the model, and then answers two
questions for as long as the pipe is open: where the model disagrees with a
conversion, and how it would continue a text. Started any other way it
exits at once. [ipc-security.md](../../docs/ipc-security.md#the-inference-process)
says what is taken away on which system, and what is not.

The engine host does not link this crate, and CI checks that it does not:
llama.cpp belongs in the process without rights.

## Two builds

| | Needs | Gives |
| --- | --- | --- |
| default | Rust only | A program that answers every start with "no runtime". The host then converts with the dictionary alone. No C or C++ is compiled. |
| `--features llama` | CMake 3.16+, a C++17 compiler, the llama.cpp source | The program with llama.cpp in it, and `LlamaScorer` for programs that want the model in their own process (the command-line tool's `neural` feature). |

The workspace's default build and `cargo test --workspace` use the first.

## Building with llama.cpp

```sh
scripts/fetch-llama.sh        # the pinned source, to third_party/llama.cpp
scripts/fetch-model.sh        # the pinned model, to data/models/
cargo build --release -p tsubame-infer --features llama   # the inference program
cargo build --release -p tsubame-host                     # the engine host, which starts it
cargo build --release -p tsubame-cli --features neural    # the command-line tool, with the model in its own process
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
| `TSUBAME_LLAMA_BUILD_DIR` | Where CMake builds. | `tsubame-llama/<cpu>` in Cargo's target directory |
| `CMAKE` | The CMake executable. | `cmake` |

A program built with `x86-64-v3` checks, before it loads the model, that the
processor it runs on has those instructions, and tells the host if it does
not (the lane is then off, "this processor is too old for the inference
program"); `baseline` checks for SSE4.2 in the same way, and runs on any
x86-64 CPU from the last fifteen years. A `native` build is for the machine
that built it and checks nothing. There is no run-time dispatch between
instruction sets: a distributed build is `x86-64-v3`, and on an older
processor tsubame converts with its dictionary alone.

On Windows (MSVC) the program is linked with the static C runtime, like
everything tsubame builds for Windows (`.cargo/config.toml`), and the build
script has CMake compile llama.cpp the same way, so that it needs no Visual
C++ redistributable on the machine it is installed on. `RUSTFLAGS` in the
environment replaces that setting: the crate refuses to compile for Windows
without `crt-static`.

Only the CPU backend is built, on every system (on macOS with Apple's
Accelerate). The model runs in a process that is allowed nothing but
computation, and from there a GPU cannot be reached; a Metal backend that is
merely compiled in is initialised anyway and fails. `--gpu-layers` is still
accepted by the command-line tool and has no effect in this build.

## Tests

```sh
cargo test -p tsubame-infer                      # the program without a runtime: arguments, refusals
cargo test -p tsubame-infer --features llama     # plus the runtime and the real model, in-process and as a process
```

The tests that need the model look for it at `$TSUBAME_MODEL` or in
`data/models/` and are skipped when it is not there. Set
`TSUBAME_REQUIRE_MODEL=1` to make its absence a failure, as CI does.
