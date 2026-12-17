# Fuzz targets

libFuzzer targets for everything in tsubame that parses bytes from another
process, from a file someone brings or from the network, and for the engine
host as the least trusted of its clients meets it:

| Target | What it exercises |
|---|---|
| `decode_reply` | The frontend's decoder for replies and updates from the host |
| `decode_request` | The host's decoder for requests from a frontend |
| `frames` | The frame splitter fed a stream in arbitrary pieces, with both decoders behind it |
| `import_file` | Reading a dictionary file exported by another input method (`tsubame_core::user::import`, with macOS's property list in `user::plist`): encodings, formats, limits |
| `sandboxed_session` | A whole engine host, run in-process, fed request sequences through the endpoint for sandboxed applications (Unix) |
| `update_address` | The updater's reading of the addresses GitHub redirects it to (`tsubame_update::url`): only `https` to GitHub's two hosts |
| `update_manifest` | The update manifest and the strict JSON reader under it (`tsubame_update::manifest`, `tsubame_update::json`) |
| `update_signature` | The manifest's signature, OpenSSH's armoured format (`tsubame_update::sshsig`), and the rules checked before the RSA arithmetic |
| `update_statement` | The statement naming the CI key (`tsubame_update::statement`), and the rules that follow it when a manifest is signed by a key not compiled in |
| `wire_frames` | The frame splitter of the pipe between the host and its inference process, with both of its decoders behind it |
| `wire_reply` | The host's decoder for what the inference process sends: the process that runs the model is the least trusted one |
| `wire_request` | The inference process's decoder for what the host sends it |

`decode_request`, `decode_reply` and `frames` are the protocol between
frontends and the engine host (`tsubame_ipc::proto`); `wire_request`,
`wire_reply` and `wire_frames` are the private format between the host and
its inference process (`tsubame_neural::wire`). `import_file` is the user
dictionary import of the command-line tool and the dictionary tool. The
`update_` targets are what the updater (`docs/updater.md`) reads from the
network: the addresses before anything is verified, the signature as it is
checked, and the manifest and the statement after (the readers should not
depend on that).

Each decoder target checks that nothing panics, and that what decodes
re-encodes to the same bytes (or, for `frames`, that the result does not
depend on how the stream was cut).

`sandboxed_session` keeps one connection to the sandboxed endpoint across
inputs, as a long-running application would, and checks the rules for
sandboxed clients (`docs/ipc-security.md`): a forbidden request gets
`NotPermitted` and nothing else, no reply carries the user's data, the
connection is closed only after a fatal error, and after every input the
user's data is unchanged and what the user taught still decides the
conversion. It is much slower than the decoder targets (a round trip per
request, tens of inputs per second), and the host paces sandboxed requests
on purpose. Its seeds are streams of frames in the protocol's framing.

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

The `Fuzz` workflow runs every target for ten minutes every night, on
demand (with a chosen duration and targets: `gh workflow run fuzz.yml --ref
<branch> -f seconds=600 -f targets="decode_request frames"`), and for a
minute on pull requests that touch the code of either format, of the
host, of the dictionary import or of the updater (there, up to four
targets one after the other in a job: [docs/ci.md](../docs/ci.md#runners)).
A crash fails the job, the job's other targets still run, and
the input is printed in the log, base64-encoded; decode it into a file and
pass the file to `cargo fuzz run <target> <file>` to reproduce.

## Adding a target

The `Fuzz` workflow runs every file in `fuzz_targets/`; it has no list of
its own. A new target is `fuzz_targets/<name>.rs`, its `[[bin]]` in
`Cargo.toml`, a few valid inputs in `seeds/<name>/`, and its row in the
table above. Put the `[[bin]]` and the row where the name sorts, not at the
end, so that two pull requests adding different targets do not edit the
same lines.

This directory is a Cargo workspace of its own, with its own `Cargo.lock`,
so that the fuzzing runtime never becomes a dependency of tsubame itself.
