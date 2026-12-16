# Roadmap

The engine's milestones, and where the engine stood at milestone 2. For
what a user of the first beta gets, see the top-level
[README](../README.md); for what is missing against other input methods,
[parity.md](parity.md). (Both sections below were the top-level README
until December 2026.)

## Where the engine stands

As written at milestone 2:

**Status: milestone 2.** The platform-independent engine exists and is
benchmarked. Milestone 1 built the dictionary lane: romaji composition, a
memory-mapped dictionary, and a lattice/Viterbi kana-kanji converter with
N-best, prefix-constrained search and an incremental per-keystroke API; and
the engine host, the process that frontends will talk to, with its IPC
protocol, on Linux, macOS and Windows. Milestone 2 adds the neural lane: a
small local language model, run through llama.cpp, verifies each draft and
corrects it through constraints on the lattice. It also adds what makes an
input method the user's own: a user dictionary (with import from Microsoft
IME, Google Japanese Input and Mozc), learning from what the user commits, and editing
a conversion phrase by phrase. The engine host runs the neural lane too:
the model lives in a separate process with reduced rights, and its results
are pushed to frontends that ask for them. A first Windows frontend exists
as a test build ([`docs/windows-testing.md`](windows-testing.md)); it
has not been used by a person yet. A macOS input method is in progress
([`docs/macos-frontend.md`](macos-frontend.md)): it types, converts and
commits on a CI runner, and no person has used it either. What you can run
everywhere is the command-line tool, the engine host and the benchmarks.

## Milestones

* **M1:** core engine, dictionary, benchmarks, CI; the engine host process
  and its IPC protocol.
* **M2 (this milestone):** neural verification lane: local inference through
  llama.cpp, the verify → constrain → re-search loop, reuse of the model's
  cache between keystrokes, results tagged for the frontends to patch the
  displayed draft. Also: the user dictionary with import, learning from
  commits, phrase editing, secure input in the protocol; the lane inside
  the engine host, with the model in a process of its own; the display
  policy of live conversion, measured and run by the engine host
  (protocol version 7), shown by the Windows frontend;
  reconversion of committed text (reverse lookup, protocol version 4, the
  Windows frontend).
* **M3:** macOS frontend (Swift + InputMethodKit).
* **M4:** Windows frontend (a Rust TSF DLL talking to the engine host).
  A first version exists and passes an automated end-to-end test on CI; it
  has been installed and typed with by one person on one machine so far.
  Sandboxed (AppContainer and
  low-integrity) applications are served too, tested by automation in a
  sandbox of its own and not yet in real Store applications
  ([`docs/windows-frontend.md`](windows-frontend.md#sandboxed-applications)).
* **Later:** learning that knows its
  context, the language model in sandboxed applications on Windows (its
  inference process runs in an AppContainer now; what else that needs is
  in [`docs/ipc-security.md`](ipc-security.md#no-other-process-yet)),
  and training tsubame's own model.

The roadmap above was written from the engine outward.
[`docs/parity.md`](parity.md) looks from the other side: what somebody
switching from Microsoft IME or Google Japanese Input would miss, and a
ranked list of what to build next.
