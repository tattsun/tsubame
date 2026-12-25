# tsubame-neural

The neural verification lane of [tsubame](../../README.md): a small local
language model reads the dictionary lane's draft and corrects it through
prefix constraints on the lattice. The crate documentation (`cargo doc -p
tsubame-neural --open`) describes the loop and the API.

This crate is Rust only, with no model runtime in it. Its parts:

| Part | What it is |
| --- | --- |
| `verify`, `admit`, `prompt` | The verification loop: ask the model where it disagrees with a draft, constrain the lattice, search again; admit a word the lattice lacks after deriving its reading. Works on anything that is a `Lattice` (a `Session` of the core is one). |
| `scorer` | `Scorer`: the two questions the loop asks a model. `OracleScorer` is a stand-in with known preferences, for tests. |
| `lane` | A worker thread around a verifier, for a program that verifies in its own process (the command-line tool). |
| `wire`, `remote`, `serve` | The same two questions over a pipe: the messages, `RemoteScorer` (the asking side, with deadlines, interruption and a verdict on a process that misbehaves) and the serving loop. The engine host uses the first; the inference program is the second. |
| `model`, `sha256` | The pinned models ([`models.lock`](models.lock)) and the check that a file is one of them. |

The model itself runs through llama.cpp, in
[`tsubame-infer`](../tsubame-infer/README.md): a separate program, so that
the engine host, which sees every keystroke, never has that code in its
process. How the host uses the two is in
[`tsubame-host`'s `neural` module](../tsubame-host/src/neural.rs) and, for
what a frontend sees, in [the protocol](../../docs/ipc-protocol.md#updates);
why they are two processes, and what the second one is allowed, in
[ipc-security.md](../../docs/ipc-security.md#the-inference-process).

## Models

[`models.lock`](models.lock) lists the models tsubame knows: name, prompt
format, size, SHA-256, and the URL of one file at an immutable upstream
revision. `scripts/fetch-model.sh` downloads one and checks it. The engine
hashes the file again on every load, through the same open file handle the
runtime then reads from, so that another file cannot take its place after the
check, and refuses a file that is not the one named.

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
cargo test -p tsubame-neural     # the loop, the wire and the remote scorer, with a stand-in model
```

The tests with the real model are in `tsubame-infer`. The messages between
the host and the inference process are fuzzed (`fuzz/`, targets `wire_*`).
