# Fuzz targets

libFuzzer targets for everything in tsubame that parses bytes from another
process:

| Target | What it exercises |
|---|---|
| `decode_request` | The host's decoder for requests from a frontend |
| `decode_reply` | The frontend's decoder for replies and updates from the host |
| `frames` | The frame splitter fed a stream in arbitrary pieces, with both decoders behind it |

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

The `Fuzz` workflow runs all three weekly, on demand (with a chosen
duration), and briefly on pull requests that touch the protocol code. A
crash fails the job and the input is printed in the log, base64-encoded;
decode it into a file and pass the file to `cargo fuzz run <target> <file>`
to reproduce.

This directory is a Cargo workspace of its own, with its own `Cargo.lock`,
so that the fuzzing runtime never becomes a dependency of tsubame itself.
