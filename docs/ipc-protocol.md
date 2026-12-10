# The tsubame IPC protocol, version 1

This is the protocol between a *frontend* (the part of tsubame that lives
inside an application: a TSF text service on Windows, an InputMethodKit
client on macOS) and the *engine host* (`tsubame-host`, one long-running
process per user and login session that owns the dictionary and does the
conversion).

The reference implementation is the `tsubame-ipc` crate: `proto` (messages,
codec, framing), `transport` (the local channel and who may use it) and
`client` (what a frontend calls). Who may connect to whom is a separate
document: [ipc-security.md](ipc-security.md).

Everything here is local to one machine. There is no network form of this
protocol and none is planned.

## Shape

* A connection is a byte stream: a Unix domain socket on macOS and Linux, a
  named pipe in byte mode on Windows.
* Both directions carry *frames*. A frame is one message.
* The frontend sends *requests*. Each request gets exactly one *reply* from
  the host, in order. A frontend sends one request at a time.
* The host may also send *updates* at any time, between replies: better
  candidates for a reading it has already answered. Nobody asks for an
  individual update, and the frontend is free to ignore any of them.
* All state belongs to the connection: the composition, the left context
  and the settings. Two frontends never see each other's state, and a new
  connection starts empty.

## Framing

```
frame = length:u32 body
body  = type:u8 seq:u32 payload
```

* All integers are little-endian.
* `length` is the length of `body` in bytes: at least 5, at most 65536. A
  frame outside these bounds is a protocol violation; the receiver closes
  the connection without reading further. The receiver never allocates more
  than the bound for a frame, whatever the length field says.
* `seq` is chosen by the frontend, any value except 0, and echoed in the
  reply. `seq` 0 marks frames the host sends on its own initiative
  (updates).
* A string is `len:u16` followed by `len` bytes of UTF-8. Every string field
  has its own, smaller limit (below). Invalid UTF-8 is a protocol violation.
* A body must be consumed exactly: trailing bytes are a protocol violation.
  Flag bytes must not have unknown bits set.

Decoding is strict on purpose. A peer that sends something the receiver
does not understand is told so (or disconnected); nothing is guessed.

## Handshake and versions

The first request on a connection must be `HELLO`.

```
HELLO      0x01   magic:"TSBM" min_version:u16 max_version:u16
HELLO_ACK  0x81   version:u16 state:u8
```

The host picks the highest version both sides support and uses it for the
rest of the connection, or answers `ERROR VersionUnsupported` and closes.
`state` is the engine state (below), so that a frontend knows at once
whether conversions will work.

This document describes version 1, the only one so far. A later version
may add message types, settings and error codes; it does not change the
framing or the handshake. A frontend that only knows version 1 keeps
working against a newer host; a newer frontend offers a range and gets the
best version the host has.

If the host does not receive `HELLO` within its handshake timeout (2 s by
default) it closes the connection. Any other frame sent first, of a type
the host knows or not, is answered with `ERROR HandshakeRequired` and the
connection is closed: nothing but `HELLO` can keep a connection open.

## Engine state

```
0 Warming   the host is opening and verifying the dictionary
1 Ready     conversions work
2 Failed    there is no usable dictionary; conversions will not work until
            the host is restarted with one
```

The host accepts connections before the dictionary is loaded. Requests that
need the engine are answered with `ERROR NotReady` while warming and
`ERROR EngineUnavailable` after a failure; the connection stays open.

## Requests

`want` appears in every request that returns candidates:

```
want = candidates:u8 flags:u8
```

`candidates` is how many to return, 0 to 64. Flag bit 0 asks for the
segments of each candidate (how it splits into words); without it the
segment lists are empty, which is all a frontend needs while the user is
just typing.

| Type | Name | Payload | Reply |
|---|---|---|---|
| 0x02 | `STATUS` | none | `STATUS` |
| 0x10 | `INPUT` | `want`, `keys`: string, 1 to 64 bytes, no control characters | `COMPOSITION` |
| 0x11 | `BACKSPACE` | `want` | `COMPOSITION` |
| 0x12 | `SET_READING` | `want`, `reading`: string, up to 4096 bytes | `COMPOSITION` |
| 0x13 | `CANDIDATES` | `want`, `prefix`: string, up to 4096 bytes | `CANDIDATE_LIST` |
| 0x14 | `COMMIT` | `text`: string, up to 16384 bytes | `ACK` |
| 0x15 | `CANCEL` | none | `ACK` |
| 0x16 | `SET_LEFT_CONTEXT` | `text`: string, up to 4096 bytes | `ACK` |
| 0x17 | `CONFIGURE` | `setting`: u8, then the setting's value | `ACK` |

What they do:

