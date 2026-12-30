# The tsubame IPC protocol, versions 1 to 13

This is the protocol between a *frontend* (the part of tsubame that types:
the TSF text service inside each application on Windows, the InputMethodKit
input method on macOS) and the *engine host* (`tsubame-host`, one
long-running process per user and login session that owns the dictionary and
does the conversion). The settings program and the command-line tool speak
it too.

The reference implementation is the `tsubame-ipc` crate: `proto` (messages,
codec, framing), `transport` (the local channel and who may use it), and
`client` and `inline` (the two clients). Who may connect to whom, and why,
is in [ipc-security.md](ipc-security.md).

Everything here is local to one machine. The protocol has no network form.

## Shape

* A connection is a byte stream: a named pipe in byte mode on Windows, a
  Unix domain socket on Linux and macOS. On macOS tsubame's own programs get
  their end of the socket from the host's Mach service
  ([ipc-security.md](ipc-security.md#unix-macos-and-linux)).
* Both directions carry *frames*. A frame is one message.
* The frontend sends *requests*, one at a time. Each request gets exactly
  one *reply*, in order.
* The host may also *push* messages between replies: better candidates
  (`UPDATE`) or a new display (`DISPLAY`) for a reading it has already
  answered. The frontend may ignore any of them.
* The composition, the left context and the settings made with `CONFIGURE`
  belong to the connection. Two frontends never see each other's, and a new
  connection starts empty.
* The user dictionary, what commits taught, the input history and the
  user's settings belong to the user: a change made through one connection
  holds on every connection. A *sandboxed* connection uses this data and
  changes none of it ([Sandboxed connections](#sandboxed-connections)).

## Framing

```
frame = length:u32 body
body  = type:u8 seq:u32 payload
```

* All integers are little-endian.
* `length` is the length of `body` in bytes: at least 5, at most 65536. The
  receiver checks it before it reads the body, so it never holds more than
  one frame of the largest size for a connection.
* `type` below 0x80 is a request, from 0x80 on a message of the host. 0x28
  is unassigned; 0x60 and 0x7e stay unassigned, because tests use them as
  types that nobody has.
* `seq` is chosen by the frontend, any value except 0, and echoed in the
  reply. `seq` 0 marks what the host sends without being asked: pushes, and
  the error for a frame that it could not decode.
* `string` is `len:u16` followed by `len` bytes of UTF-8. `string(N)` holds
  at most N bytes. *Printable ASCII* is 0x20 to 0x7e.

Decoding is strict, so that both sides always agree on what was said. A
message does not decode if

* a string or list is longer than its limit, or not valid UTF-8;
* a flag byte has a bit set that this document does not define;
* a field holds a value that this document does not define;
* bytes are missing, or left over after the last field.

Four things are open instead, and an unknown value is kept, not refused: the
error code, the `source` of an update or a suggestion, the bits of
`STATUS_PROTECTIONS`, and the bits of `restrictions` in `NEURAL_STATUS`.

The host answers a frame that does not decode, or whose length is out of
bounds, with `ERROR InvalidMessage` and closes the connection. A frontend
that gets such a frame closes the connection too. The one exception is a
request whose type, or whose `CONFIGURE` setting, the host does not know: it
is answered with `ERROR Unsupported` under its `seq`, and the connection
stays open, so that a newer frontend can probe for a feature.

## Handshake and versions

The first request on a connection must be `HELLO`.

```
HELLO      0x01   magic:"TSBM" min_version:u16 max_version:u16
HELLO_ACK  0x81   version:u16 state:u8
```

`magic` is the four bytes themselves, without a length. `min_version` may
not be above `max_version`. The host picks the highest version both sides
support and uses it for the rest of the connection, or answers
`ERROR VersionUnsupported` and closes. `state` is the
[engine state](#engine-state), so that a frontend knows at once whether
conversions will work.

If the host does not receive `HELLO` within its handshake timeout it closes
the connection. Any other message sent first, of a type the host knows or
not, is answered with `ERROR HandshakeRequired` and the connection is
closed. So is a second `HELLO`.

A later version may add message types, settings, flags and error codes. It
never changes the framing, the handshake, a number, or the shape or meaning
of an existing message. Decoders refuse unknown flags and extra bytes, so
what is added to an existing reply is sent only on a connection that agreed
on the version that has it.

A request that is newer than the agreed version is answered with
`ERROR Unsupported`, whichever side is the older one, and the connection
stays open. This is what each version has, and what is missing without it:

| Version | Adds | On an older connection |
|---|---|---|
| 1 | The handshake, typing and converting, `COMMIT`, the left context, `CONFIGURE` settings 1 and 2, `UPDATE` | |
| 2 | The user dictionary, learning on and off, `UNDO_COMMIT`, phrases, secure input (`CONFIGURE` setting 3) | The frontend cannot say that it is in secure input: it must not send what may not be kept |
| 3 | `NEURAL_STATUS` | |
| 4 | `RECONVERT` | No reconversion |
| 5 | The user's settings: `GET_SETTING`, `SET_SETTING` | The frontend uses the defaults |
| 6 | Suggestions: `CONFIGURE` setting 8, `SUGGESTED`, the input history | No suggestions |
| 7 | [Live conversion](#live-conversion-7) | The text stays kana until it is converted |
| 8 | `PHRASE_PAGE` | `PHRASE_CANDIDATES`: a phrase's list ends at 64 |
| 9 | Lists of what was learned and committed: `LIST_LESSONS`, `FORGET_LESSON`, `LIST_HISTORY` | The settings program shows the counts only |
| 10 | The flag `unsure` of a `DISPLAY` piece, and the model's alternative first in that phrase's list | The host leaves both out |
| 11 | The flag `model_changed` of a `DISPLAY` piece | The host leaves it out |
| 12 | `COMMIT_CHOSEN` | The frontend sends `COMMIT`; no lesson is then held against the model |
| 13 | `STATUS_PROTECTIONS` | `STATUS`: the host's protections are not known |

In the rest of this document a number in brackets, as in `RECONVERT` (4), is
the version that brought a thing.

## Engine state

```
0 Warming   the host is opening and verifying the dictionary
1 Ready     conversions work
2 Failed    there is no usable dictionary; conversions will not work until
            the host is restarted with one
```

The host accepts connections before the dictionary is loaded. Requests that
need the engine or the user's data are answered with `ERROR NotReady` while
warming and `ERROR EngineUnavailable` after a failure; the connection stays
open. After a failure `USER_DATA`, `SUGGESTION_STATUS`, `GET_SETTING` and
`LIVE_STATUS` are still answered, as by a host that keeps no user data.

## Requests

`want` appears in every request that returns candidates, and `fixed` in
those about phrases:

```
want   = candidates:u8 flags:u8
fixed  = count:u16 phrase*          at most 1024
phrase = chars:u16 flags:u8 [text:string(32768)]
entry  = reading:string(300) word:string(300) pos:string(64) comment:string(300)
```

* `candidates` is how many to return, 0 to 64. Flag bit 0 asks for the
  segments of each candidate (how it splits into words); without it the
  segment lists are empty, which is all a frontend needs while the user is
  typing.
* `chars` is the length of a phrase in characters of the reading, at least
  1. Flag bit 0 says that `text` follows: the phrase must be spelled exactly
  so. Without it the host chooses. Only the leading phrases can have a text.
* `entry` is a word of the user dictionary. `reading` and `word` are not
  empty, and no field contains a control character. `pos` is one of the
  names of parts of speech in [user-data.md](user-data.md); empty means a
  noun.

| Type | Name | Since | Payload | Reply |
|---|---|---|---|---|
| 0x02 | `STATUS` | 1 | none | `STATUS`, or `STATUS_PROTECTIONS` (13) |
| 0x10 | `INPUT` | 1 | `want`; `keys`: string, 1 to 64 bytes, no control characters | `COMPOSITION`, or `SUGGESTED` (6) |
| 0x11 | `BACKSPACE` | 1 | `want` | as `INPUT` |
| 0x12 | `SET_READING` | 1 | `want`; `reading`: string, up to 4096 bytes | as `INPUT` |
| 0x13 | `CANDIDATES` | 1 | `want`; `prefix`: string, up to 4096 bytes | `CANDIDATE_LIST` |
| 0x14 | `COMMIT` | 1 | `text`: string, up to 16384 bytes | `ACK` |
| 0x15 | `CANCEL` | 1 | none | `ACK` |
| 0x16 | `SET_LEFT_CONTEXT` | 1 | `text`: string, up to 4096 bytes | `ACK` |
| 0x17 | `CONFIGURE` | 1 | `setting`: u8, then its value ([below](#settings-of-the-connection)) | `ACK` |
| 0x18 | `UNDO_COMMIT` | 2 | none | `ACK` |
| 0x19 | `PHRASES` | 2 | `fixed` | `PHRASE_LIST` |
| 0x1a | `PHRASE_CANDIDATES` | 2 | `count`: u8, 0 to 64; `fixed` | `TEXT_LIST` |
| 0x1b | `PHRASE_PAGE` | 8 | `start`: u16, 0 to 1023; `count`: u8, 1 to 64; `fixed` | `TEXT_PAGE` |
| 0x1c | `COMMIT_CHOSEN` | 12 | `how`: u8, 1 or 2; `text`: string, up to 16384 bytes | `ACK` |
| 0x20 | `USER_DATA` | 2 | none | `USER_DATA_STATUS` |
| 0x21 | `SET_LEARNING` | 2 | `on`: u8, 0 or 1 | `ACK` |
| 0x22 | `CLEAR_LEARNING` | 2 | none | `ACK` |
| 0x23 | `ADD_ENTRY` | 2 | `entry` | `COUNT` |
| 0x24 | `REMOVE_ENTRY` | 2 | `reading`, `word`: strings, up to 300 bytes each | `COUNT` |
| 0x25 | `LIST_ENTRIES` | 2 | `start`: u32 | `ENTRY_LIST` |
| 0x26 | `NEURAL_STATUS` | 3 | none | `NEURAL_STATUS` |
| 0x27 | `LIVE_STATUS` | 7 | none | `LIVE_STATUS` |
| 0x29 | `EDIT` | 7 | `op`: u8, then the operation's fields | `DISPLAY` |
| 0x2a | `DECIDE` | 7 | `fixed`, every phrase with its text | `DISPLAY` |
| 0x2b | `CONVERTING` | 7 | `on`: u8, 0 or 1 | `DISPLAY` |
| 0x2c | `LIST_LESSONS` | 9 | `kind`: u8, 1 spellings or 2 words; `start`: u32; `count`: u16, 0 to 1024; `search`: string, up to 256 bytes, no control characters | `LESSON_PAGE` |
| 0x2d | `FORGET_LESSON` | 9 | `reading`, `surface`: strings, 1 to 256 bytes each, no control characters | `COUNT` |
| 0x2e | `LIST_HISTORY` | 9 | `start`: u32; `count`: u16, 0 to 1024; `search` as above | `HISTORY_PAGE` |
| 0x30 | `RECONVERT` | 4 | `start`: u16; `end`: u16; `text`: string, 1 to 4096 bytes and at most 2048 characters, no control characters | `RECONVERSION` |
| 0x40 | `GET_SETTING` | 5 | `name`: printable ASCII, up to 64 bytes | `SETTING` |
| 0x41 | `SET_SETTING` | 5 | `name` as above; `value`: string, up to 49152 bytes | `ACK` |
| 0x70 | `FORGET_SUGGESTION` | 6 | `reading`, `text`: strings, 1 to 1024 bytes each | `COUNT` |
| 0x71 | `SUGGESTION_STATUS` | 6 | none | `SUGGESTION_STATUS` |
| 0x72 | `CLEAR_HISTORY` | 6 | none | `ACK` |

Fields are in the order given. Every request may be answered with `ERROR`
instead.

### Typing

* **`INPUT`** appends typed keys to the composition. The host runs the
  romaji composer and converts the resulting reading. This is the request
  sent for a keystroke; several keys may be sent at once.
  * Kana that the romaji table has no rule for pass through as they are:
    this is how a frontend with kana input sends them. A voiced or
    semi-voiced sound mark (`゛` `゜`, or their half-width forms) right
    after a kana that takes it, with no keys pending, joins it (`か` `゛` →
    `が`), whatever the table says.
  * Letters, digits and `-` `,` `.` `[` `]` `/` `~` are sent as they are.
    Every other ASCII symbol is sent full-width, with `\` as `￥`, `'` as
    `’` and `"` as `”` (`input_symbol` in `proto`). The host reads its own
    table and the user's `romaji.table`, which are written with the keys as
    pressed, through the same rule: a rule for `t'i` is one for `t’i`.
  * A connection that has not set a table of its own takes a new user table
    at its next `INPUT` or `EDIT` with nothing composed, never within a word.
* **`BACKSPACE`** removes the last unit of the composition: a pending key,
  or else the last kana.
* **`SET_READING`** replaces the composition with a reading in kana, for
  frontends that compose kana themselves. Keys sent with `INPUT` afterwards
  are appended after it.
* **`CANDIDATES`** asks again about the current reading, typically for more
  candidates than the keystroke's reply carried, or for candidates that
  start with `prefix`. It does not change the reading.
* **`SET_LEFT_CONTEXT`** replaces the left context: the text before the
  cursor, used to choose between candidates. A frontend sends it when a
  composition starts somewhere new.
* **`CANCEL`** clears the composition and leaves the left context alone. If
  the composition is a reconversion (4) whose reading has not changed, the
  text it was made from is back in the document, and the host appends it to
  the left context, unless secure input or private mode is on or was when
  the reconversion was made. Nothing is learned.

The composition is limited to 4096 bytes. An `INPUT` that would exceed it is
refused with `LimitExceeded` and changes nothing. Only the first 1000
characters of a reading are converted; the rest stays as it was typed.

### Committing

* **`COMMIT`** says that `text` was inserted into the document for the
  current reading. The host appends it to its left context and clears the
  composition. `text` is what was actually committed; it need not be a
  candidate the host offered.
  * A host that keeps user data *learns* from it: if `text` is a conversion
    of the reading other than the one the host put first, it is preferred
    from now on ([learning.md](learning.md)). Nothing is learned if learning
    is off, the connection is in secure input, private mode is on, or `text`
    is not a conversion of the reading.
  * In a live composition (7), a `text` that is the display teaches nothing
    ([learning.md](learning.md#with-the-neural-lane)). The display includes
    its pending keys, at the caret, a lone `n` as `ん`: a frontend can commit
    what it shows without settling them first.
  * If `text` is what the language model wrote, lessons that would have
    written it differently are dropped, except those the user chose more
    than once.
  * The host remembers the word class the commit ended in, so that the next
    conversion continues the sentence, for as long as the left context ends
    with what was committed.
  * If the composition is a reconversion (4) whose reading has not changed,
    only the stretches the user changed teach, each as if it had been typed
    and corrected on its own. The text that was in the document teaches
    nothing.
* **`COMMIT_CHOSEN`** is a `COMMIT` of a text the user chose. `how` is
  1 if it came from the candidates, a phrase's list included, and 2 if a
  phrase or the whole reading was written out with a conversion key (F6 to
  F10) or with the same form from the end of the candidate list
  ([candidate-list.md](candidate-list.md)). The host treats both alike. A
  frontend sends it when some phrase of the text is not the one the host put
  first; a text accepted as converted or as displayed is a `COMMIT`. The
  host does all it does for `COMMIT` and also counts the choice, which is
  what lets a lesson hold against the language model
  ([learning.md](learning.md)).
* **`UNDO_COMMIT`** takes the last commit of this connection back, once.
  A frontend sends it when the user deletes what they have just committed.
  What the commit taught is unlearned, whatever was typed since. The left
  context is put back unless something has set it to another text in
  between. With nothing to take back, the request does nothing.

### Phrases

A phrase (文節) is a content word with the particles and endings that belong
to it.

* **`PHRASES`** splits the current reading into phrases with their
  conversion. `fixed` pins phrases from the left; the rest is converted
  again under those boundaries. An empty `fixed` asks for the host's own
  split. To move the first boundary, a frontend sends one phrase with the
  new `chars`; to choose a candidate for a phrase, it sends that phrase with
  `text`. The texts of the phrases in order are the conversion to show and
  to commit.
* **`PHRASE_CANDIDATES`** lists what else the *last* phrase of `fixed`
  could be: up to `count` spellings, best first, the reading in hiragana and
  in katakana among them if `count` leaves room. The phrases before it are
  context; the last one's own text does not matter. The list is empty if
  `fixed` is empty or the reading cannot be split so. In a live composition
  on a version 10 connection, for a phrase displayed with an `unsure` piece,
  the phrase as the model would have written it comes first.
* **`PHRASE_PAGE`** is the same list in pages: up to `count` texts from
  index `start`. The first page is what `PHRASE_CANDIDATES` gives for
  `count`; the pages after it hold the rest of the phrase's list in its
  order, each text once. The list ends after 1024 texts or 128 KiB of text.
  A frontend asks for `start` 0 when its window opens, and then for `start`
  equal to the number of texts it has received.

  The host keeps one such list per connection: the one of the latest first
  page, until the revision changes. A page with `start` above 0 continues it
  if the revision and `fixed` are those it was made for. Otherwise (another
  phrase's list was asked for in between, or the host was restarted) the
  reply is the first page of a new list, with `start` 0. The frontend then
  adds what it does not have yet after what it shows, and asks on.

  What was sent never changes under the frontend. The rest of the list is
  made when the second page is asked for, and leaves out what the first page
  had, so a lesson learned in between moves nothing that is on screen.

### Reconversion

**`RECONVERT`** makes text that is already in the document the
composition again (再変換, [reconversion.md](reconversion.md)), in place of
whatever was being composed. `text` is a stretch of one line of the document
and `start..end` a range of its characters (`start` ≤ `end` ≤ the number of
characters).

* A non-empty range is a selection and is taken as it is.
* An empty range is a caret. The host takes the phrase there, found by
  reading up to 32 characters on each side: the phrase that contains the
  caret; at a boundary, the one before it, unless that one has no letter or
  digit of any script (kana and kanji are letters) and the one after has; at
  the start of the text, the one after.

The text before what was taken becomes the left context; in secure input and
private mode the left context is emptied instead. The host reads the text
back to its reading, makes that the composition, and answers with the text
in phrases, each written exactly as in `text`. From then on the composition
is like any other: `PHRASES`, `PHRASE_CANDIDATES`, `CANDIDATES` and
`SET_READING` work on it, and a commit or `CANCEL` ends it. A frontend shows
the phrases as the conversion, which looks exactly like the document until
the user changes something.

### The user's data

* **`USER_DATA`** asks what the host keeps for the user, as counts.
* **`SET_LEARNING`** switches learning on or off for the user, not just
  for this connection. Off means that nothing is learned *and* that nothing
  learned is applied; what was learned is kept, and comes back with on. The
  switch survives a restart of the host.
* **`CLEAR_LEARNING`** forgets everything that was learned and the input
  history, in memory and on disk.
* **`ADD_ENTRY`** adds a word to the user dictionary. The reply counts
  the entries added: 1, or 0 if the dictionary already had the same reading,
  word and part of speech; the comment is then replaced. An entry whose
  reading or word is empty once surrounding white space is removed, or whose
  reading then starts with `#` or `!` (a comment in the dictionary's file),
  is refused with `InvalidSetting`.
* **`REMOVE_ENTRY`** removes the entries with this reading and word,
  whatever their part of speech. The reply counts them.
* **`LIST_ENTRIES`** returns the entries from index `start` on, as many as
  fit in a frame, at most 1024. A client asks on from `start` plus the
  number it received, until that reaches `total`.
* **`LIST_LESSONS`** returns a page of what was learned: with `kind` 1 the
  spellings the user chose or corrected away from, with 2 the words learned
  from commits that are in no dictionary. Lessons that have faded are not
  listed; whether learning is on does not matter. The most recently used
  comes first, then the order is by reading and spelling. A non-empty
  `search`, without surrounding white space, keeps the pairs whose reading
  contains it (katakana counts as hiragana) or whose spelling contains it,
  without regard to case. The page holds as many of the `count` pairs from
  `start` as fit in a frame. `count` 0 asks for `total` alone.
* **`FORGET_LESSON`** forgets one pair of what was learned, a spelling or a
  word, from the next request of every connection on. The host saves the
  learning file at once. The reply counts the pairs forgotten, 0 or 1. The
  other lessons of the reading stay, and so does the set-aside copy of a
  damaged learning file ([user-data.md](user-data.md#damaged-files)).
* **`LIST_HISTORY`** returns a page of the input history in the same
  way: (reading, text) pairs, with the same order and `search`.
* **`FORGET_SUGGESTION`** takes one (reading, text) pair off the
  suggestions: out of the input history, and, if the system dictionary or the
  user dictionary would suggest it, onto the list of what they no longer
  suggest (the setting `suggest.hidden`). Conversions are not affected. The
  reply counts 1 if the pair was suggested or is on that list already, and 0
  if nothing suggests it. Hosts up to 0.5.5 only remove it from the history,
  and answer 0 for a word of the dictionaries: a frontend then leaves the
  entry in its list. On a connection in secure input, or in private mode,
  nothing is put on the list.
* **`SUGGESTION_STATUS`** asks whether the host keeps an input history
  and how many pairs it holds.
* **`CLEAR_HISTORY`** forgets the whole input history, in memory and on
  disk, and empties the list `suggest.hidden`. So does `CLEAR_LEARNING`.

The lists are for the page of the settings program where the user reads and
forgets what was learned
([user-data.md](user-data.md#seeing-what-was-learned)). Only an ordinary
connection gets them, from a process that could read the user's files
anyway. A host that keeps no user data answers `USER_DATA` and
`SUGGESTION_STATUS` with `available` or `stored` off, and the other requests
of this section with `UserDataUnavailable`.

### The user's settings

**`GET_SETTING`** reads one of the user's settings. **`SET_SETTING`**
changes it for every connection of the host and keeps it with the user's
data; an empty value puts it back to its default. The names, values and
defaults are in [user-data.md](user-data.md#settings), and in the code in
`settings::ALL` of `tsubame-ipc`.

* A name the host does not know is refused with `Unsupported`. A value the
  setting does not take, a `romaji.table` that cannot be typed with and a
  `live.policy` that does not parse are refused with `InvalidSetting`, and
  the setting is unchanged.
* `private` (private mode) lasts until the user signs out on Windows, and
  elsewhere is `off` whenever the host starts
  ([user-data.md](user-data.md#private-mode)). While it is `on`, every
  ordinary connection is served as if it had [secure input](#secure-input)
  on, from its next request, the left context included. It changes nothing
  for a sandboxed connection, which teaches nothing in any case. A host that
  starts on Windows serves in the same way until it has read whether it is
  on; until then, as until its dictionary is loaded, `GET_SETTING` is
  answered with `NotReady`.
* `private.ended` says how private mode ended without being switched off:
  `no` (it did not), `signed-out`, or `lost`, when it could not go on although
  the user is still signed in; with `-noted` once a list has said so. Older
  hosts refuse the name with `Unsupported`. A host finds `signed-out` by
  itself. A frontend sets it:
  * to `lost`, when the host before had private mode on and this one has it
    off. The host takes that only if it has no record of private mode in this
    sign-in; otherwise it knows better (the user switched it off somewhere
    else), and nothing changes;
  * to the same word with `-noted`, when it has shown the note under a list;
  * to `no`, when the user has seen it where it is shown until then.

  Nothing else changes it, so that several frontends may do this at a time.
  A value that would is taken without effect. Switching private mode on or
  off sets it to `no`.
* `suggest.hidden` is the list of what the dictionaries no longer suggest: a
  reading, a tab, a text and a line end for each pair, the last taken off
  first, 48 KB at most. `SET_SETTING` can only make it shorter: pairs of the
  list that the value lacks are suggested again, and pairs that are only in
  the value are ignored. A program that puts one back reads the list, leaves
  the pair out and sends the rest at once. The empty value puts everything
  back. The generation does not change with it. Hosts up to 0.5.5 refuse the
  name with `Unsupported`.
* A host that keeps no user data answers `GET_SETTING` with the default
  (`off` for `live`) and generation 0, and refuses `SET_SETTING` with
  `UserDataUnavailable`.
* Nothing is pushed when a setting changes. A frontend reads the settings
  again from time to time and compares the generation in the reply.

### Settings of the connection

**`CONFIGURE`** changes a setting of this connection:

| Setting | Name | Value | Meaning |
|---|---|---|---|
| 1 | late updates | `want` | Push updates with up to this many candidates. `candidates` 0 (the default) switches updates off. |
| 2 | romaji table | string, up to 49152 bytes | Replace the romaji table of this connection. One rule per line, `input<TAB>output[<TAB>pending]`, used as given; empty lines and lines that start with `#` are skipped. An empty string restores the table the host types with: the user's (`romaji.table`), else the built-in one. Clears the composition. A line without a tab, an empty input, an input longer than 16 characters or a `pending` not shorter than its input is refused with `InvalidSetting`, and the old table stays. |
| 3 | secure input (2) | u8, 0 or 1 | See [Secure input](#secure-input). 0 is the default. |
| 4 to 7 | | | Not used. |
| 8 | suggestions (6) | u8, 0 to 16 | How many suggestions this connection can show. 0 (the default) means none. The user's `suggest.count` decides how many come, up to this number. None come in secure input or private mode, before the first kana (or fewer than `suggest.min-chars`), or while `suggest.show` is `off`. |

### Secure input

The frontend is the only party that knows where the user is typing, so it is
the frontend that says so. It switches secure input on *before* the first
key in a place whose text must not be kept (a password field or, on Windows,
a private window), and off when it leaves.

While it is on, nothing the connection sends is learned, recorded or written
to disk:

* commits teach nothing and cannot be taken back;
* a commit empties the left context instead of adding to it, and the host
  remembers no word class;
* a reconversion empties the left context too, and cancelling it adds
  nothing, even if secure input is off by then;
* nothing is suggested, and nothing is given to the language model: no
  update is sent, and a live composition is displayed from the dictionary.

Conversions still use the user dictionary and what was learned before.

### Live conversion (7)

In live conversion the host runs the display policy
([live-conversion.md](live-conversion.md)) and tells the frontend what to
show, in the reply to every key and, between keys, in pushed `DISPLAY`
messages. The host keeps the whole reading and the caret in it; the frontend
sends what the user did, not a new reading.

Whether live conversion is on and what it does are the user's settings:
`live`, `live.preset`, `live.policy`, `live.unsure` and `live.enter`
([user-data.md](user-data.md#settings)). The host reads them when a
composition starts, so a change applies from the next composition. It does
not act on `live.enter`, which says what the frontend does on Enter while
part of the text is still kana.

* **`LIVE_STATUS`** asks what the next composition will get.
* **`EDIT`** changes the composition at the caret and returns what to
  display:

  ```
  op 1 INSERT       keys:string          1 to 64 bytes, as for INPUT
  op 2 BACKSPACE                         deletes the last pending key, or else the kana before the caret
  op 3 DELETE                            deletes the kana after the caret
  op 4 CARET        to:u16               the caret to this character of the reading (past the end: the end)
  op 5 SET_READING  caret:u16 reading:string   up to 4096 bytes; replaces the reading
  op 6 FLUSH                             the user wants the conversion now
  ```

  Keys are composed at the caret. `DELETE` and `CARET` settle pending keys
  first: a trailing `n` becomes `ん`, and what makes no kana stays in the
  reading as typed. `FLUSH`, and a pause, convert a trailing `n` as `ん` but
  leave it open: the next `INSERT` may still make `な` of it, and `BACKSPACE`
  deletes it. An edit that would make the composition longer than 4096
  bytes is refused with `LimitExceeded` and changes nothing. With live
  conversion off, `EDIT` works the same and the display is the reading as
  typed, in one piece.
* **`DECIDE`** says that the user decided how the start of the composition
  is written: the phrases in `fixed`, from the first character, each with
  its text. From then on nothing automatic changes that text: not the
  dictionary, not the model, not a timer. Only another `DECIDE`, or the user
  deleting into it, does. A frontend sends it when the user chose a
  candidate or moved a phrase boundary, with the phrases up to and including
  the last one the user touched.
* **`CONVERTING`** says that the user opened (1) or closed (0) the candidate
  list. While it is open the display is the user's: results that arrive are
  set aside, and timers do nothing. `PHRASES` without `fixed` in a live
  composition splits the reading as it is displayed, so that opening the
  candidates does not change what the user sees.

**Mixing.** A connection may use these requests and the others in turn, but
a frontend should choose one way per composition. `INPUT`, `BACKSPACE` and
`SET_READING` end live conversion for the composition: the caret goes to the
end, and replies are `COMPOSITION`s from then on.

**Reconversion.** `RECONVERT` gives up a live composition like any other,
and what it makes is not live. A frontend commits or cancels it before it
sends `EDIT` again.

**Commit.** The frontend commits as elsewhere. A `COMMIT` of what the display
showed teaches nothing: the user accepted it, which says nothing against the
spellings it passed over. The host compares the texts without regard to the
width of digits, which frontends show full-width.

## Replies

```
STATUS             0x82  state:u8 protocol_version:u16 dictionary_entries:u32
                         connections:u16 late_updates_available:u8
                         host_version:string(32)
STATUS_PROTECTIONS 0x83  the body of STATUS, then wanted:u16 held:u16          (13)
                         privileges:u8
COMPOSITION        0x90  revision:u32 flags:u8 kana:string pending:string
                         reading:string candidates
CANDIDATE_LIST     0x91  revision:u32 flags:u8 candidates
ACK                0x92  revision:u32
PHRASE_LIST        0x93  revision:u32 flags:u8 count:u16                       (2)
                         (reading:string text:string)*
TEXT_LIST          0x94  revision:u32 flags:u8 count:u8 text:string*           (2)
COUNT              0x95  count:u32                                             (2)
ENTRY_LIST         0x96  total:u32 start:u32 count:u16 entry*                  (2)
USER_DATA_STATUS   0x97  flags:u8 entries:u32 lessons:u32                      (2)
NEURAL_STATUS      0x98  state:u8 restrictions:u16 threads:u16 worker_pid:u32  (3)
                         starts:u32 faults:u32 timeouts:u32 verified:u32
                         changed:u32 abandoned:u32 budget_millis:u32
                         start_millis:u32 hash_millis:u32 load_millis:u32
                         warm_micros:u32 last_micros:u32 longest_micros:u32
                         cancel_micros:u32 model:string(64) runtime:string(255)
LIVE_STATUS        0x99  flags:u8 policy:string(512) patience_millis:u32       (7)
                         pause_millis:u32 answers:u16 gaps:u16
DISPLAY            0x9A  revision:u32 flags:u8 caret:u16 reading:string(4096)  (7)
                         pending:string count:u16 piece* suggestions
TEXT_PAGE          0x9B  revision:u32 flags:u8 start:u16 count:u8 text:string* (8)
LESSON_PAGE        0x9C  generation:u32 total:u32 start:u32 count:u16          (9)
                         (reading:string(256) surface:string(256) weight:i32)*
HISTORY_PAGE       0x9D  generation:u32 total:u32 start:u32 count:u16          (9)
                         (reading:string(256) text:string(256))*
UPDATE             0xA0  revision:u32 source:u8 flags:u8 candidates
RECONVERSION       0xB0  revision:u32 flags:u8 start:u16 end:u16 count:u16     (4)
                         (reading:string text:string)*
SETTING            0xC0  generation:u32 flags:u8 value:string(49152)           (5)
SUGGESTED          0xF0  the body of COMPOSITION, then suggestions             (6)
SUGGESTION_STATUS  0xF1  flags:u8 history:u32                                  (6)
ERROR              0xFF  code:u16

candidates  = count:u8 candidate*                                 at most 64
candidate   = text:string cost:i32 segment_count:u16 segment*     at most 1024 segments
segment     = reading:string surface:string known:u8
piece       = chars:u16 state:u8 flags:u8 text:string             at most 4096
suggestions = count:u8 suggestion*                                at most 16
suggestion  = text:string(1024) reading:string(1024) source:u8
```

A string without a limit here holds at most 32768 bytes. `known` and
`late_updates_available` are 0 or 1.

### Compositions and candidates

* `COMPOSITION`: `kana` is the kana produced so far and `pending` the typed
  keys that do not form a kana yet; a frontend shows `kana` followed by
  `pending` when it shows the raw input. `reading` is what was converted (a
  trailing `n` counts as `ん`).
* `SUGGESTED` (6) replaces `COMPOSITION` when the composition has
  suggestions, 1 to 16 of them; it never has an empty list. `text` and
  `reading` of a suggestion are not empty. `reading` is its whole reading,
  which begins with what was typed.
  `source` is 1 for the input history, 2 for the user dictionary and 3 for
  the system dictionary; a frontend reads any other value as "not from the
  history". To take a suggestion, a frontend commits its `text`. The host
  takes it as the conversion of the suggestion's whole reading, as long as
  the composition is still the one the suggestion came with.
* Candidates are best first. `cost` is lower for better, and comparable only
  within one list. `known` is 0 for a segment the dictionary did not know.
  Flag bit 0 (`truncated`) of `COMPOSITION`, `SUGGESTED`, `CANDIDATE_LIST`,
  `UPDATE` and `TEXT_LIST` says that fewer were sent than available, because
  the frame would have been too large.

### Phrase lists

* `PHRASE_LIST`: flag bit 0 (`found`) is 0, and the list empty, if the
  reading cannot be split as `fixed` asks: the lengths go past its end, a
  phrase cannot be spelled as its `text`, or a phrase with a text follows one
  without. At most 1024 phrases; their
  readings, in order, are the whole reading. A reading with more phrases
  than fit in a frame is answered with `LimitExceeded`.
* `TEXT_LIST`: at most 64 texts, best first.
* `TEXT_PAGE` (8): `start` is the index of the first text sent: the
  request's, or 0 for the first page of a new list. At most 64 texts, none
  empty, as many as fit in a frame; `start` plus `count` is at most 1024.
  Flag bit 0 (`more`) says that the list may go on. A page with `more` has
  at least one text and ends before 1024. On a first page `more` means that
  the page is full, and the next may be empty; on a later page it is exact.
  A page that starts at or after the end of the list is empty.
* `RECONVERSION` (4): flag bit 0 (`found`) says that something was taken.
  `start..end` are then the characters of the request's `text` that became
  the composition (never none), and the phrases, 1 to 1024, spell exactly
  those characters; their readings in order are the new reading. Without
  `found` (nothing at the caret, nothing readable, or more than the 256
  characters the host reads back at once) `start`, `end` and `count` are 0,
  and the host's composition is empty. A text whose reading is over the
  composition's limit, or too long for a frame, is answered with
  `LimitExceeded`; the composition is given up, and nothing else changes.

### The user's data and settings

* `ENTRY_LIST`: `total` is the size of the user dictionary and `start` the
  index of the first entry sent (`total`, with no entries, if the request
  asked for more than there is).
* `USER_DATA_STATUS`: flag bit 0 `available` (the host keeps user data at
  all), bit 1 `learning` (it is switched on), bit 2 `secure_input` (this
  connection switched it on itself; private mode does not set it). `entries`
  is the size of the user dictionary and `lessons` the number of
  reading-spelling pairs learned.
* `LESSON_PAGE` and `HISTORY_PAGE` (9): `total` is the number of pairs that
  match the search and `start` the index asked for; `start` plus `count` is
  at most `total`, unless `count` is 0. At most 1024 pairs, each reading,
  spelling and text 1 to 256 bytes with no control character. `weight` is
  the lesson's weight now: below 0 the spelling comes earlier, above 0
  later. `generation` changes whenever the lessons (or the input history)
  change, and is read before the page is made. A client that reads a list in
  pages starts again when it moves, so that no pair is missed or shown
  twice.
* `SUGGESTION_STATUS` (6): flag bit 0 `stored` (the host keeps user data),
  bit 1 `secure_input` (as above). `history` is the number of (reading,
  text) pairs in the input history.
* `SETTING` (5): flag bit 0 (`user_set`) says that the user set the value;
  if not, `value` is the default. A choice equal to the default is not kept
  as the user's. `generation` counts the changes to the user's settings
  since the host started, from 1; it is 0 from a host that keeps no user
  data. A frontend compares generations within one connection only, since a
  new one may be to a new host.

### Live conversion

* `LIVE_STATUS` (7): flag bit 0 (`enabled`): the setting `live` is on.
  `policy` is the display policy, printable ASCII in the form of
  [live-conversion.md](live-conversion.md): `live.policy` if it is set and
  valid, `live.preset` otherwise. `patience_millis` is how long a word waits
  for the model (0: there is no model to wait for, or the policy sets no
  limit) and `pause_millis` how long without a key counts as a pause. Both
  are adapted to what the host has measured, and 0 while `live` is off.
  `answers` and `gaps` are how many answer times and key gaps it measured;
  at most 64 of each are kept, in memory only.
* `DISPLAY` (7): what to show for the composition. `reading` is the whole
  reading, before and after the caret, without the pending keys; `caret` is
  a position in it, in characters. `pending` is the keys typed at the caret
  that do not form a kana yet. A trailing `n` that is shown converted, as the
  `ん` of its word, is in `reading` and not in `pending`, though the next key
  may take it back ([live-conversion.md](live-conversion.md#an-n-at-the-end)):
  a pushed `DISPLAY` can so have a longer `reading` than the reply before it,
  and the reply to a key a shorter one than the display before it. The
  pieces cover the reading in order: each
  covers `chars` characters (at least 1) and shows `text`. A decoder refuses
  a display whose pieces do not add up to the reading, or whose caret lies
  outside it. A frontend shows the texts in order with `pending` at the
  caret, and may style pieces by state.

  | Flag of the message | |
  |---|---|
  | bit 0 `changed` | this is not what the previous display of this composition showed |
  | bit 1 `more` | the host may still push a display without a key: a timer is armed or a result is awaited |
  | bit 2 `live` | live conversion is on for this composition |

  | `state` of a piece | |
  |---|---|
  | 0 | kana, as typed |
  | 1 | the dictionary's conversion |
  | 2 | verified by the model |
  | 3 | decided by the user |

  | Flag of a piece | |
  |---|---|
  | bit 0 `settled` | nothing automatic will change it any more |
  | bit 1 `unsure` (10) | the model would almost have written it otherwise. Neighbouring pieces form one marked stretch. The setting `live.unsure` switches these marks off. |
  | bit 2 `model_changed` (11) | the model wrote it differently from the dictionary's own conversion of the same reading. No setting switches these marks off. |

  The host sets the last two only on pieces of state 2, and only on a
  connection of the version that has them. A piece can have both. A decoder
  refuses `unsure` on state 0 and `model_changed` on any state but 2.

  The suggestions are those `SUGGESTED` would carry for the same reading, or
  none (`count` 0). They come only while the caret is at the end of the
  reading, and are left out of a display that would not fit in a frame with
  them. A pushed `DISPLAY` repeats the list of the reply it follows.
  Committing one works as after `SUGGESTED`.

### The state of the host

* `STATUS`: `protocol_version` is the version of this connection.
  `dictionary_entries` is 0 unless the engine is ready. `connections` counts
  the connected frontends, this one included. `late_updates_available` is 1
  if the neural lane is working or expected back (starting, restarting or
  resting), and 0 if the host converts with the dictionary alone.
* `STATUS_PROTECTIONS` (13) is the reply to `STATUS` on a connection of
  version 13 or later that is not sandboxed. `wanted` is what the host asked
  the system to take away from it as it started, and `held` what it found in
  force when it checked afterwards, from inside:

  | Bit | |
  |---|---|
  | 1 | no privileges but the one to pass through directories (`SeChangeNotifyPrivilege`) |
  | 2 | no dynamic code |
  | 4 | no legacy extension points |
  | 8 | no images from remote shares |
  | 16 | no images labelled low integrity |
  | 32 | the system directory searched first for DLLs |
  | 64 | strict handle checks |
  | 128 | only images signed by Microsoft |
  | 256 | no IP networking (macOS, the system's sandbox) |

  A bit of `wanted` missing from `held` did not take; a bit of `held` not in
  `wanted` was put in force by something else. A frontend keeps bits it does
  not know. `privileges` is how many privileges the host's token has left
  (Windows: 1), 255 if more or unknown, 0 on other systems.

  A Windows host asks for the first eight. A macOS host asks for 256 when it
  starts no inference program of its own (in an application bundle launchd
  starts it), and otherwise for nothing; a Linux host asks for nothing.
  What each means is in
  [ipc-security.md](ipc-security.md#the-hosts-own-confinement).
* `NEURAL_STATUS` (3) says what the neural lane is doing, and nothing about
  what was typed. A frontend does not need it to type. Asking also makes the
  host look again for a model file that was missing or wrong.

  | `state` | | Means |
  |---|---|---|
  | 0 | off | the host was started without the lane, or has no usable dictionary |
  | 1 | starting | the inference process is being started or is loading the model |
  | 2 | ready | conversions are verified |
  | 3 | no model | no model file where the host looks for one, or one that cannot be read |
  | 4 | wrong model | the file there is not the pinned model (its SHA-256 differs) |
  | 5 | no runtime | the inference program is missing, was built without a runtime, or is not of the same build as the host |
  | 6 | no sandbox | the inference process could not give up its rights, and was given nothing to do |
  | 7 | too slow | the model runs too slowly here to be of use; this host never sends it and rests instead (9) |
  | 8 | restarting | the inference process ended or hung; another is being started |
  | 9 | paused | verifications kept running out of time, or the pass at start-up took too long; the lane rests for a few seconds and tries again |
  | 10 | failed | the inference process could not be started, several times in a row, or said that it cannot run the model |
  | 11 | old processor | the inference program needs instructions this processor lacks |

  In states 0, 3 to 7, 10 and 11 the host converts with the dictionary
  alone. That is a state, not an error: no request fails because of it.

  The other fields:

  * `restrictions`: what the running inference process says it can no longer
    do, as bits: 1 open files (on Windows it can still read what is shared
    with every less privileged AppContainer), 2 use sockets, 4 start other
    processes, 8 run at normal priority, 16 leave a core dump
    ([ipc-security.md](ipc-security.md#the-inference-process)). 0 in every
    state but 2 and 9.
  * `threads`: the most threads the model computes with. `worker_pid`: the
    inference process, 0 if none.
  * Counts: `starts` and `faults`, inference processes started and lost;
    `verified`, verifications finished, and `changed`, those of them whose
    result was not the dictionary's first candidate; `abandoned`, those
    ended because the reading moved on; `timeouts`, those whose time ran out
    before the model had read the draft once.
  * Times: `budget_millis`, what one verification may take (0: unlimited);
    `start_millis`, the latest start, and of that `hash_millis` for hashing
    the model file and `load_millis` for loading it; `warm_micros`, one pass
    over a long sentence, measured at that start; `last_micros` and
    `longest_micros`, the latest verification and the longest one;
    `cancel_micros`, the longest a verification took to stop after its
    reading had moved on.
  * `model` and `runtime`, printable ASCII: the model's name in the list the
    host pins, and what the inference process says it runs on.

### Revisions

Every reply that describes the composition carries a `revision`: a number
the host assigns, which identifies one state of the composition on one
connection. Compare revisions for equality only.

`INPUT`, `BACKSPACE`, `SET_READING`, `COMMIT`, `COMMIT_CHOSEN`, `CANCEL`,
`RECONVERT`, `EDIT`, `DECIDE`, `CONVERTING` and a new romaji table each
start a new revision, whether or not they changed the reading. A push is
therefore always for the state that the latest reply described, or for one
that is over. A request refused with an error leaves the revision as it was,
except that a `RECONVERT` refused with `LimitExceeded` has given up the
composition.

## Updates

```
UPDATE  0xA0   seq = 0
               revision:u32 source:u8 flags:u8 candidates
```

After answering a request, the host may keep working on the same reading
with a slower, better model and push what it finds as an `UPDATE`: a
complete replacement for the candidate list of the reading with that
`revision`. Updates are off until the frontend switches them on with
`CONFIGURE`. A live composition gets no `UPDATE`; it gets pushed `DISPLAY`
messages (7), which need no `CONFIGURE`, when a result of the model or a
timer of the policy changes what is shown.

* `source`: 1 the neural lane, 0x7f a stub for development. A frontend does
  not need to care.
* Flag bit 0: `truncated`. Flag bit 1: `last`, no more updates will follow
  for this revision.

**The rule for the frontend:** apply a push only if its `revision` is that
of the latest reply, and drop every push that arrives while a request that
starts a new revision is outstanding. Typing on always changes the revision,
so a push that arrives late is recognisable without clocks or cancellation
messages.

**The rule for the host:** never push for a revision that is no longer
current, as far as it can tell, and push a display only after the reply that
started its revision has been written. Correctness rests on the frontend's
rule, because the two can always cross on the wire.

The host gives a frontend 250 ms to accept a push. A push that would have to
wait longer behind a reply is dropped. One that the frontend does not read
in that time ends the connection, since part of it may be on the wire.

### What the neural lane sends

The neural lane is a small language model in a process of its own. It reads
the dictionary's first candidate and says where it would have written
something else, and the host looks for the best conversion the model does
not object to ([the lane's README](../crates/tsubame-neural/README.md)).

* **One update per reading, or two.** An update's first candidate is the
  *verified* conversion, often the one the frontend already has first; the
  dictionary's own candidates follow. It is `last` when the model is done.
  Otherwise the host has something to say but looks further into it: the
  model's time was used up, or the result may depend on what was typed before
  ([why](architecture.md#the-neural-lane)). If it finds something else, that
  is pushed too, and is `last`. An update is never promised, neither the first
  (a reading the model had no time for gets none) nor one after an update that
  is not `last`.
* **One update after Space.** Once `PHRASES` without fixed phrases has been
  asked about a reading, the host pushes one more update for it at the most:
  the `last`. So a conversion on screen changes once and not twice.
* **The best there is, in every reply.** Once a reading has been verified,
  `CANDIDATE_LIST` (if the conversion starts with the `prefix` asked for)
  and the `COMPOSITION` of a request that left the kana as they were have
  the verified conversion first too. `PHRASE_LIST` does not know about it.
* **Only kana are verified.** A key that only adds to `pending` (the `k` of
  a `か` to come) starts a new revision, but no verification, and ends none.
  Its `COMPOSITION` has the verified conversion of the kana before it, if
  there is one, with the pending keys appended. If the kana are verified a
  moment later, the update is sent for the revision current by then. A
  trailing `n` is verified as `ん`.

The host gives the model a limited time per reading: 500 ms by default, and
until 1.5 s after the key that changed the kana while no other connection
needs the model. It abandons a verification when the kana change, and pushes
nothing more for a reading once `PHRASE_CANDIDATES`, `PHRASE_PAGE` or `PHRASES`
with fixed phrases has been asked about it: the user is then at work on the
conversion. In a live composition it hands
results for an older reading to the display policy, which uses what still
applies. When updates stop (no model, a slow machine, an inference process
being restarted), requests are answered by the dictionary at the same speed
as before, and `NEURAL_STATUS` says why.

If a frontend has had a verified conversion for a moment (250 ms by default,
long enough to have been displayed) and then commits something else for that
reading, the commit also counts as a correction of the verified conversion
([learning.md](learning.md)).

`tsubame-host --stub-late-updates <ms>` replaces the lane with a stub that
pushes the dictionary's second candidate after a fixed delay, so that a
frontend under development sees updates without a model.

## Errors

| Code | Name | Meaning | Connection |
|---|---|---|---|
| 1 | `Unsupported` | Unknown request type, connection setting or user setting, or one newer than the agreed version | stays open |
| 2 | `InvalidMessage` | The frame could not be decoded; sent with `seq` 0 | closed |
| 3 | `HandshakeRequired` | Anything before `HELLO`, or a second `HELLO` | closed |
| 4 | `VersionUnsupported` | No protocol version in common | closed |
| 5 | `NotReady` | The engine is still warming up; try again shortly | stays open |
| 6 | `EngineUnavailable` | The host has no usable dictionary | stays open |
| 7 | `LimitExceeded` | The request would exceed a limit of the composition, or its reply would not fit in a frame | stays open |
| 8 | `InvalidSetting` | The value of a setting, or an entry of the user dictionary, was not acceptable | stays open |
| 9 | `Internal` | The host failed while handling the request | closed |
| 10 | `UserDataUnavailable` (2) | The host keeps no user data: it was started without, or the data directory could not be trusted | stays open |
| 11 | `DictionaryFull` (2) | The user dictionary has reached a limit: 100,000 entries, 1,024 for one reading, or 1,000,000 characters of readings in all | stays open |
| 12 | `NotPermitted` | The connection made a request it may not make ([Sandboxed connections](#sandboxed-connections)); sent whatever the version | stays open |

A frontend treats a code it does not know as a non-fatal error of the
request.

When the host closes a connection after an error reply, it first waits up to
200 ms for the frontend to read the reply and close its own end, because
closing at once could discard the reply. Whatever else arrives is ignored.

## What both sides may rely on

### The host, about any frontend

| Limit | Default |
|---|---|
| A new connection completes its handshake | within 2 s |
| A frame that has begun arrives completely; sending slowly does not extend it | within 2 s |
| The frontend accepts a reply | within 2 s |
| The frontend accepts a push | within 250 ms |
| Ordinary connections at once (`--max-connections`) | 256 |

A connection that breaks one of the first four is closed, and so is one
connection too many, without a reply. An idle connection may stay open for
ever. A slow frontend does not hold up the others, pushes included. A panic
while handling a request is answered with `Internal`; that connection is
closed, and the others continue.

### A frontend, about the host

`tsubame-ipc` has two reference clients. `client::Client`, with
`client::Supervisor`, is for a frontend that owns its process: a thread
reads from the host, and another reconnects. `inline::InlineClient`, with
`inline::Link`, is for a frontend that lives inside somebody else's process
and must not own threads there (the Windows text service): every call runs
on the calling thread, and pushes are picked up during a call or when the
frontend polls.

| Default | `Client`, `Supervisor` | `InlineClient`, `Link` |
|---|---|---|
| Deadline of a call | 250 ms | 150 ms |
| Deadline to connect, handshake included | 500 ms | 100 ms |
| Pause between attempts to connect | 50 ms, doubling to 5 s | 50 ms, doubling to 5 s |
| Pause between attempts to start a host | 1 s, doubling to 60 s | 1 s, doubling to 60 s |
| Pause after a host that did not answer in time | as above | 1 s, doubling to 60 s |

The rules:

* When a deadline passes, the call fails and the connection is closed,
  because the state of the composition on the host is no longer known.
* When the host exits or is killed, a call in progress fails at once, and so
  does every later call.
* A reply that does not decode, does not match the request, or carries the
  wrong `seq` ends the connection.
* In each of these cases the frontend lets the key through unconverted, and
  reconnects without making a keystroke wait for it. `Supervisor` starts the
  host if none is running. `Link` asks the frontend to, which may decline
  until a host is needed for typing.
* A host that does not answer in time is stuck, and a new connection does
  not cure that. After such a pause `Link` therefore gives connecting and
  every call 30 ms until one call has been answered, so that a host that
  hangs costs the application's thread one full deadline and little more.
* A new connection is a new composition. The clients send their `CONFIGURE`
  settings again, without those that the host's version lacks or that it
  refuses with `NotPermitted`.

## Sandboxed connections

On Windows the user's ordinary host has a second endpoint for processes in a
sandbox: AppContainers (Store applications, the Start menu's search,
Settings) and low-integrity processes. Who may use it is in
[ipc-security.md](ipc-security.md#sandboxed-processes), and the reasons for
the rules below in
[the contract](ipc-security.md#the-contract-of-a-sandboxed-connection). The
messages are the same, every version included. What differs is what the host
does.

* **Requests.** The host allows `HELLO`, `STATUS`, `INPUT`, `BACKSPACE`,
  `SET_READING`, `CANDIDATES`, `PHRASES`, `PHRASE_CANDIDATES`,
  `PHRASE_PAGE`, `COMMIT`, `COMMIT_CHOSEN`, `CANCEL`, `SET_LEFT_CONTEXT`,
  `UNDO_COMMIT`, `RECONVERT`, `CONFIGURE` with late updates or secure input,
  and `GET_SETTING` for `keys.preset`, `keys.table` and `input.method`, so
  that keys do the same as everywhere else. Every other request, and every
  request or setting added later, is answered with `ERROR NotPermitted`, and
  the connection stays open. So nothing there can read or change the user
  dictionary, the lessons or the input history, change a setting, set a
  romaji table, or get suggestions or live conversion.
* **Learning.** Conversions use the user dictionary and what was learned, as
  on any connection. Commits teach nothing, renew nothing and are not
  recorded in the input history. The left context is the connection's own,
  and `UNDO_COMMIT` puts it back.
* **Candidates are texts in their order.** Nothing in a reply tells where a
  candidate comes from: its `cost` is its place in the list (0, 1, 2, …),
  and its segments, if asked for, are one segment with the whole reading and
  text, `known` 1.
* **No model.** Late updates can be switched on, but never come: nothing of
  a sandboxed connection is passed to the neural lane.
* **`STATUS`** is `STATUS` whatever the version, and says 0 connections and
  no late updates.
* **`SETTING`**: `generation` counts only changes to the three settings that
  the connection may read.
* **Limits**, in addition to those of every connection:

  | | |
  |---|---|
  | The composition | 1,536 bytes; `LimitExceeded` beyond, for `RECONVERT` too |
  | Connections of one application | 4 |
  | Sandboxed connections in all | 32, counted apart from the ordinary ones and from their first bytes on; 128 with those that have sent nothing |
  | New connections | 20 per second on average; the rest wait |
  | The host's time for one connection | 0.25 s per second, saved up to 1 s |
  | The host's time for all of them together | 1 s per second, saved up to 1 s |

  A connection too many is closed without a reply. A connection that has
  used up its time, or finds the common share used up, is not read until
  there is time again, which a frontend sees as a slower reply. Closing the
  connection and opening another does not bring the time back.

### The socket on macOS

On macOS tsubame's own programs come through the host's Mach service, where
each side checks the other's code signature, and get an ordinary connection.
Any program of the user can connect to the host's socket, so the socket
answers `HELLO` and `STATUS` only, as on a sandboxed connection and with its
limits, except that new connections do not wait, and everything else with
`NotPermitted`. The exception is a development build with a separate
endpoint (`--instance`) and no Mach service, whose socket answers
everything; the tests use it.

## Example

The user types `ne`, `ko`, then the host finds something better, then the
user types on. Bodies only; integers written in decimal.

```
-> HELLO      seq=1  "TSBM" 1 13
<- HELLO_ACK  seq=1  version=13 state=Ready
-> CONFIGURE  seq=2  setting=1 want={candidates=3}
<- ACK        seq=2  revision=0
-> INPUT      seq=3  want={1} keys="n"
<- COMPOSITION seq=3 revision=1 kana="" pending="n" reading="ん" [ん]
-> INPUT      seq=4  want={1} keys="e"
<- COMPOSITION seq=4 revision=2 kana="ね" pending="" reading="ね" [根]
-> INPUT      seq=5  want={1} keys="ko"
<- COMPOSITION seq=5 revision=3 kana="ねこ" pending="" reading="ねこ" [猫]
<- UPDATE     seq=0  revision=3 last [ネコ, 猫, 根子]      applied: 3 is current
-> INPUT      seq=6  want={1} keys="g"
<- COMPOSITION seq=6 revision=4 kana="ねこ" pending="g" reading="ねこg" [ネコg]
-> INPUT      seq=7  want={1} keys="a"
<- COMPOSITION seq=7 revision=5 kana="ねこが" pending="" reading="ねこが" [猫が]
```

The model preferred `ネコ` here. The `g` is not a kana yet, so the reply to it
keeps the verified `ネコ`. `が` makes a new reading, which starts from the
dictionary's conversion again.

The user then moves a phrase boundary, picks another spelling, commits, and
thinks better of it:

```
-> SET_READING seq=8  want={1} reading="ねこがさかなをたべる"
<- UPDATE     seq=0  revision=5 ...                        dropped: a request is outstanding
<- COMPOSITION seq=8  revision=6 ... [猫が魚を食べる]
-> PHRASES    seq=9  fixed=[]
<- PHRASE_LIST seq=9  revision=6 found [ねこが/猫が, さかなを/魚を, たべる/食べる]
-> PHRASES    seq=10 fixed=[{chars=2}]
<- PHRASE_LIST seq=10 revision=6 found [ねこ/猫, が/が, さかなを/魚を, たべる/食べる]
-> PHRASE_CANDIDATES seq=11 count=5 fixed=[{chars=2}]
<- TEXT_LIST  seq=11 revision=6 [猫, ネコ, ねこ]
-> PHRASES    seq=12 fixed=[{chars=2 text="ネコ"}]
<- PHRASE_LIST seq=12 revision=6 found [ねこ/ネコ, が/が, さかなを/魚を, たべる/食べる]
-> COMMIT_CHOSEN seq=13 how=1 text="ネコが魚を食べる"      learned: ねこ is ネコ for this user
<- ACK        seq=13 revision=7
-> UNDO_COMMIT seq=14                                      the user deleted it: unlearned
<- ACK        seq=14 revision=7
```

## What is not in the protocol

* **What the frontend shows.** Which phrase has the focus, and whether text
  on screen is replaced when an update arrives, is the frontend's business.
* **A way for the host to read the application's document.** A reconversion
  is given the text the frontend chose to send; the host never asks for
  more.
* **Any message that makes the host read or write a file of the frontend's
  choosing, or run anything.** Settings are values, never paths, and the one
  directory the host writes to is chosen when it is started. To import a
  dictionary, a tool reads the file and sends its entries one by one.
