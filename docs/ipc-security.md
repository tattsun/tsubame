# Security of the engine host and its IPC

The engine host sees everything the user types into every application,
passwords typed into ordinary text fields included, and hands text back
that those applications insert. This document says what is protected and
what is not, who may talk to the host, and how that is enforced on each
system. The wire format is in [ipc-protocol.md](ipc-protocol.md); the code
is in `crates/tsubame-ipc/src/transport` and `crates/tsubame-host`. A second
process, [the inference process](#the-inference-process), runs the language
model; the host starts it and trusts it with as little as it can.

In short:

* What is typed, the user dictionary and the input history are kept from
  other users, from other machines, and from programs in a sandbox, which can
  only find out the user's words one guess at a time.
* They are not kept from a program that runs as the user, with the user's
  ordinary rights. macOS adds some protection there, described below.
* tsubame sends nothing typed off the machine. The programs that see it have no
  network code; the one program of tsubame that connects anywhere is the
  updater, which speaks to GitHub and not this protocol
  ([updater.md](updater.md#one-program-the-only-one-on-the-network)).
* When a check fails, conversion is unavailable and keys reach the
  application as typed. tsubame never goes on with a peer it could not check.

What stays open is under [Known limits](#known-limits).

## The rule

**A frontend and a host talk to each other only if they are the same user
in the same login session.** On Windows they must also be of the same
*integrity class* ([below](#sandboxed-and-elevated-processes)), with one
exception: sandboxed processes reach the user's ordinary host through an
endpoint of their own, where they may do less
([Sandboxed processes](#sandboxed-processes)).

Both ends enforce it, because either end can be the impostor:

* a host must not answer a stranger, who would learn what the dictionary and
  the user's history contain and could feed the host hostile input;
* a frontend must not send keystrokes to a fake host, and must not insert
  what a fake host tells it to.

An endpoint that exists but fails the checks is *untrusted*. It is never
used, never repaired and never silently replaced: the host exits with its own
status code (4), and the frontend's supervisor stops trying to start a host
and reports that it is blocked.

The rule does not try to stop another process of the same user, in the same
session, at the same privilege level. The operating systems do not treat such
a process as somebody else: on Windows it can read the frontend's memory or
install a keyboard hook. Where two processes of one user do differ is the
privilege level, which is what the integrity classes on Windows are about.

**Except on macOS, at the Mach service.** There a program of the user cannot
read what is typed into other programs until the user grants it Input
Monitoring. tsubame's input method sees every key typed while it is selected,
so a program that took the host's place would get those keys without asking.
So the two ends of the Mach service check each other's code signature: the
host accepts only tsubame's input method, its settings app, its command-line
tool and the host's own `status` command, and the input method and the
settings app accept only tsubame's host, the one whose code has the hash that
signing wrote into the bundle. A release also checks the team that signed
them. A development build has no team, so its host knows its clients by their
identifiers alone. The bundle and the agent's property list are installed
where only an administrator can change them
([macos-frontend.md](macos-frontend.md#signing)).

**And on macOS, at the user's data.** macOS asks the user before a program
opens what another team's app group container holds. A release keeps the input
history and what was learned in its own group's container, so only the team's
programs open it without the user's say. The host answers its socket with its
status alone, so that it does not hand on what macOS keeps
([Unix](#unix-macos-and-linux), [The user's data](#the-users-data)). A
development build keeps its data where any program of the user can read it.

The transports are local by construction: a Unix domain socket has no address
another machine can reach, and the Windows pipe is created with
`PIPE_REJECT_REMOTE_CLIENTS`. llama.cpp, which the inference process is built
from, is compiled without its download and server code. On macOS the host's
own sandbox refuses it IP networking
([below](#the-hosts-own-sandbox-on-macos)).

## Unix: macOS and Linux

Linux is a development platform for tsubame, not a product target. What
protects it there depends on what the kernel offers.

**Where.** `<base>/tsubame-<uid>[-<session>]/host.sock`, with `host.lock`
beside it. `<base>` is the per-user temporary directory on macOS
(`confstr(_CS_DARWIN_USER_TEMP_DIR)`), `$XDG_RUNTIME_DIR` on Linux, and
`/tmp` if neither exists.

**How long the path may be.** A socket address (`sun_path`) holds 104 bytes
on macOS and 108 on Linux, the terminating NUL included. Both ends refuse a
longer path before anything is created (`InvalidEndpoint`): such a host does
not start, and a host that was to serve the sandboxed endpoint too serves its
ordinary one and says why in its log. The macOS per-user directory takes 49
bytes and the names below it up to about 50, which leaves little room for an
instance name. Tests therefore put their directories under `/tmp` on macOS.

**The directory** must be a real directory (a symbolic link in its place is
not followed), owned by the user, with no permission bits for anyone else.
The host creates it with mode 0700 if it is missing. Both ends check it every
time. A directory that fails is not fixed up: whoever made it that way may
already have put something inside.

**The socket** is created with mode 0600. Whatever is at its path must be a
socket owned by the user; anything else is refused and left alone.

**One host.** The host holds an exclusive `flock` on `host.lock` for its
whole life; the kernel releases it however the process dies. A second host
fails to get the lock and exits (status 3). A socket file left by a host that
crashed is removed only by a host that holds the lock, and only if it is a
socket owned by the user.

**A socket is a file, and files get deleted.** Cleaners of temporary
directories remove what has not been used for some days, and a listening
socket does not count as used. A host without its socket file cannot be found,
while its lock keeps the next host from starting. So every ten minutes the
host marks its socket, its lock and their directory as used, and checks that
the socket's name still leads to its own socket (same device and inode). If
not, it closes its connections and exits, and the frontends reconnect to the
next host. A host that exits removes the socket file only if it is still its
own.

**Peer credentials.** The path checks are a first line. The authoritative
check is the kernel's record of who is on the other end, read by both ends on
every connection before a byte is exchanged:

* Linux: `SO_PEERCRED` (user id, process id), and the audit session id of
  that process from `/proc/<pid>/sessionid`;
* macOS: `LOCAL_PEERTOKEN`, the peer's audit token, which carries the
  effective user id and the audit session id.

The peer must have the same user id and the same session id. A session is the
audit session: on macOS one per login (the graphical login, each SSH login);
on Linux where the kernel assigns one. A Linux system without audit support
reports none, and all sessions of a user then share one host.

**Signals.** On macOS the client sets `SO_NOSIGPIPE`, so that a host that has
died cannot kill a frontend through `SIGPIPE`.

**Connecting never waits for the host.** Linux makes a connecting process wait
while the listener's queue is full. The frontend connects without blocking and
gives up at its deadline. macOS refuses such a connection at once.

**On macOS, also a Mach service.** tsubame's input method runs in App Sandbox,
which refuses it the socket. So the host that the launchd agent starts also
serves the Mach service the agent's job declares (`--mach-service`). The input
method looks it up and gets one end of a new socket pair; the host keeps the
other as if it had accepted it.

* Both check that the other process is the same user in the same audit session
  (`xpc_connection_get_euid`, `xpc_connection_get_asid`), the host before
  anything else, the version of the exchange included, and the input method
  before it takes the socket. Both have XPC check the other's code signature
  (`xpc_connection_set_peer_code_signing_requirement`, with the requirements in
  `crates/tsubame-ipc/src/transport/signing.rs`).
* The input method then checks the socket's other end with `LOCAL_PEERTOKEN`,
  and that it is the very process whose signature was checked, so that a host
  cannot pass on a socket it was given by another program.
* A sender that fails the signature check gets no answer: XPC drops its
  messages, and the host logs one refusal for a run of them.
* The inference process must never be a client. The one in the bundle fails the
  signature check here, and at the socket the check of the session, since
  launchd gives it one of its own. One that the host started itself is refused
  by its process id.

The same protocol and rules follow. Details:
[macos-frontend.md](macos-frontend.md#how-the-input-method-reaches-the-host).

**On macOS, the socket answers its status alone.** The socket checks the user
and the session, not a code signature: any program of the user can connect to
it. tsubame's own programs come through the Mach service instead, the
command-line tool too, signed as tsubame's (`packaging/macos/sign-cli.sh` signs
a development build's). So the host answers a client of the socket `HELLO` and
`STATUS` and refuses everything else with `NotPermitted`, leaving the
connection usable. Refused are the input history, the lessons, the user
dictionary, the settings and typing too: the order of a conversion's
candidates tells what the user taught, and a commit teaches. It is an
allow-list (`may_from_outside` in `crates/tsubame-host/src/sandbox.rs`), so a
request added to the protocol later is refused there until somebody adds it
with a test. The status leaves out what a sandboxed connection's leaves out,
and these clients are held to the
[limits](#the-contract-of-a-sandboxed-connection) of sandboxed connections, all
but the pace of new ones.

The build decides which sockets do this, not the options the host is started
with (`tsubame_host::socket_status_only`), because anyone can start the host
program with any options. Every socket of a release answers the status alone,
the sandboxed endpoint's too. In a development build, the user's own host does
this, and so does any host that also serves a Mach service; a test or
development host (`--instance`) without one answers everything, which is how
the tests reach their hosts. Linux and Windows have no such rule.

## Windows

**Where.** `\\.\pipe\tsubame-host-<user SID>-<session id>-<m|h>`. The name
separates users, sessions and integrity classes so that two legitimate hosts
never collide. It protects nothing: any process may ask for any pipe name.
What follows is what protects. (The third pipe, ending in `-s`, is for
[sandboxed processes](#sandboxed-processes).)

**The host creates the pipe with:**

* `FILE_FLAG_FIRST_PIPE_INSTANCE`, so creation *fails* if a pipe of that name
  exists, instead of quietly adding an instance to somebody else's pipe. The
  host then checks the existing pipe as a frontend would and exits with
  "already running" or "untrusted".
* An explicit security descriptor,
  `O:<user>D:P(A;;0x12019f;;;<user>)S:(ML;;NWNR;;;<ME|HI>)`:
  * owner: the user (not the Administrators group, the default owner for an
    elevated process);
  * a protected DACL with one entry, read and write for the user. Nobody else
    is listed: not other users, not services, not `Everyone`, not application
    packages;
  * a mandatory label at the host's own integrity level with *no-write-up and
    no-read-up*. This keeps out less privileged processes of the **same**
    user, which the DACL cannot tell apart. It keeps them from opening the
    pipe at all, even with nothing but the rights to read its attributes or
    its access list.
* `PIPE_REJECT_REMOTE_CLIENTS`.

The host always has an instance of the pipe waiting: it creates the next one
before it hands a connected one to a worker, so the name never becomes free
while the host lives. Creating further instances needs
`FILE_CREATE_PIPE_INSTANCE`, which the descriptor gives to the user only and
the label denies to lower integrity levels.

**The host checks each client** by impersonating it just long enough to read
its token (`ImpersonateNamedPipeClient`, open the thread token,
`RevertToSelf`) and requiring the same user SID, session id and integrity
class. Windows permits impersonation only after data has been read from the
pipe, so the check runs on the client's first bytes: nothing the client sent
reaches the protocol layer before it has passed, and the host writes nothing
to a client it has not identified. If `RevertToSelf` ever fails the host
aborts, because the thread would otherwise go on with the client's identity.

**A frontend checks the pipe** it has opened before sending anything:

* the server is in the same session (`GetNamedPipeServerSessionId`);
* the pipe's owner is the user;
* the pipe carries an integrity label, in the frontend's own integrity class
  (a pipe without a label is refused: a host always sets one);
* the process that created the pipe instance (`GetNamedPipeServerProcessId`)
  can be opened, and its token shows the same user, session and integrity
  class.

The last check covers what the descriptor cannot express: a process that
sandboxes itself with a restricted token may still run at medium integrity.
It is a second line, not a proof.

**Impersonation of the frontend.** A pipe server can impersonate its clients.
The frontend opens the pipe with `SECURITY_SQOS_PRESENT |
SECURITY_IDENTIFICATION`: a server can find out who the frontend is, which the
real host needs, but cannot act as it.

### Name squatting

Anyone on the machine can create a pipe of the host's name before the host
does. What happens then:

| Who created the pipe | Host | Frontend |
|---|---|---|
| Another user | Fails to create the first instance; the owner check fails; exits "untrusted" | The owner check fails (or the open is denied); "untrusted", sends nothing |
| The same user, lower integrity (a sandboxed process) | As above, by the label | The label is below the frontend's class; "untrusted". A process cannot label an object above its own level |
| The same user, same integrity level, restricted token | As above, by the server process's token | The server process is not of the frontend's class; "untrusted" |
| The same user, higher integrity (an elevated process) | As above, by the server process's token | The server process is not of the frontend's class, or cannot be opened; "untrusted" |
| The same user, same integrity | Cannot be told from a real host | Cannot be told from a real host. Not a boundary; see [The rule](#the-rule) |

So another user of the machine, or a less privileged program, can keep tsubame
from converting. It is detected and reported, not prevented.

### Sandboxed and elevated processes

A text service DLL is loaded into every process the user types into. Those
processes are not all equally trusted, and the mandatory integrity level is
how Windows says so. tsubame sorts every process into one of four classes
(`integrity_class()`):

| Process | Class | Can it use a host? |
|---|---|---|
| Ordinary desktop application (medium integrity) | Normal | **Yes**, the user's ordinary host (`...-m`) |
| Elevated through UAC, or an administrator with UAC off (high integrity) | Elevated | **Only a host that is itself elevated** (`...-h`), never the ordinary one |
| AppContainer (Store applications, the Start menu's search, Settings), low integrity (browser sandboxes, protected modes) | Sandboxed | **Only through the sandboxed endpoint** (`...-s`) of the user's ordinary host, under a stricter contract: [Sandboxed processes](#sandboxed-processes) |
| A restricted token, at any level; untrusted integrity, the level below low | Sandboxed | **No** |
| System integrity and service accounts (the logon screen, services) | System | **No** |
| Another user, another session, another machine | | **No** |

**Elevated processes do not use the ordinary host.** The ordinary host runs at
medium integrity, where any program the user runs can tamper with it. If
elevated applications used it, what is typed into an elevated window would flow
down to a process that unelevated code controls, and text chosen by that
process would flow up. Windows keeps unelevated code from observing or driving
elevated windows (UIPI); an input method must not tunnel under that. So an
elevated frontend computes another pipe name and refuses a pipe whose label is
not high, and the ordinary host refuses a client whose token is not medium.

The elevated host is a second process, started by the elevated frontend with
the elevated token. **So the host program and its dictionary must be installed
where unelevated code cannot replace them.** The MSI package installs into
Program Files and nowhere else, and its elevated actions check it
([installer.md](installer.md#what-runs-elevated)). Do not install tsubame in a
folder ordinary programs can write to.

**Sandboxed processes do not use the ordinary pipe.** Windows, or the
application itself, has decided not to trust a low-integrity or AppContainer
process with the user's data. On the ordinary pipe it could read the user
dictionary, switch learning off and teach the converter. Two independent
mechanisms keep it out: the DACL names only the user, and an AppContainer
token also needs an entry for its package; and the label denies every process
below the host's level.

**System processes** (the logon screen, the secure desktop, services) are
refused because a per-user host must not be reachable from, or started by, a
context that is not the user's.

## Sandboxed processes

*Windows.* Some of the places people type most are sandboxed: the Start menu's
search box, Settings and Store applications run in AppContainers; some
browsers' sandboxes and older programs' protected modes run at low integrity.
tsubame works there, with the user's own words and what was learned. That
means letting code Windows has decided not to trust talk to a process that
holds the user's data.

### One host, two ways in

The user's ordinary host serves sandboxed connections itself, through a second
endpoint and under a stricter contract. There is no separate host at low
integrity for them, for these reasons:

* A separate host could not protect what has to be offered. Converting with
  the user dictionary and what was learned puts that data into whichever
  process serves the sandbox. A separate host would hold a copy of it at low
  integrity, kept current through one more channel.
* What a sandboxed client reaches in the ordinary host is safe Rust: the frame
  splitter and decoder, the request handling and the converter. The model's
  runtime (C++) is in another process, which sandboxed connections do not
  reach.

What this means:

* **Without a bug in tsubame,** a sandboxed application gets conversions of the
  readings it chooses, with the user's words and lessons applied. By asking, it
  can find out whether the user has a word for a reading. It gets no list of
  anything, and what it learns it learns from texts and their order alone
  ([below](#the-contract-of-a-sandboxed-connection)).
* **With a memory-safety bug on the path a sandboxed request takes,** it could
  gain control of the ordinary host, and so leave its sandbox. The host's
  [own confinement](#the-hosts-own-confinement) makes that harder and does not
  rule it out. So the path must stay memory-safe.

#### When a separate host becomes necessary

The path a sandboxed request takes is: the pipe's reader and the frame splitter
(`tsubame-ipc`, `transport` and `proto::frame`), the decoder (`proto::codec`),
the connection's handling of the request (`tsubame-host`, `conn.rs` and
`sandbox.rs`), the romaji composer and the converter with its special
candidates (`tsubame-core`), and the encoder of the reply. It is safe Rust,
apart from the standard library and the transport's calls to the operating
system, which move the bytes in and out and do not look at them. Besides the
bindings for those calls (`windows-sys`, `libc`), its one dependency outside the
workspace is `memmap2`, which maps the dictionary once, before the first
request.

A separate low-integrity host for sandboxed connections becomes necessary,
before the change is merged, when any of these becomes true:

1. **Code that is not memory-safe handles what a sandboxed request carries**,
   or anything computed from it (its bytes, a reading, the text of a
   `RECONVERT`, a key table it reads): C or C++, or new `unsafe` Rust.
2. **A dependency is added to that path** that has `unsafe` code of its own on
   the data it is handed.
3. **The neural lane** (the host's side of
   [the inference process](#the-inference-process)) **serves sandboxed
   connections** in a way that hands back to the host more than a choice among
   the host's own candidates.
4. **The ordinary host cannot keep its own confinement**: it has to allow code
   made at run time, load a DLL Microsoft did not sign, or keep a privilege.
5. **A memory-safety bug is found on that path** that safe Rust did not
   prevent.

What does not: `unsafe` code that never sees a sandboxed request's data (the
operating-system calls of the transport, the store, the worker and the host's
confinement); a new request that the sandboxed endpoint refuses; data the host
computes from the user's own data, as long as 1 and 2 hold for the code that
reads it. One `unsafe` call is on the path without being an exception: a date
word such as きょう asks the system for the local time
(`crates/tsubame-ipc/src/clock.rs`). A request decides only whether it is
called; nothing it carries reaches the call. That has to stay so.

### The way in

**A second pipe**, `\\.\pipe\tsubame-host-<user SID>-<session id>-s`, served by
the user's ordinary host beside its ordinary pipe. An elevated host never serves
it, and nothing at low integrity or in an AppContainer may be a host: `bind`
refuses both. On Windows the host opens it by default
(`--no-sandboxed-endpoint` turns it off); if it cannot, it says so in its log,
serves its ordinary pipe, and tries again every 30 seconds.

**Its security descriptor:**
`O:<user>D:P(A;;0x12019f;;;<user>)(A;;0x12008b;;;AC)S:(ML;;NWNR;;;LW)`

* the user: read and write, as on the ordinary pipe;
* `AC`, *all application packages* (`S-1-15-2-1`): read, and write *data*
  (`0x12008b`). Not `FILE_CREATE_PIPE_INSTANCE`, which `FILE_GENERIC_WRITE`
  would include;
* the label is **low**, so that low-integrity processes of the user get in;
* not *all restricted application packages* (`S-1-15-2-2`): no text host is
  known to run in a less privileged AppContainer, and the fewer kinds of
  process that can reach the host the better.

**Who is admitted.** The host reads the client's token from its first bytes, as
on the ordinary pipe, and requires the same user and the same session, and then:

| Client | At the sandboxed pipe |
|---|---|
| AppContainer (Store applications, the Start menu's search, Settings) | **admitted**, marked sandboxed; counted per package |
| Low integrity, not an AppContainer (browser sandboxes, protected modes) | **admitted**, marked sandboxed; counted per process |
| Untrusted integrity, the level below low | kept out by the label |
| Restricted token (at any level) | refused by the host; the client side does not try |
| An ordinary process that asks for it explicitly (tests, `tsubame-tsf-probe`) | admitted, and treated exactly as a sandboxed one |
| Elevated, system | refused |
| Another user or session | refused |

A sandboxed process that asks for the plain endpoint gets this one.

**The frontend in the sandbox checks the pipe** before it sends anything: the
label must be low (the sandboxed endpoint's), and the process that created the
instance must be an ordinary process (medium integrity, not restricted, not an
AppContainer) of the same user and session. For an AppContainer to be able to
look at the host's process and token at all, the host adds two entries for *all
application packages* when it starts serving the endpoint:
query-limited-information on its process and query on its token. Nothing more: a
sandboxed process cannot read the host's memory, open its threads or duplicate
its token.

### The contract of a sandboxed connection

The listener that accepted a connection marks it; nothing the client says
changes the mark. The rules are in `crates/tsubame-host/src/sandbox.rs`.

**Requests: an allow-list.** A sandboxed connection may make these and no
others:

* `HELLO`, and `STATUS` (reduced: `connections` is always 0, and neither late
  updates nor the host's confinement are told, so it says nothing about other
  applications);
* typing and converting: `INPUT`, `BACKSPACE`, `SET_READING`, `CANDIDATES`,
  `PHRASES`, `PHRASE_CANDIDATES`, `PHRASE_PAGE`, `COMMIT`, `COMMIT_CHOSEN`,
  `CANCEL`, `SET_LEFT_CONTEXT`, `UNDO_COMMIT`;
* reconverting: `RECONVERT`;
* reading the user's keys: `GET_SETTING` for `keys.preset`, `keys.table` and
  `input.method`, and no other name;
* its own settings: `CONFIGURE` late updates and secure input.

Everything else is answered with error 12, `NotPermitted`, and the connection
stays usable: the user dictionary, learning and its lists, the input history,
suggestions, live conversion, the neural lane's status, `SET_SETTING` whatever
its name, `GET_SETTING` for any other name, and `CONFIGURE` romaji table (the
host applies the user's own table to every connection). **A request or a
setting added later is refused** until someone adds it to the list, with a
test. The host's unit tests classify every request by a `match` without a
catch-all, and every setting the protocol knows by name, so a new request does
not compile there, and a new setting fails a test, until somebody has decided.

**The key table can be read, and no setting changed.** A text service in a
sandbox needs the key table, or keys would do something else in the Start menu's
search box than in every other application. What it tells is a preference: the
preset's name, and the user's own table as they wrote it, comment lines
included. A changed setting would hold for every application, so a sandbox may
change none. A name that is not readable is refused the same way whether or not
such a setting exists. The count of changes that comes with a readable setting
(`generation`) counts changes of the readable settings only, and private mode
does not change how a sandboxed connection converts, so a sandbox is not told
when the user switches private mode on, or that it ended. The input indicator
of a sandboxed application therefore never shows it.

**Paging through a list and reconversion are typing.** The candidate window is
drawn inside the application, so `PHRASE_PAGE` has to work there. It reveals no
more than the first page's kind of thing: the candidates of one reading the
application chose. Its cost is bounded: one list per connection, at most 1,024
candidates and 128 KiB of text, dropped when the reading changes. `RECONVERT`
turns text the application already has into a reading. A commit after it teaches
nothing, like every commit there, and the reading it finds is held to the
sandboxed reading limit.

**No live conversion.** A sandboxed text service types as with live conversion
off: the text converts on Space ([live-conversion.md](live-conversion.md)). Live
conversion runs on one thread of the host that serves every connection, pushes
to clients that may not read, and adapts to how fast the user types elsewhere.
Sandboxed connections could keep that thread busy, or learn from it, so its
requests are refused and its settings are not readable.

**Replies tell texts and their order, nothing else.** An ordinary reply carries,
for each candidate, its cost and, if asked for, the words it is made of, each
with a "known" flag. Those would tell a word of the user's or a learned choice
from the system dictionary's. So every frame to a sandboxed connection passes
through `neutral` in `sandbox.rs`:

* each candidate's cost is its place in the list: 0 for the first, then 1, 2,
  and so on (lower is still better);
* the words of a candidate, when asked for, are one word with the whole reading
  and the whole text, marked known.

The protocol's form is unchanged. What is left is what the user sees: the texts,
their order and the phrases.

**Commits teach nothing.** A commit from a sandboxed connection changes nothing
that is kept: no lesson, no learned word, no renewal of old lessons, no entry in
the input history. Its left context is kept for that connection's next
conversion only. If sandboxes could teach, any Store application, or a web page
that gets code running in a browser's sandbox, could steer the user's
conversions everywhere. The price: corrections the user makes in the Start
menu's search box or a Store application are not remembered.

**No suggestions.** Suggestions come from the input history and the user
dictionary, and a connection that gets them can read the history one prefix at a
time. So the host refuses `CONFIGURE` suggestions, the requests that reveal or
change the history, and `GET_SETTING` for the `suggest.*` settings.

**Limits**, so that sandboxed processes cannot take what typing elsewhere needs:

| Limit | Value |
|---|---|
| Sandboxed connections open at once | 32, in addition to the ordinary ones, whose place they cannot take. Counted once a connection has said something, which is when it is known whose it is; until then a connection is held to the handshake's time limit and the accept pace, with a backstop of 128 |
| Per application (AppContainer package; otherwise process) | 4. A text service opens one per thread with a focused text field |
| New sandboxed connections | 20 per second on average; more are made to wait, not refused |
| Host time per connection | a quarter of a second per second, saved up to one second; every request costs at least 1 ms. A connection in debt is not read until it has earned its next request. What a connection leaves when it closes is handed to the next connection of the same application, so reconnecting does not refill it |
| Host time, all sandboxed connections together | one second per second (one processor's worth), saved up to one second; every request is charged here as well as to its connection. While this share is in debt no sandboxed connection is read |
| Reading | 1,536 bytes (512 kana) |
| Everything else | the protocol's limits, timeouts and the slow-reader rule, as for every connection |

An ordinary connection has no budget and none of its time is counted. The shared
limit is one processor's worth because Windows 11 needs at least two cores, so
beyond a short burst ordinary typing keeps one. The threads that serve sandboxed
connections do not run at a lower operating-system priority: they take locks that
ordinary connections wait for, and a low-priority thread holding such a lock would
make typing elsewhere slower.

What the limits leave: sandboxed applications share their part among themselves,
so a busy one can slow the others down or keep them from connecting; ordinary
applications are not affected. How long a reply takes can hint at how busy the
host is. It does not carry text.

### The model stays out

Nothing of a sandboxed connection reaches the neural lane's
[inference process](#the-inference-process) or a source of late updates, so the
model does not check conversions in sandboxed applications.

The inference process is shared: every ordinary connection's readings and the
text before the cursor pass through it. A sandboxed application that took it
over would read what the user types elsewhere. To serve sandboxed connections
the lane would need an inference process of their own, which never sees an
ordinary connection's text and whose time is charged to their budget. That costs
the model's memory once more, and is not built.

### Files

* **The text service's DLLs** must be readable by AppContainers, or Windows
  cannot load them there. Files under `%ProgramFiles%` inherit read and execute
  for *all application packages*. Nothing else of tsubame needs to be readable
  from a sandbox: the host runs outside it and is reached through its pipe.
* **The user's data directory** (`%LOCALAPPDATA%\tsubame`) gets a medium
  integrity label that forbids reading and writing from below, inherited by
  every file in it. Its access list names only the user, and a low-integrity
  process *is* the user: without the label it could read the files directly,
  whatever the host refuses it. AppContainers are kept out by the access list
  already.

### What the text service does in a sandbox

It claims *immersive support*, without which Windows does not offer it in
AppContainer applications, and works as anywhere else through the sandboxed
endpoint. It never starts a host from inside a sandbox: the host would inherit
the sandbox. If no host is running, a sandboxed application gets direct input
until an ordinary application has started one. A process with a restricted
token gets direct input, decided once; one whose token cannot be read gets it
for as long as that is so.

### On macOS

**No application's sandbox reaches an input method on macOS.** A macOS input
method is a program of its own, which the system starts; applications reach it
through the system's text input services, and their App Sandbox restricts them,
not the input method. So no macOS client of the host is sandboxed in this
section's sense, and tsubame's input method uses the ordinary endpoint.

**Applications in App Sandbox learn and get suggestions** like every other.
Safari, Mail, Notes, TextEdit and every application from the App Store run in
App Sandbox, so Windows' contract would take learning and suggestions away from
most of what a person types
([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)). The input
method cannot tell who made a key it is handed, so this rests on macOS giving it
the keys the user types: CI checks that key events an application makes itself,
through the public ways to do so, do not reach the input method
(`packaging/macos/ci-typing.sh`). tsubame does not promise to keep the input
history from an application the user types into.

While secure input is on (a password field, a terminal's secure keyboard entry),
nothing is composed, learned or sent to the host.

**The input method runs in App Sandbox itself**, which refuses it the host's
socket and the network. It gets its connection from the host's Mach service
([above](#unix-macos-and-linux)). A socket in an app group container is not used:
the group id begins with the Team ID, which this repository does not hold, and
the path under the user's home would not reliably fit in a socket address.

`tsubame-host` opens the sandboxed endpoint on macOS and Linux only when asked
(`--sandboxed-endpoint`), so that its contract can be tested through a real host.

## Messages

Every byte that arrives is treated as hostile, on both ends, even though the
peer has passed the checks above (they say who it is, not that it is correct):

* frames are bounded (64 KiB) and every field has its own limit, checked before
  anything is allocated or copied;
* decoding is strict and total: unknown flags, trailing bytes, invalid UTF-8 and
  out-of-range values are errors, never panics;
* no request names a file or makes the host run anything. What a request can make
  the host write goes to one directory, that of the user's data, chosen when it
  is started;
* every wait has a deadline: the handshake, the rest of a frame once it has
  begun, every reply the host writes, every call a frontend makes;
* the host serves a bounded number of connections, isolates them from each
  other, and survives a panic in one request by closing that connection only.

The limits and timeouts are listed in the
[protocol document](ipc-protocol.md).

**The dictionary** is input too. `Dictionary::open` checks only the header, so
the host runs the full `verify` (checksum and every internal reference) during
warm-up, before it answers any conversion request, and then runs one conversion
under `catch_unwind`. If any of that fails the host stays up in the *failed*
state and answers `EngineUnavailable`; it never converts with a dictionary that
has not been verified, and it does not exit, so that a supervisor does not
restart it in a loop. The parts of `verify` run at the same time on three
threads, so the checks of structure read bytes whose checksum is not confirmed
yet: each part reads only through bounds-checked slices and returns an error
instead of panicking.

The checksum finds damage (a truncated copy, a bad disk), not an attacker:
whoever can write the dictionary file can give it a valid one
([`dict/checksum.rs`](../crates/tsubame-core/src/dict/checksum.rs)). So the file
must be where only an administrator can write, which is so for the Windows
package and for a macOS release.

## The user's data

The host keeps a user dictionary, what it learned from commits and the input
history ([user-data.md](user-data.md)). A process that may connect to the
ordinary endpoint can read and change all of it: `LIST_LESSONS` and
`LIST_HISTORY` return the lists for the settings program, and a connection that
asks for suggestions can read the history a prefix at a time. On Windows and
Linux that gives a connection nothing it did not have, since the files'
permissions already let such a process read them. A process they do not let read
them, at low integrity or in an AppContainer, comes in through the
[sandboxed endpoint](#the-contract-of-a-sandboxed-connection), which refuses all
of it.

**On macOS, a release keeps the user's files from the user's other programs.**
The files are in an app group's container,
`~/Library/Group Containers/<Team ID>.io.github.tattsun.tsubame/`
([user-data.md](user-data.md#where-it-is)). When a program that another team
signed opens a file there, macOS asks the user first. The host claims the group
(`com.apple.security.application-groups`, written into its entitlements when the
release is signed). Requests about the user's data come only through the Mach
service, from the team's programs, and none of those gives what was typed or
taught to another program:

* **The host's own `status` command**, which any program can run, prints counts
  and the data folder, nothing that was typed or taught.
* **No command-line tool is signed by the team.** Whoever runs a program can
  make it print what it reads, so such a tool would hand the lists to every
  program of the user. The tool reaches a development build's host only.
* **The settings app** shows the lists on the screen, to the user.

This does not stop a program the user gave Full Disk Access or lets through the
prompt, a program the user allowed to control the Mac through Accessibility,
root, or whoever gets a backup of the home folder (the input history is kept out
of Time Machine: [user-data.md](user-data.md#backups)). Nor does it hold for a
development build, which keeps its data in
`~/Library/Application Support/tsubame`. A release moves files it finds there
into the container as it starts; what it cannot move stays, and
`tsubame-host status` says so
([user-data.md](user-data.md#moving-from-the-earlier-folder)).

The files are held to the same standard as the socket directory, by code in the
same crate (`tsubame-ipc/src/store`):

* **Unix.** The data directory must be a real directory owned by the user, mode
  `0700` (created so, or narrowed to it). Files are created `0600` through a new
  temporary name with `O_NOFOLLOW`, and renamed into place. A file is opened with
  `O_NOFOLLOW | O_NONBLOCK` and checked *after* opening, on the descriptor: a
  regular file, owned by the user. A symbolic link, a FIFO or somebody else's
  file in its place is not read.
* **Windows.** The directory must be owned by the user's SID (or by the
  Administrators group, the owner Windows gives to what an elevated process
  creates) and gets a protected DACL with a single entry (full control for the
  user's SID, inherited), and a medium integrity label that forbids reading from
  below ([Files](#files)). An elevated host keeps no user data unless it is given
  a directory, so that what is typed into elevated applications and the
  unelevated user's data do not mix in either direction.
* **Both.** Files have size limits that are checked before reading and again
  while reading. Contents are parsed as hostile: the learning file carries a
  checksum and is used whole or not at all, the dictionary file is read line by
  line with every field bounded, and loading happens under `catch_unwind` during
  warm-up, so that a file that breaks the parser costs the user data and not the
  host.

`--user-data-dir` is for tests: give it a folder that only the user can change.

**Secure input.** A frontend marks a connection as being in a place whose text
must not be kept. The host then learns nothing from it, keeps nothing of its
commits, offers no suggestions, not even the system dictionary's, and sends
nothing to the inference process. The host cannot check the mark: it depends on
the frontend saying so.

**The input history** ([suggestions.md](suggestions.md)) is the only user data
that holds whole phrases of what the user *wrote*; what was learned holds single
words and spellings. Sandboxed connections and secure input neither see nor add
to it; `SUGGESTION_STATUS` carries a count only; and a client decodes at most 16
suggestions, each text and reading at most 1,024 bytes.

## The inference process

The host verifies conversions with a small language model
([the lane's README](../crates/tsubame-neural/README.md)). The model's runtime is
llama.cpp: some hundred thousand lines of C and C++ that parse a large file and
are then fed the text in front of the cursor. The host sees every keystroke and
owns the user's data. The two are kept apart: the runtime lives in a process of
its own, `tsubame-infer`, started by the host, or on macOS by launchd as the XPC
service of the host's bundle (`crates/tsubame-ipc/src/worker`,
`crates/tsubame-infer`, `crates/tsubame-host/src/neural.rs`).

**What is being defended.** The threat is that the inference process comes under
someone else's control, through a model file that was replaced or a flaw in the
runtime. Such a process should not be able to keep what it is shown, send it
anywhere, read the user's files, or get the host to do anything. The opposite
direction matters as well: a process that crashes, hangs or answers nonsense must
cost the user the model's opinion and nothing more.

**What it is given.**

* *A pipe to the host, inherited*, as its standard input: one end of a socket
  pair (macOS, Linux), or of a named pipe made for this one process, of which the
  host has opened the only other end before the process exists (Windows). Never
  TCP. On macOS the service makes the socket pair, once the request has come from
  a program signed as the host, and sends the host one end; the host takes it only
  from a service signed as the bundle's inference program, and only if the
  socket's other end is the process XPC connected it to. The host then sends one
  more message, empty, which the service keeps while it serves so that macOS runs
  it at the host's priority
  ([macos-frontend.md](macos-frontend.md#the-inference-process)); it grants
  nothing.
* *The model file, already open, read-only*, as its standard output (macOS: in the
  host's request to the service). It is told no path. It checks the SHA-256 of
  what it was handed against the value compiled into it (from `models.lock`)
  before the runtime sees a byte, and refuses anything else.
* *Nothing else.* No other handle or descriptor, an almost empty environment, a
  working directory that is not the user's, standard error discarded. It gets no
  dictionary, no user dictionary, no learning data, and is not told which
  application is being typed into.

**Which program it is (macOS).** The bundle alone says which program is shown
what is typed. A release's host, and any host that serves the Mach service,
refuses `--infer`, `--model` and `--allow-unconfined-inference` and never starts
an inference program itself. It uses the service only if its signature meets a
requirement built from the bundle: the inference program's identifier, in a
release the team's certificate, and the hash of its code, which signing wrote
into the bundle's `Info.plist` (`TsubameInferCodeHash`; without it the lane stays
off). The service answers only a program signed as the host, takes one request in
its life, and never runs without its sandbox. Each end requires the other to run
as its own user, but not in its own login session: launchd starts an XPC service
in an audit session of its own, and the bundled service is found only in the
host's own bundle.

**What it is told.** Two questions, over and over: "where do you disagree with
this conversion of this reading, given this text before it", and "how would you
continue this". So it does see what is being typed; that is the reason for
everything else in this section. In secure input it is told nothing: the host
sends neither the reading nor the context nor anything derived from them.

**What its answers can do.** They choose among conversions the dictionary could
have produced. The loop that turns answers into a result runs in the host, over
the host's own lattice; a continuation that is not a path through the lattice is
at most *admitted* as a single word, after the host has derived its reading
itself and found it equal to the kana the user typed. So a process under hostile
control can make the first candidate a worse one, or propose a word of its
choosing that reads exactly as what the user typed. It cannot make the host
return text for other kana, write a file, start anything or talk to another
connection. Its messages are decoded as hostile, like a frontend's.

**What is taken away.** As much as each system lets a program take away without
being installed specially. The process checks from inside that what matters most
is in force and refuses to load the model otherwise (state "no sandbox" in
`NEURAL_STATUS`), and the host turns the lane off if the process reports less
than that no file, no socket and no other process can be had.

| | How | What the process can no longer do |
|---|---|---|
| **Windows** | An *AppContainer* of its own without capabilities, a *less privileged* one, its profile deleted before it runs ([below](#the-appcontainer-on-windows)); *process mitigation policies* (no `win32k` calls, no dynamic code, no child processes, no legacy extension points, no images that Microsoft did not sign, none from remote shares or labelled low, system DLLs first, strict handle checks, heap corruption ends it); a *job object* (one process, at most a gigabyte of committed memory, no clipboard, no window handles of others, no desktop or global atoms, killed with the host); an explicit list of two inherited handles; below-normal priority; an access list that lets nobody but SYSTEM open its process or threads | Open the user's files or files every user may read, write anything, make a socket, start a process. It can still read what Windows shares with every less privileged AppContainer, its own files among them, which the process needs to load its DLLs |
| **macOS** | The system's pure-computation sandbox profile, applied to itself (`sandbox_init`) before reading anything; lowered priority; no core dumps; ended by the host if its footprint goes past a gigabyte. In the bundle it is an XPC service signed with the hardened runtime and no entitlements | Open, read, list or examine a file, make a socket, start a process or become another program, look up a Mach service |
| **Linux** | A limit on its data (`RLIMIT_DATA`), no-new-privileges, not dumpable, Landlock (no file-system access, no TCP, no signals or abstract sockets outside itself, as far as the kernel's Landlock goes) and a seccomp filter (no sockets, `open`, `exec`, `fork` or `ptrace`, no changes to a file's mode, times or attributes, limits and scheduling only of itself); lowered priority | Open a file, make a socket, start a process, change another process's limits |

On Linux each mechanism is used if the kernel has it, and `NEURAL_STATUS` reports
which are in force. Without the seccomp filter or no-new-privileges the process
refuses to run, since Landlock alone leaves sockets and other processes open. A
development host can allow it by name (`--allow-unconfined-inference`, which says
so on standard error). The seccomp filter lists the calls that are refused, so a
new system call that does what a listed one does must be added to it.

**Memory.** At most a gigabyte of the process's own memory
(`worker::MEMORY_LIMIT`): committed memory on Windows, a limit of its job;
`RLIMIT_DATA` on Linux, which does not count the read-only mapping of the model;
its footprint on macOS, which the host looks at every 100 ms, since macOS
enforces no such limit itself. Past the limit the process ends or is ended, and
the host starts another, as for any crash. So as not to end another process that
was given the same process id, the host looks only at children it has not reaped
yet, and knows the bundle's service by the moment it started as well.

**The processor only.** The model computes on the CPU. A GPU backend would need
device access that these sandboxes do not give, and on Windows two of the
mitigation policies rule it out: no `win32k` calls, and only DLLs that Microsoft
signed (`MITIGATIONS` in `crates/tsubame-ipc/src/worker/windows.rs`).

**When it fails.** The host talks to the process with a deadline on every message.
No answer in time: the process is killed and another started, after a pause that
doubles with each failure in a row, and from the second failure on only once
somebody types. After a few starts in a row that never did any work the lane stays
off and says so. Throughout, requests are answered by the dictionary at the usual
speed: the request path never waits for the lane.

**The model file** comes with the installer or is fetched by a script the user
runs (`scripts/fetch-model.sh`, `fetch-model.ps1`), from a pinned URL, and is
checked against a pinned SHA-256. The host never downloads anything. The hash is
computed on every start of the inference process; nothing is cached that could
become stale. The hash says that the file is the one tsubame was built for, not
that the model itself is without fault.

### The AppContainer on Windows

**Who makes it, and when.** The engine host, each time it starts an inference
process, and nothing else. Windows starts a process in an AppContainer only if the
AppContainer's profile is registered for the user. So the host registers a profile
without capabilities (`CreateAppContainerProfile`) named
`tsubame.inference.<the host's process id>.<a count>`, creates the worker
suspended, and deletes the profile again (`DeleteAppContainerProfile`) before the
worker runs its first instruction. A profile comes with a folder and a registry
key its AppContainer may write to; deleted before the worker runs, they never
exist for it. If the profile cannot be deleted, the worker is killed before it ran
anything.

**What may be left behind.** A profile stays only if the host is killed between
registering it and deleting it; a host that later gets the same process id
replaces it. The MSI package removes the `tsubame.inference.*` profiles of the
user who installs, upgrades or uninstalls, as that user, and no one else's: an
action that runs as the system account must not act in a user's profile, where the
user could steer it ([installer.md](installer.md#what-runs-elevated)).

**Less privileged than an ordinary AppContainer**
(`PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY`). Windows' access check
then ignores entries for *all application packages* (`S-1-15-2-1`), which many
objects of the system carry and which the host's endpoint for sandboxed
applications grants. Only entries for *all restricted application packages*
(`S-1-15-2-2`) or for the worker's own SID count.

**No network.** An AppContainer without the network capabilities cannot connect to
anything: Windows' network isolation sees to that. A less privileged one does not get
that far, because Windows' sockets library does not start in it. A test checks this,
but Microsoft does not document it.

**No privilege, no installer.** Starting a process in an AppContainer needs no
privilege, so the ordinary host and the host of elevated applications do the same
thing, and both workers are low-box processes at low integrity. The host must be
able to open its own token, as every program that UAC starts can: Windows makes
the AppContainer's token from it.

**When Windows will not make it** (a policy without AppContainers, a Windows older
than the attributes, a profile that cannot be registered or deleted),
`Worker::spawn` returns `worker::Unconfinable`; the lane is off with "the inference
process could not be confined" in `NEURAL_STATUS` and in the log, and is not
retried until the host restarts. There is no fallback to a weaker sandbox. The
same holds if the worker finds from inside that the AppContainer, one of the
policies it can ask about or the job is missing. Windows 10 version 1709 or later
is needed for every policy used.

**The pipe and the file.** The worker opens neither: the host creates the private
pipe, opens its other end itself before the process exists, and hands that end
over by inheritance, together with the model file it opened. The pipe has one
instance, connected before the worker existed, so there is no peer to check.

**Who may open the worker.** The worker holds what is being typed in its memory,
and its low integrity protects it from nothing above it. Windows' default access
list would let every program of the user open it, that of an elevated host too. So
the host creates the worker's process and first thread with an access list of its
own, `D:P(A;;GA;;;SY)(A;;RC;;;OW)` (SYSTEM only; the owner may read the list and
not change it), and makes the same list the default of the worker's token before
it runs, so that every thread and object the worker makes later gets it too. The
host uses the handles it got from creating the process.

## Logging

Nothing typed is ever logged. The host does not rely on discipline at each log
statement for that, and does not distinguish build profiles:

* once it runs, the host logs only values of one type, `Event`, whose variants
  hold counters, process ids, state names, fixed strings and, in a few, what
  went wrong with a file or a service, or a service's name. There is no variant
  for typed or converted text. A host that cannot start prints why;
* every protocol type prints its text fields as `<N bytes>` under `Debug`, so a
  stray `{:?}` in a log line or panic message cannot leak either;
* the panic hook prints the location of a panic and not its message;
* a test types recognisable strings through a real host process and searches its
  whole log; another searches every event of a host that also sends late updates.

The client library logs nothing at all, nor does the inference process: its
standard error is the null device, and the runtime's own log lines are dropped.

Crash dumps taken by the operating system contain process memory, and so may
contain what was being typed ([user-data.md](user-data.md#crash-reports)).

## The host's own confinement

*Windows; macOS is [below](#the-hosts-own-sandbox-on-macos).* The host holds
everything the user types and the user's data, and the ordinary host also serves
sandboxed applications. As it starts, before it opens the user's data or serves
anyone, `tsubame-host serve` gives up what it does not need
(`crates/tsubame-ipc/src/confine`):

| What | How | What it takes away |
|---|---|---|
| Privileges | `AdjustTokenPrivileges` with `SE_PRIVILEGE_REMOVED`, for every privilege of the token except `SeChangeNotifyPrivilege` | For an elevated host: debugging any process, reading and writing any file past its access list, taking ownership, loading drivers, impersonating any token handed to it. Removed, not disabled: nothing in the process can enable them again |
| No dynamic code | `ProcessDynamicCodePolicy`: `ProhibitDynamicCode` | No memory can be made executable and no code page writable: code that was not in an image file on disk cannot run |
| No extension points | `ProcessExtensionPointDisablePolicy` | AppInit DLLs, Winsock layered service providers, global window hooks and legacy input methods are not loaded into it |
| No remote or low-labelled images | `ProcessImageLoadPolicy`: `NoRemoteImages`, `NoLowMandatoryLabelImages` | No DLL from a share on another machine, nor one written by a sandboxed process |
| System32 first | `ProcessImageLoadPolicy`: `PreferSystem32Images` | A DLL is looked for in the system directory before the program's own |
| Strict handle checks | `ProcessStrictHandleCheckPolicy`: raise an exception on an invalid handle, permanently | A handle that is not valid ends the process instead of failing quietly |
| Microsoft-signed images only | `ProcessSignaturePolicy`: `MicrosoftSignedOnly` | No DLL loads that Microsoft did not sign. The host imports only Windows' own DLLs (`scripts/check-pe-imports.py`) |

Not taken, and why:

* **Child processes stay allowed.** The host starts the inference process, which
  gets far less again.
* **The `win32k` lockdown** cannot be taken by a process that has loaded `user32`,
  which Windows' own DLLs load into the host.
* **The heap policy**: Windows ends a 64-bit process on heap corruption already.

Before the strict handle checks, the host sets standard handles that are not open
in it to null: a program started without them can find values there that lead
nowhere, and using one would now end the process.

The host works without the privileges: it impersonates a client only at the
identification level, sets owners and labels only to the user and to its own
integrity level or below, and making the worker's AppContainer and job needs none.

**Checked from inside, reported in `STATUS`.** After the last step the host reads
each of them back (`GetTokenInformation`, `GetProcessMitigationPolicy`) and reports
what is in force, not what it asked for: in its log (`confined: ...`), in `STATUS`
on a connection of protocol version 13 ([ipc-protocol.md](ipc-protocol.md#replies)),
and in `tsubame-host status`. A Windows host where a step did not take still runs:
a host that cannot convert protects nothing. The Windows tests fail on it. A
sandboxed connection is not told.

**What it does not change.** An elevated host is still in the Administrators group
and may open what that group may: Windows does not let a process drop it. Code that
does run in the host has the user's rights. The policies make a flaw harder to turn
into such code; they are no boundary against code that is already running.

On Linux nothing is taken away, and `STATUS` says so with zeros.

### The host's own sandbox on macOS

As it starts, before it opens the user's data or serves anyone, the macOS host
applies a sandbox profile to itself (`sandbox_init` with `PROFILE` in
`crates/tsubame-ipc/src/confine/macos.rs`). The profile allows by default and
refuses:

* **IP networking**, both ways, the loopback interface included, and the system's
  name resolver, by its socket and its Mach service;
* **starting programs**: no `exec` and no `fork`. The host starts none in a bundle
  (launchd starts the inference service);
* **other programs' help with the same**: no Apple events, no opening of
  applications or documents through Launch Services, no launchd job of its own,
  and none of the Mach services of Launch Services or of the system's URL
  downloads.

Everything else stays: the host's files and the user's, its Unix sockets, the Mach
service it serves and the ones it looks up. Where the user's data is (the app
group's container) is asked of the system before the sandbox.

**When.** A sandbox is inherited by every process started inside it, and inside one
the inference program could not apply its own
([macos-frontend.md](macos-frontend.md#why-the-host-is-not-in-app-sandbox)). A
release's host, and any host that serves the Mach service, start no program of
their own, so they always apply it, and exit with status 1 if it did not take. A
development host that starts its inference program itself applies none; one that
starts no program applies it, and still runs if it did not take.

**Checked from inside, reported in `STATUS`.** After the call the host asks the
kernel whether it is sandboxed, and reports the bit (256 in `STATUS_PROTECTIONS`,
[ipc-protocol.md](ipc-protocol.md#replies)) as held only if the call applied this
profile and the kernel says so. Its log says `confined: no IP networking`, and
`tsubame-host status` shows `protections no IP networking` where the host answers
more than the status.

**What it does not change.** Code that does run in the host still has the user's
rights apart from the above: their files, the user's data among them, and most of
the system's services. App Sandbox would take more, but a host in it may neither
read the inference service's memory nor end it, which the memory limit and the end
of a process that stopped answering need.

## Starting the host

A frontend may start the host when none is running (`Supervisor`, `Link`). Since
the frontend lives inside somebody else's application and the host outlives it:

* on Windows the host is created with handle inheritance switched off, so it holds
  none of the application's files, pipes or sockets. On Unix it keeps those that
  the application opened without close-on-exec;
* it starts in its own directory, in its own process group, without a console
  window;
* the program is named by an absolute path and nothing is searched for;
* it is never started when the endpoint is untrusted or the process is forbidden
  from using a host, and starts are rate-limited so that a host that dies at once
  is not restarted in a tight loop.

On macOS launchd starts the installed host, never a frontend
([macos-frontend.md](macos-frontend.md#the-launchd-agent)).

### What a host that keeps to its bundle takes from whoever starts it

Any program of the user can start the host program, with options and an environment
of its choosing, and change those of the user's launchd jobs. So a macOS release's
host, and a host of any build that serves a Mach service, take nothing from whoever
starts them that would choose what they read, where they keep the user's data, or
what is shown what is typed (`anchored` in `crates/tsubame-host/src/main.rs`):

* **Options.** They refuse `--infer`, `--model`, `--allow-unconfined-inference`,
  `--dict` and `--user-data-dir`, and exit with status 2 before anything is read or
  made.
* **Environment.** Their home folder is the account's, from the user database,
  whatever `HOME` said; `TSUBAME_DICT` and `CFFIXED_USER_HOME` are dropped, first
  thing, before the process has a second thread. The socket folder is the system's
  per-user temporary folder (`confstr`), not `TMPDIR`.
* **The dictionary** is the one in the bundle's `Contents/Resources`, and no other:
  a host outside a bundle does not start.
* **No program of its own.** The inference program is the bundle's XPC service,
  which launchd starts.
* **Its sandbox** ([above](#the-hosts-own-sandbox-on-macos)) always applies, and if
  it did not take the host does not serve.

**A release serves only from its installed bundle**
(`tsubame_host::installed_bundle`). macOS checks the program's own code as it runs
it, not the rest of the bundle's seal each time the host starts. So the host checks
who could have changed the rest: the bundle, every folder above it, the program,
`Info.plist`, `MacOS`, `Resources`, the dictionary and, where present, the models'
folder and `XPCServices` must be owned by root, writable by nobody else, and none of
them a symbolic link. The installer puts the bundle in `/Library/Input Methods` that
way ([macos-installer.md](macos-installer.md)); a copy anywhere else exits with
status 1 and says why. Checking the seal itself at each start would read every file
of the bundle, the model among them; ownership covers the same ground, since only an
administrator can change a file that root owns and nobody else may write. A
development build has no such requirement.

## Known limits

tsubame does not protect against:

* **A program that runs as the user with the user's ordinary rights.** On Windows
  and Linux it can read what is typed and the user's files, with or without tsubame.
  On macOS a release keeps to what macOS protects
  ([The rule](#the-rule), [The user's data](#the-users-data)).
* **An administrator, root, or somebody with the disk or a backup.** The user's data
  is protected by the file system's permissions. Only the input history on Windows is
  encrypted, which keeps it from somebody with the disk or a copy, not from an
  administrator's program while the user is signed in
  ([user-data.md](user-data.md#encryption)).
* **Being kept from converting.** Another user of a Windows machine, or a less
  privileged program, can block the host's endpoint
  ([Name squatting](#name-squatting)), and sandboxed applications can get in each
  other's way. It is detected, not prevented; the keys then reach the application as
  typed.
* **Guesses by sandboxed applications (Windows).** An application in a sandbox can
  find out, one reading at a time, whether the user has a word for it. Do not
  register as a word what a Store application must not find out.
* **A memory-safety bug on the path of a sandboxed request (Windows)** would reach
  the user's ordinary host ([One host, two ways in](#one-host-two-ways-in)).
* **A model or runtime under hostile control.** The inference process sees what is
  typed, outside secure input. Its sandbox is what stands between that and anything
  else. It can also make conversions worse or propose words that read as what was
  typed.
* **Fields that do not say they are secret.** Secure input depends on the application
  marking the field, and on the frontend passing it on
  ([windows-frontend.md](windows-frontend.md#password-and-private-fields)).
* **Crash dumps**, which may contain what was being typed or learned
  ([user-data.md](user-data.md#crash-reports)).
* **A changed dictionary file.** Whoever can write it can decide what conversions say
  or make the host stop. In the Windows package and in a macOS release that takes an
  administrator.
* **Impostors of a development build (macOS).** Its host tells its clients by
  identifier only. A development build is not for release, and `check-release.sh`
  refuses it.

Corrections made in sandboxed applications on Windows are not learned, and the model
does not check conversions there.

## What is tested, and where

`cargo test` runs the Rust tests on Linux, macOS and Windows, each where it applies;
CI runs the scripts and the probe. Tests as a second user run the test binary again
as another account, and are skipped unless `TSUBAME_TEST_SUDO=1` is set, as it is
in CI; tests at another integrity level run it again with a copy of the process
token at a lowered level.

| What | Where |
|---|---|
| Protocol, limits, strict decoding, a deterministic mutation test | `tsubame-ipc`'s unit tests, `tests/fuzz_seeds.rs` |
| Who gets in on Unix: modes, symbolic links, a stale or deleted socket, the lock, a second user, long paths | `tsubame-ipc/tests/access_unix.rs` |
| Who gets in on Windows: descriptors, integrity levels, restricted tokens, a pipe somebody else made, the sandboxed pipe, the user's data files | `tsubame-ipc/tests/access_windows.rs` |
| The Mach service: both ends' checks, code signing requirements met and unmet, a job killed and started again, impostors | `tsubame-ipc/tests/service_macos.rs`, `tsubame-host/tests/launchd.rs`, `packaging/macos/ci-typing.sh` |
| A socket that answers its status alone | `tsubame-host/tests/status_only.rs`, `packaging/macos/ci-settings.sh` |
| Malformed, stalling and silent peers; a dead or lying host | `tsubame-host/tests/hostile.rs`, `tsubame-ipc/tests/client.rs` |
| The sandboxed contract through a real host, with hostile clients and a long random session that must change nothing | `tsubame-host/tests/sandboxed.rs`, `tests/sandboxed_hostile.rs` |
| The user's data through the host: learning, secure input, clearing, damaged files, nothing of it in the log | `tsubame-host/tests/userdata.rs`, `tests/process.rs` |
| The inference process's restrictions, tried from inside and from outside; its memory limit; a worker that is killed | `tsubame-ipc/tests/worker.rs`, `packaging/macos/check-inference.sh` |
| The lane with a stand-in for the inference program that crashes, hangs and lies; secure input sends nothing | `tsubame-host/tests/neural.rs` |
| The host's own confinement, from inside and from outside | `tsubame-host/tests/process.rs`, `tsubame-ipc/tests/confine_macos.rs` |
| A release's refused options, its bundle and its dictionary | `packaging/macos/check-release-host.sh` |
| The installed text service, typed through in an ordinary program, elevated, in an AppContainer and at low integrity | `tsubame-tsf-probe`, in the Windows workflow |

No automatic test covers a second login session, a second user of a Windows machine, a
real Store application, the Start menu's search box or Settings (the probe runs in an
AppContainer of its own), or a power failure in the middle of a write.

## Fuzzing

`fuzz/` holds libFuzzer targets for the request decoder, the reply decoder and the
frame splitter of the protocol, and for the same three of the messages between the host
and the inference process (`wire_request`, `wire_reply`, `wire_frames`). Another,
`sandboxed_session`, runs a whole host in the fuzzing process and sends it request
sequences through the endpoint for sandboxed processes, checking the rules of
[Sandboxed processes](#sandboxed-processes) after every input. They run on a schedule
and on demand in CI (the `Fuzz` workflow) and by hand:

```
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
```

[`fuzz/README.md`](../fuzz/README.md) lists all targets.