* **`INPUT`** appends typed keys to the composition. The host runs the
  romaji composer and converts the resulting reading. This is the request
  sent for a keystroke; several keys may be sent at once (a paste, or keys
  that queued up).
* **`BACKSPACE`** removes the last unit of the composition: a pending key,
  or else the last kana.
* **`SET_READING`** replaces the composition with a reading in kana, for
  frontends that compose kana themselves (kana input, reconversion).
  Keys sent with `INPUT` afterwards are appended after it.
* **`CANDIDATES`** asks again about the current reading, typically for more
  candidates than the keystroke reply carried (the user pressed space) or
  for candidates that start with `prefix`. It does not change the reading.
* **`COMMIT`** says that `text` was inserted into the document. The host
  appends it to its left context and clears the composition. `text` is what
  was actually committed, which need not be a candidate the host offered.
* **`CANCEL`** clears the composition and leaves the left context alone.
* **`SET_LEFT_CONTEXT`** replaces the left context: the text before the
  cursor, used to choose between candidates. A frontend sends it when
  composition starts somewhere new. The host keeps only the tail it uses.
* **`CONFIGURE`** changes a setting of this connection:

  | Setting | Name | Value | Meaning |
  |---|---|---|---|
  | 1 | late updates | `want` | Send updates with up to this many candidates. `candidates` 0 (the default) switches updates off. |
  | 2 | romaji table | string, up to 49152 bytes | Replace the romaji table (tab-separated, the format of `RomajiTable::from_tsv`). Empty restores the built-in table. Clears the composition. A table that does not parse is refused with `InvalidSetting` and the old one stays. |

The composition is limited to 4096 bytes of reading. An `INPUT` that would
exceed it is refused with `LimitExceeded` and changes nothing.

## Replies

```
STATUS          0x82   state:u8 protocol_version:u16 dictionary_entries:u32
                       connections:u16 late_updates_available:u8
                       host_version:string(32)
COMPOSITION     0x90   revision:u32 flags:u8 kana:string pending:string
                       reading:string candidates
CANDIDATE_LIST  0x91   revision:u32 flags:u8 candidates
ACK             0x92   revision:u32
ERROR           0xFF   code:u16

candidates = count:u8 candidate*
candidate  = text:string cost:u32 segment_count:u16 segment*
segment    = reading:string surface:string known:u8
```

* `kana` is the kana produced so far and `pending` the typed keys that do
  not form a kana yet; a frontend shows `kana` followed by `pending` when it
  shows the raw input. `reading` is what was converted (a trailing `n`
  counts as `ん`).
* Candidates are best first. `cost` is the engine's cost as a signed 32-bit
  value, lower is better, comparable only within one list. `known` is 0 for
  a segment the dictionary did not know.
* Flag bit 0 (`truncated`) says that fewer candidates than available were
  sent because the frame would have been too large. At most 64 candidates
  and 1024 segments per candidate are ever sent; strings in replies are at
  most 32768 bytes.

### Revisions

Every reply that describes the composition carries a `revision`: a number
the host assigns, which changes whenever the reading changes (`INPUT`,
`BACKSPACE`, `SET_READING`, `COMMIT`, `CANCEL`, a new romaji table). It
identifies one state of the reading on one connection. Compare revisions
for equality only.

## Updates

```
UPDATE  0xA0   seq = 0
               revision:u32 source:u8 flags:u8 candidates
```

After answering a request, the host may keep working on the same reading
with a slower, better model and send what it finds as an `UPDATE`: a
complete replacement for the candidate list of the reading with that
`revision`.

* `source`: 1 the neural lane, 0x7f the stub used in tests. A frontend does
  not need to care.
* Flag bit 0: truncated, as above. Flag bit 1 (`last`): no more updates
  will follow for this revision.
* Updates are off until the frontend switches them on with `CONFIGURE`.

**The rule for the frontend:** apply an update only if its `revision` is
the revision of the composition currently on screen; otherwise drop it. The
user typing on always changes the revision, so an update that arrives late
is recognisable without clocks or cancellation messages. Since the frontend
knows the current revision only once the reply to its latest request has
arrived, it must also drop updates that arrive while a reading-changing
request is outstanding. The reference clients do both and count what they
dropped.

**The rule for the host:** never send an update for a revision that is no
longer current, as far as it can tell; abandon the work when the reading
changes. This is an optimisation. Correctness rests on the frontend's rule,
because the two can always cross on the wire.

The host gives a frontend a short time (250 ms by default) to accept an
update. A frontend that does not read loses the update, not the host's
attention.

In this version the host has no neural lane yet. The seam is there
(`LateSource` in `tsubame-host`), with a stub source that the tests and
`tsubame-host --stub-late-updates <ms>` use.

## Errors

