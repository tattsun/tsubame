# Fuzz targets

libFuzzer targets for everything in tsubame that parses bytes from another
process, or from a file someone brings:

| Target | What it exercises |
|---|---|
| `decode_request` | The host's decoder for requests from a frontend |
| `decode_reply` | The frontend's decoder for replies and updates from the host |
| `frames` | The frame splitter fed a stream in arbitrary pieces, with both decoders behind it |
| `wire_request` | The inference process's decoder for what the host sends it |
| `wire_reply` | The host's decoder for what the inference process sends: the process that runs the model is the least trusted one |
| `wire_frames` | The frame splitter of that pipe, with both of its decoders behind it |
| `import_file` | Reading a dictionary file exported by another input method (`tsubame_core::user::import`): encodings, formats, limits |

The first three are the protocol between frontends and the engine host
(`tsubame_ipc::proto`); the last three are the private format between the
host and its inference process (`tsubame_neural::wire`). `import_file` is
the user dictionary import of the command-line tool and the dictionary
tool.

Each checks that nothing panics, and that what decodes re-encodes to the
same bytes (or, for `frames`, that the result does not depend on how the
stream was cut).

## Running

Needs a nightly toolchain and `cargo-fuzz`:

```
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
cargo +nightly fuzz run decode_reply -- -max_total_time=60
cargo +nightly fuzz run frames -- -max_total_time=60
```

Run from the repository root. `fuzz/seeds/<target>` holds a few valid
inputs to start from; pass it as a second corpus directory to use them:

```
cargo +nightly fuzz run decode_request fuzz/corpus/decode_request fuzz/seeds/decode_request
```

The `Fuzz` workflow runs all seven weekly, on demand (with a chosen
duration), and briefly on pull requests that touch the code of either
format. A
crash fails the job and the input is printed in the log, base64-encoded;
decode it into a file and pass the file to `cargo fuzz run <target> <file>`
to reproduce.

This directory is a Cargo workspace of its own, with its own `Cargo.lock`,
so that the fuzzing runtime never becomes a dependency of tsubame itself.
