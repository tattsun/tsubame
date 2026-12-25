# Fuzz targets

libFuzzer targets for everything in tsubame that parses bytes from another
process, from a file someone brings or from the network, and for the engine
host as the least trusted of its clients meets it:

| Target | What it exercises |
|---|---|
| `decode_reply` | The frontend's decoder for replies and updates from the host |
| `decode_request` | The host's decoder for requests from a frontend |
| `frames` | The frame splitter of the protocol between frontends and the host, fed a stream in arbitrary pieces, with both decoders behind it |
| `import_file` | Reading a dictionary file exported by another input method (`tsubame_core::user::import`, with macOS's property list in `user::plist`): encodings, formats, limits |
| `sandboxed_session` | A whole engine host, run in-process, fed request sequences through the endpoint for sandboxed applications (Unix) |
| `sealed_file` | The form of an encrypted file (`tsubame_ipc::store::sealed`), which the host reads the input history as on Windows, up to where the system's cryptography takes over |
| `update_address` | The updater's reading of the addresses GitHub redirects it to (`tsubame_update::url`): only `https` to GitHub's two hosts |
| `update_manifest` | The update manifest and the strict JSON reader under it (`tsubame_update::manifest`, `tsubame_update::json`) |
| `update_package` | The macOS updater reading what an installer package is (`tsubame_update::package`): the archive's table of contents and `PackageInfo`, decompressed and read as XML (Unix) |
| `update_signature` | The manifest's signature, OpenSSH's armoured format (`tsubame_update::sshsig`), and the rules checked before the RSA arithmetic |
| `update_statement` | The statement naming the CI key (`tsubame_update::statement`), and the rules that follow it when a manifest is signed by a key not compiled in |
| `wire_frames` | The frame splitter of the pipe between the host and its inference process, with both of its decoders behind it |
| `wire_reply` | The host's decoder for what the inference process sends: the process that runs the model is the least trusted one |
| `wire_request` | The inference process's decoder for what the host sends it |

The `update_` targets are what the [updater](../docs/updater.md) reads from
the network: the addresses before anything is verified, the signature as it
is checked, and the manifest, the statement and the package after (the
readers should not depend on that).

Each target's file says which properties it checks: that nothing panics,
and, for a decoder, that what decodes re-encodes to the same bytes (for a
frame splitter, that the result does not depend on how the stream was cut).

`sandboxed_session` keeps one connection to the sandboxed endpoint across
inputs, as a long-running application would, and checks the rules for
sandboxed clients ([ipc-security.md](../docs/ipc-security.md)). It does a
round trip per request, and the host paces sandboxed requests on purpose, so
it runs only tens of inputs per second. Its seeds are streams of frames in
the protocol's framing.

## Running

Needs a nightly toolchain and `cargo-fuzz`. From the repository root:

```sh
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
```

`fuzz/seeds/<target>` holds a few valid inputs to start from; pass it as a
second corpus directory to use them:

```sh
cargo +nightly fuzz run decode_request fuzz/corpus/decode_request fuzz/seeds/decode_request
```

The `Fuzz` workflow ([ci.md](../docs/ci.md)) runs every target every night,
for a minute on pull requests that touch what the targets read, and on
demand:

```sh
gh workflow run fuzz.yml --ref <branch> -f seconds=600 -f targets="decode_request frames"
```

A crash fails the job after its other targets have run, and the input is
printed in the log, base64-encoded; decode it into a file and pass that to
`cargo fuzz run <target> <file>` to reproduce.

## Adding a target

A new target is `fuzz_targets/<name>.rs`, its `[[bin]]` in `Cargo.toml`, a
few valid inputs in `seeds/<name>/`, and its row in the table above. The
workflow runs every file in `fuzz_targets/`; it has no list of its own. Put
the `[[bin]]` and the row where the name sorts, not at the end, so that two
pull requests adding different targets do not edit the same lines.

This directory is a Cargo workspace of its own, with its own `Cargo.lock`,
so that the fuzzing runtime never becomes a dependency of tsubame itself.
