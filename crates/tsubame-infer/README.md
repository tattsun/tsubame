# tsubame-infer

The inference process of [tsubame](../../README.md): the language model
behind a pipe.

It is not a program to run by hand. The engine host starts it, with a
private pipe as its standard input, the model file, already open, as its
standard output, and as few rights as the operating system lets a process
be started with. (In the macOS bundle launchd starts it instead, as an XPC
service, and the pipe and the file are handed over by XPC.) Before it reads
a byte of the model it gives up what is left: files, sockets, other
processes. Then it answers two questions until the pipe closes: where the
model disagrees with a conversion, and how it would continue a text. Started
any other way it exits at once.
[ipc-security.md](../../docs/ipc-security.md#the-inference-process) says
what is taken away on which system, and what is not.

The engine host does not link this crate, and CI checks that it does not:
llama.cpp belongs in the process without rights.

## Two builds

| | Needs | Gives |
| --- | --- | --- |
| default | Rust only | A program that answers every start with "no runtime". The host then converts with the dictionary alone. |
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

Nothing is downloaded during the build, and no prebuilt binaries are used.

**The source.** [`llama.cpp.lock`](llama.cpp.lock) names one upstream commit,
the paths of it that are compiled, and the SHA-256 of an archive of exactly
those paths; its comments say how to move to another commit. The build
script refuses a source directory that `scripts/fetch-llama.sh` did not
verify against the lock file.

**The build.** `build.rs` runs CMake on [`native/CMakeLists.txt`](native/CMakeLists.txt),
which builds llama.cpp's libraries statically, with everything optional
switched off, plus [`native/tsubame_llama.cpp`](native/tsubame_llama.cpp), a
shim that is the only code calling llama.cpp. Rust sees the shim's C
interface (declared by hand in `src/llama.rs`), never llama.cpp's own
headers. A change to that interface raises `TSU_LLAMA_ABI` in
`native/tsubame_llama.h` and `ABI` in `src/llama.rs`.

Environment variables read by the build:

| Variable | Meaning | Default |
| --- | --- | --- |
| `TSUBAME_LLAMA_CPU` | Instruction sets the CPU backend may use: `native` (what the build machine has), `x86-64-v3` (AVX2, FMA, F16C, BMI2), or `baseline` (SSE4.2). On ARM the last two both mean the compiler's default. | `native` |
| `TSUBAME_LLAMA_SRC` | The verified source directory. | `third_party/llama.cpp` |
| `TSUBAME_LLAMA_BUILD_DIR` | Where CMake builds. | `tsubame-llama/<cpu>` in Cargo's target directory; with MSVC and the static C runtime (this workspace's default), `<cpu>-static-crt` |
| `CMAKE` | The CMake executable. | `cmake` |
| `MACOSX_DEPLOYMENT_TARGET` | macOS: the oldest version the program is for, as for the Rust code. | the SDK's version |

A distributed x86-64 build is `x86-64-v3`. Before it loads the model, the
program checks that the processor has the instructions it was built for; if
not, it tells the host, which converts with the dictionary alone. A `native`
build is for the machine that built it and checks nothing.

On Windows (MSVC) llama.cpp is compiled with the static C runtime, like
everything tsubame builds for Windows (`.cargo/config.toml`), so that the
program needs no Visual C++ redistributable. `RUSTFLAGS` in the environment
replaces that setting; the crate refuses to compile without `crt-static`.

Only the CPU backend is built, on every system (on macOS with Apple's
Accelerate): a process that may do nothing but compute cannot reach a GPU,
and a Metal backend that is merely compiled in is initialised anyway and
fails. The command-line tool's `--gpu-layers` has no effect in this build.

## Tests

```sh
cargo test -p tsubame-infer                      # the program without a runtime: arguments, refusals
cargo test -p tsubame-infer --features llama     # plus the runtime and the real model, in-process and as a process
```

The tests that need the model look for it at `$TSUBAME_MODEL` or in
`data/models/` and are skipped when it is not there. Set
`TSUBAME_REQUIRE_MODEL=1` to make its absence a failure, as CI does.