| Code | Name | Meaning | Connection |
|---|---|---|---|
| 1 | `Unsupported` | Unknown request type or setting | stays open |
| 2 | `InvalidMessage` | The frame could not be decoded | closed |
| 3 | `HandshakeRequired` | Anything before `HELLO`, or a second `HELLO` | closed |
| 4 | `VersionUnsupported` | No protocol version in common | closed |
| 5 | `NotReady` | The engine is still warming up; try again shortly | stays open |
| 6 | `EngineUnavailable` | The host has no usable dictionary | stays open |
| 7 | `LimitExceeded` | The request would exceed a limit of the composition | stays open |
| 8 | `InvalidSetting` | The value of a setting was not acceptable | stays open |
| 9 | `Internal` | The host failed while handling the request | closed |

Unknown codes must be treated as non-fatal errors of the request.

After the handshake, a frame whose type the host does not know, but whose
header is intact, is answered with `Unsupported` under its `seq`, so that
a newer frontend can probe for a feature. Anything else that does not
decode ends the connection: after a framing or decoding error the two
sides no longer agree on where messages start.

When the host closes a connection after an error reply, it first waits a
moment (up to 200 ms) for the frontend to read the reply and close its own
end, and ignores whatever else arrives. Closing at once could discard the
reply before the frontend has seen why it was refused.

## What both sides may rely on

The host, about any frontend:

* never reads more than one maximal frame into memory per connection, and
  never allocates from a length field before checking it against the limit
  for that field;
* closes a connection that does not complete its handshake, or leaves a
  frame half-sent, within a timeout (2 s by default each; sending slowly
  does not extend it);
* gives up on a frontend that does not accept a reply within a timeout
  (2 s by default) and closes that connection; meanwhile the other
  connections are served as usual, updates included;
* serves at most 256 connections; further ones are closed at once without
  a reply;
* survives its own bugs per request: a panic while handling a request is
  answered with `Internal`, that connection is closed, and the others
  continue.

A frontend, about the host. There are two reference clients in
`tsubame-ipc`, and both implement exactly this:

* `client::Client`, with `client::Supervisor`, for a frontend that owns its
  process: a thread reads from the host, and another reconnects;
* `inline::InlineClient`, with `inline::Link`, for a frontend that lives
  inside somebody else's process and must not own threads there (the
  Windows text service): every call runs on the calling thread, pushed
  updates are picked up during a call or when the frontend polls, and a
  host that died while the frontend was idle is noticed by the next call or
  poll.

The rules:

* every call has a deadline (by default 250 ms in the threaded client and
  150 ms in the thread-free one, whose calls are made on an application's
  own thread). When it passes, the call fails and the connection is closed,
  because the state of the composition on the host is no longer known;
* when the host exits or is killed, a call in progress fails at once and so
  does every later call, without waiting for a timeout;
* a reply that does not decode, does not match the request, or carries the
  wrong `seq` ends the connection.

In every one of those cases the frontend's job is to let the key through
unconverted and reconnect without making a keystroke wait for it.
`Supervisor` reconnects on its own thread and can start the host if none
is running; `Link` reconnects when the frontend next calls it, no more
often than a growing pause allows, and asks the frontend to start the host.

## Example

The user types `ne`, `ko`, then the host finds something better, then the
user types on. Bodies only; integers written in decimal.

```
-> HELLO      seq=1  "TSBM" 1 1
<- HELLO_ACK  seq=1  version=1 state=Ready
-> CONFIGURE  seq=2  setting=1 want={candidates=3}
<- ACK        seq=2  revision=0
-> INPUT      seq=3  want={1} keys="n"
<- COMPOSITION seq=3 revision=1 kana="" pending="n" reading="ん" [ん]
-> INPUT      seq=4  want={1} keys="e"
<- COMPOSITION seq=4 revision=2 kana="ね" pending="" reading="ね" [根]
-> INPUT      seq=5  want={1} keys="ko"
<- COMPOSITION seq=5 revision=3 kana="ねこ" pending="" reading="ねこ" [猫]
<- UPDATE     seq=0  revision=3 last [猫, ネコ, 根子]      applied: 3 is current
-> INPUT      seq=6  want={1} keys="g"
<- UPDATE     seq=0  revision=3 ...                        dropped: a request is outstanding
<- COMPOSITION seq=6 revision=4 kana="ねこ" pending="g" ...
```

## What is not in version 1

* Segment-level editing (moving a boundary, converting one segment) is done
  with `CANDIDATES` and a prefix; there is no state machine for the
  candidate window on the host. Frontends own that.
* Learning and user dictionaries: `COMMIT` tells the host what was chosen,
  which is where learning will hook in, but nothing is stored yet.
* Any message a frontend could use to make the host read or write a file,
  or run anything. Settings are values, never paths.
