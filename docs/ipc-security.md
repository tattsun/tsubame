# Security of the engine host and its IPC

The engine host sees everything the user types into every application,
passwords typed into ordinary text fields included, and hands text back
that those applications insert. This document says who is allowed to talk
to it, how that is enforced on each operating system, what is tested, and
where the gaps are. The wire format is in [ipc-protocol.md](ipc-protocol.md);
the code is in `crates/tsubame-ipc/src/transport` and `crates/tsubame-host`.
Since the host verifies conversions with a language model, there is a
second process to describe: [the inference process](#the-inference-process),
which the host starts and trusts with as little as it can.

**Review status.** This design and its implementation were written by an AI
model, and the checking described here (the tests, the fuzzing, a second
reading of the code) was also done by AI models. No human security reviewer
has examined it yet. Treat it as a careful first version awaiting that
review, not as an audited one.

## The rule

**A frontend and a host talk to each other only if they are the same user
in the same login session.** On Windows they must also be of the same
*integrity class* (below), with one exception made on purpose: sandboxed
processes reach the user's ordinary host through an endpoint of their own,
where they may do less ([Sandboxed processes](#sandboxed-processes)).

Both ends enforce it, because either end can be the impostor:

* a host must not answer a stranger, who would learn what the dictionary
  and (later) the user's history contain, and could feed the host hostile
  input;
* a frontend must not send keystrokes to a fake host, and must not insert
  what a fake host tells it to.

An endpoint that exists but fails the checks is reported as *untrusted*. It
is never used, never repaired and never silently replaced: the host exits
with its own status code (4) and the frontend's supervisor stops trying to
start a host and reports that it is blocked. The outcome of an attack on
the endpoint is that conversion is unavailable, and the frontend passes
keys through; it is not that somebody else reads them.

What the rule does **not** try to stop: another process of the same user,
in the same session, at the same privilege level. Such a process can
already read the frontend's memory, inject into the host or install a
keyboard hook; neither operating system treats it as a different
principal, and pretending otherwise would be decoration. The one place
where two processes of the same user *are* different principals is
privilege level, which is what integrity classes on Windows are about.

**Except on macOS, at the Mach service.** There a program of the user is a
different principal in one respect: it cannot read what is typed into
other programs until the user grants it Input Monitoring. tsubame's input
method sees every key typed while it is selected, so a program that took
the host's place would get those keys without asking (security review of
2026-12-16, M1). So the two ends of the Mach service check each other's
code signature: the host accepts only tsubame's input method and its own
`status` command, and the input method accepts only tsubame's host. A
release checks the team that signed them; a development build checks
identifiers, and the input method also the hash of the host's code that
was signed into the bundle. The bundle and the agent's property list are
installed where only an administrator can change them
([macos-frontend.md](macos-frontend.md#signing)). The rest holds there as
everywhere: a program of the user may still connect to the socket, and
read the user's files.

There is no network code in the engine, the host, the text service or the
settings program; the one program of tsubame that connects is the updater,
which speaks to GitHub and not this protocol
([updater.md](updater.md#one-program-the-only-one-on-the-network)). The
transports are local by
construction: a Unix domain socket has no address another machine can
reach, and the Windows pipe is created with `PIPE_REJECT_REMOTE_CLIENTS`.
(llama.cpp, which the inference process is built from, is compiled without
its download and server code; and that process is the one that is forbidden
to create sockets at all, where the system lets it be.) On macOS, where the
host is not sandboxed, CI also types through the bundle's host under a
profile that refuses IP networking and fails on any refusal of it
([macos-frontend.md](macos-frontend.md#what-ci-checks)); the import check
alone cannot tell a TCP socket from the Unix sockets the host uses.

## Unix: macOS and Linux

**Where.** `<base>/tsubame-<uid>[-<session>]/host.sock`, with `host.lock`
beside it. `<base>` is the per-user temporary directory on macOS
(`confstr(_CS_DARWIN_USER_TEMP_DIR)`), `$XDG_RUNTIME_DIR` on Linux, and
`/tmp` if neither exists.

**How long the path may be.** Both ends give the path to the system in a
`sockaddr_un`, whose `sun_path` holds 104 bytes on macOS and 108 on Linux,
the terminating NUL included. A longer path is refused by both ends before
anything is created (`InvalidEndpoint`): such a host does not start, and a
host that was to serve the sandboxed endpoint too serves its ordinary one
and says why in its log, without trying again. On macOS the per-user
temporary directory alone is 49 bytes in its usual form
(`/var/folders/xx/<30 characters>/T/`). The directory below it adds
`tsubame-<uid>-<session>/`, 19 bytes for user id 501 and a six-digit
session, and the socket's name `host.sock` or `sandboxed-host.sock`: 77
and 87 bytes, and 98 for the longer one even with a ten-digit user id
and session. An instance name adds its length and a dash. On macOS the
sandboxed endpoint has room for about 15 characters of it, the ordinary
one for all 24. This is why the tests put their directories under `/tmp`
on macOS: under the temporary directory, the test rigs' sandboxed sockets
came to about 108 bytes, so the host never opened them (TSU-71).

**The directory** must be a real directory (a symbolic link in its place
is itself the finding and is not followed), owned by the user, with no
permission bits for anyone else. The host creates it with mode 0700 if it
is missing. Both ends check it every time. A directory that fails is not
fixed up: whoever made it that way may already have put something inside.

**The socket** is created with mode 0600. Whatever is at its path must be
a socket owned by the user; anything else is refused and left alone.

**One host.** The host holds an exclusive `flock` on `host.lock` for its
whole life; the kernel releases it when the process dies, however it dies.
A second host fails to get the lock and exits (status 3). A socket file
left behind by a host that crashed is removed only by a host that holds
the lock, and only if it is a socket owned by the user.

**A socket is a file, and files get deleted.** The cleaners of temporary
directories remove what has not been used for some days, and a listening
socket does not count as used. A host without its socket file cannot be
found by any frontend, while its lock keeps the next host from starting.
So every ten minutes the host marks its socket, its lock and their
directory as used, and checks that the socket's name still leads to its
own socket (same device and inode). If it does not, the host closes its
connections and exits, which frees the lock; the frontends reconnect to
the host that is started next. A host that exits removes the socket file
only if it is still its own. Whether this is enough to keep the macOS
cleaner away has not been observed over days; the check is there for the
case that it is not.

**Peer credentials.** The path checks are a first line. The authoritative
check is the kernel's record of who is on the other end, read by both
ends on every connection before a single byte is exchanged:

* Linux: `SO_PEERCRED` (user id, process id), and the audit session id of
  that process from `/proc/<pid>/sessionid`;
* macOS: `LOCAL_PEERTOKEN`, the peer's audit token, which carries the
  effective user id and the audit session id directly.

The peer must have the same user id and the same session id. So even if
the permissions were wrong, or a directory under `/tmp` were swapped
between the check and the connect, a host run by someone else gets nothing
from a frontend, and a frontend run by someone else gets nothing from the
host.

*What a session is.* On macOS, the audit session: one per login (the
graphical login, each SSH login). On Linux, the audit session where the
kernel assigns one. A Linux system without audit support reports none;
there all sessions of a user share one host. Linux is a development
platform for tsubame, not a product target.

**Signals.** On macOS the client sets `SO_NOSIGPIPE`, so that a host that
has died cannot kill a frontend through `SIGPIPE`.

**Connecting never waits for the host.** Linux makes a connecting process
wait while the listener's queue is full, which is what a host that has
stopped accepting looks like. The frontend connects without blocking and
gives up at its deadline. macOS refuses such a connection at once.

**On macOS, also a Mach service.** tsubame's input method runs in App
Sandbox, which refuses it the socket. The host started by the launchd
agent also serves the Mach service the agent's job declares
(`--mach-service`). The input method looks it up and gets one end of a new
socket pair; the host keeps the other as if it had accepted it. Both
check that the other process is the same user in the same audit session
(`xpc_connection_get_euid`, `xpc_connection_get_asid`) before anything
else, the version of the exchange included, and have XPC check its code
signature (`xpc_connection_set_peer_code_signing_requirement`, with the
requirements in `crates/tsubame-ipc/src/transport/signing.rs`; see [The
rule](#the-rule)). The input method then checks the socket's other end
with `LOCAL_PEERTOKEN` as above, and that it is the very process whose
signature was checked (its process id against the reply's), so a host
cannot pass on a socket it was given by another program. A sender that
fails the signature check gets no answer at all: XPC drops its messages,
and the host logs one refusal for a run of them. The host
also refuses its own inference process, by its process id, at the service
and at the socket: that process is a child of the host, so it has the
same user and audit session, and the Mach bootstrap port survives `exec`.
Its sandbox already refuses it the lookup (tried from inside on CI); this
holds if that ever changes. The id cannot be another process's: the host
has not reaped the child while the id is on its list. The same protocol and rules follow. Details,
and what CI checks: [macos-frontend.md](macos-frontend.md#how-the-input-method-reaches-the-host).

## Windows

**Where.** `\\.\pipe\tsubame-host-<user SID>-<session id>-<m|h>`. The name
separates users, sessions and integrity classes so that two legitimate
hosts never collide. (The user's ordinary host also serves a third pipe,
ending in `-s`, for sandboxed processes; it is described in [Sandboxed
processes](#sandboxed-processes). Everything in this section is about the
other two.) It protects nothing: any process may ask for any pipe
name. Everything below is what does the protecting.

**The host creates the pipe with:**

* `FILE_FLAG_FIRST_PIPE_INSTANCE`, so creation *fails* if a pipe of that
  name already exists, instead of quietly adding an instance to somebody
  else's pipe. On that failure the host checks the existing pipe exactly
  as a frontend would and exits with "already running" or "untrusted".
* An explicit security descriptor,
  `O:<user>D:P(A;;0x12019f;;;<user>)S:(ML;;NWNR;;;<ME|HI>)`:
  * owner: the user (not the Administrators group, which is the default
    owner for an elevated process);
  * a protected DACL with one entry, read and write for the user. Nobody
    else is listed: not other users, not services, not `Everyone`, not
    application packages;
  * a mandatory label at the host's own integrity level with *no-write-up
    and no-read-up*. This is what keeps out less privileged processes of
    the **same** user, which the DACL cannot tell apart. It keeps them from
    opening the pipe at all, not only for reading and writing: an open with
    nothing but the rights to read the pipe's attributes or its access list
    (which would connect all the same, and hold one of the host's places
    for connections) is refused too, as the access tests show.
* `PIPE_REJECT_REMOTE_CLIENTS`.

The host always has an instance of the pipe waiting (it creates the next
one before it hands a connected one to a worker, and if it cannot create
one it turns the client away and keeps the instance it has), so the name
never becomes free while the host lives. Creating further instances needs
`FILE_CREATE_PIPE_INSTANCE`, which the descriptor gives to the user only,
and which the label denies to lower integrity levels because it is a write
right.

**The host checks each client** by impersonating it just long enough to
read its token (`ImpersonateNamedPipeClient`, open the thread token,
`RevertToSelf`) and requiring the same user SID, the same session id and
the same integrity class. Windows permits impersonation only after data
has been read from the pipe, so the check runs on the client's first
bytes: nothing the client sent is handed to the protocol layer before it
has passed, and the host writes nothing to a client it has not identified.
If `RevertToSelf` ever fails the host aborts, because the thread would
otherwise continue with the client's identity.

**A frontend checks the pipe** it has opened before sending anything:

* the server is in the same session (`GetNamedPipeServerSessionId`);
* the pipe's owner is the user;
* the pipe carries an integrity label, and it is in the frontend's own
  integrity class (a pipe without a label is refused: a host always sets
  one);
* the process that created the pipe instance
  (`GetNamedPipeServerProcessId`) can be opened, and its token shows the
  same user, the same session and the same integrity class.

The last check covers what the descriptor cannot express. A process that
sandboxes itself with a restricted token can still run at medium integrity,
and could then create a pipe with the right owner and the right label; its
own token gives it away. It is a second line and not a proof: a process id
names whoever holds it now, so a squatter that creates the pipe, hands it
to a child and exits could wait for its id to be given to an ordinary
process of the same user.

**Impersonation of the frontend.** A pipe server can impersonate its
clients; a frontend that connected to a hostile server would lend it its
identity. The frontend therefore opens the pipe with
`SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`: a server can find out
who the frontend is, which the real host needs, but cannot act as it.

### Name squatting

Anyone on the machine can create `\\.\pipe\tsubame-host-...` before the
host does. What happens then:

| Who created the pipe | Host | Frontend |
|---|---|---|
| Another user | Fails to create the first instance; the owner check fails; exits "untrusted" | Owner check fails (or the open is denied); "untrusted", sends nothing |
| The same user, lower integrity (a sandboxed process) | As above, by the label | The label is below the frontend's class; "untrusted". A process cannot label an object above its own level, so it cannot forge this |
| The same user, same integrity level, restricted token | As above, by the server process's token | The server process is not of the frontend's class; "untrusted" (but see the limit of that check above) |
| The same user, higher integrity (an elevated process) | As above, by the server process's token | The server process is not of the frontend's class, or cannot be opened at all; "untrusted" |
| The same user, same integrity | Indistinguishable from a real host | Indistinguishable. Not a boundary; see "The rule" |

So squatting is a denial of service that is detected and reported, never a
way to read keystrokes across a boundary.

### Sandboxed and elevated processes

A text service DLL is loaded into every process the user types into. Those
processes are not all equally trusted, and the mandatory integrity level is
how Windows says so. tsubame sorts every process into one of four classes
(`integrity_class()`):

| Process | Class | Can it use a host? |
|---|---|---|
| Ordinary desktop application (medium integrity) | Normal | **Yes**, the user's ordinary host (`...-m`) |
| Elevated through UAC, or an administrator with UAC off (high integrity) | Elevated | **Only a host that is itself elevated** (`...-h`), never the ordinary one |
| AppContainer (Store/UWP applications, the Start menu's search, Settings), low or untrusted integrity (browser sandboxes, Protected Mode) | Sandboxed | **Only through the sandboxed endpoint** (`...-s`) of the user's ordinary host, under a stricter contract: see [Sandboxed processes](#sandboxed-processes) |
| A restricted token, at any level | Sandboxed | **No** |
| System integrity and service accounts (the logon screen, services) | System | **No** |
| Another user, another session, another machine | | **No** |

**Why elevated processes do not use the ordinary host.** The ordinary host
runs at medium integrity, where any program the user runs can tamper with
it. If elevated applications used it, everything typed into an elevated
window would flow down to a process that unelevated code controls, and
text chosen by that process would flow up into the elevated application.
Windows goes to some length (UIPI) to keep unelevated code from observing
or driving elevated windows; an input method must not tunnel under that.
So an elevated frontend computes a different pipe name, refuses a pipe
whose label is not high, and the ordinary host in turn refuses a client
whose token is not medium (a more privileged process *can* open a medium
pipe; Windows does not stop that direction). The elevated host is a second
process, started by the elevated frontend, with the elevated token. For
that to be safe the host program and its dictionary must be installed
where unelevated code cannot replace them (under `Program Files`); a
per-user install directory would turn the frontend's "start the host" into
an elevation of privilege. That is a requirement on the installer: the MSI
package's directory is fixed to Program Files and cannot be changed, and
its elevated actions check it
([installer.md](installer.md#what-runs-elevated)); `install.ps1` has a
fixed one there too.

**Why sandboxed processes do not use the ordinary pipe.** A low-integrity
or AppContainer process is one that Windows, or the application itself, has
decided not to trust with the user's data. On the ordinary pipe it would be
a client like any other: it could read the user dictionary, switch learning
off and teach the converter. Two independent mechanisms keep it out of that
pipe: the DACL names only the user, and an AppContainer token also needs
an entry for its package (or for `ALL APPLICATION PACKAGES`) to be granted
anything; and the label denies every process below the host's level.
Sandboxed processes get a way in of their own, with a contract made for
them: [Sandboxed processes](#sandboxed-processes).

**System processes** (the logon screen, the secure desktop, services) are
refused because a per-user host must not be reachable from, or started by,
a context that is not the user's.

## Sandboxed processes

*Windows. Added with TSU-15. Written and checked by an AI model; no person
has reviewed it. What a reviewer should look at first is at the end of this
section.*

tsubame must work where people type, and some of the places people type
most are sandboxed: the Start menu's search box, Settings and Store
applications run in AppContainers; some browsers' sandboxes and older
programs' protected modes run at low integrity. Microsoft's input method and
Google Japanese Input work there, with the user's dictionary and history, so
tsubame must too. That means letting code Windows has decided not to trust
talk to a process that holds the user's data.

### B, not C

Two designs were weighed:

* **B. A second way into the user's ordinary host**, which serves the
  sandboxed connections under a stricter contract;
* **C. A second host at low integrity** for sandboxed connections only,
  started by the ordinary one.

**B is built.** The reasons:

* *C cannot protect what the requirement exposes.* "The same conversions,
  user dictionary and learning included" puts the user's data into
  whichever process serves the sandbox. C would hold a copy of it at low
  integrity, kept current through a channel from the ordinary host: more
  code to write and to fuzz, and a second thing the ordinary host parses.
* *What a sandboxed client reaches in B is safe Rust:* the frame splitter
  and decoder (fuzzed since the first version), the request handling and
  the converter, with its stage of special candidates (number forms,
  dates, a calculator held to 64 characters and 16 levels of nesting,
  postal codes, symbols). The `unsafe` on that path maps the dictionary,
  which was verified before the first conversion, and reads the clock
  (below). The model's runtime (C++) is in another process, and sandboxed
  connections do not reach it at all (below).
* *Mozc ships B*, without even marking the connections as untrusted, and
  with a converter in C++.

**What an attacker inside a sandbox gains:**

| | Under B (built) | Under C |
|---|---|---|
| No bug in tsubame | Conversions of readings of its choice, with the user's dictionary and lessons applied: it can test guesses ("does this user have a word for this reading?", "was this conversion corrected?") one reading at a time, slowed by the limits below, as it can with Microsoft's input method and Google Japanese Input. Only from the texts and their order: replies carry nothing else that tells a word of the user's or a learned choice from the system dictionary's ([below](#the-contract-of-a-sandboxed-connection)). No list of anything. The ability to make the host busy within its share. | The same |
| A memory-safety bug on the sandboxed request path | Full control of the user's ordinary host: everything typed in every ordinary application, the user's data, and whatever a medium-integrity process of the user can do (the network, the user's files). **A sandbox escape.** The host's own confinement ([below](#the-hosts-own-confinement)) makes the bug harder to turn into code of the attacker's choice (no code can be made at run time, no DLL but Microsoft's can be loaded) and leaves it no privileges; it does not change what code that does run in the host can reach | A low-integrity process holding a copy of the user dictionary and lessons, and what is typed in other sandboxed applications |

The bet B makes is that the path stays memory-safe. **If C++, or new
`unsafe` code that handles what a request carries (its bytes, or anything
computed from them), ever lands on the path a sandboxed request takes, C
becomes necessary.** One `unsafe` call is on that path without being
that: since the special conversions, converting a date word such as
きょう asks the operating system for the local time (`GetLocalTime` on
Windows, in `crates/tsubame-ipc/src/clock.rs`). A request decides only
whether it is called; nothing it carries reaches the call, which fills a
structure of fixed size. That has to stay so. The listener, the gate and the "sandboxed" mark on the
connection are what C needs as well; moving them into a second process is
the smaller step that remains.

#### When C becomes required

The path a sandboxed request takes is: the pipe's reader and the frame
splitter (`tsubame-ipc`, `transport` and `proto::frame`), the decoder
(`proto::codec`), the connection's handling of the request
(`tsubame-host`, `conn.rs` and `sandbox.rs`), the romaji composer and the
converter with its special candidates (`tsubame-core`), and the encoder of
the reply. Today all of it is safe Rust, the standard library aside, and
its one dependency outside the workspace is `memmap2`, which maps the
dictionary once, before the first request. C is required, before the
change is merged, when any of these becomes true:

1. **Code that is not memory-safe handles what a sandboxed request
   carries**, or anything computed from it (its bytes, a reading, the
   text of a `RECONVERT`, a key table it reads): C or C++ (a converter
   library, the model's runtime called from the host's process), or new
   `unsafe` Rust of tsubame's (a faster decoder, a parser that indexes
   without bounds checks, a call into the operating system that is given
   such data).
2. **A dependency is added to that path** (a crate the decoder, the
   connection or the converter uses for what a request carries) that has
   `unsafe` code of its own on the data it is handed. A crate that only
   ever sees what the host itself made is not this.
3. **The neural lane serves sandboxed connections** in a way that hands
   back to the host more than a choice among the host's own candidates.
   Today nothing of a sandboxed connection reaches the lane.
4. **The ordinary host cannot keep its own confinement**
   ([below](#the-hosts-own-confinement)): it has to allow code made at run
   time (a JIT), load a DLL Microsoft did not sign, or keep a privilege.
   Each of those is a reason the host gave for B's bet being a small one;
   without it, the bet is larger than the one written down here.
5. **A memory-safety bug is found on that path** (by fuzzing, review, or
   in a dependency) that safe Rust did not prevent. Fixing the bug fixes
   that bug; it also shows that the path is not what this section says
   it is.

What does not make C required: new `unsafe` code that never sees a
sandboxed request's data (the operating-system calls of the transport,
the store, the worker and the host's confinement, all run on what the
host chose); a new request that the sandboxed endpoint refuses; data
computed by the host from the user's own data (the dictionary, the
lessons), as long as 1 and 2 hold for the code that reads it. A
reviewer of a change to that path checks it against this list, and a
change that meets one of these comes with C, described in this
document.

### The way in

**A second pipe**, `\\.\pipe\tsubame-host-<user SID>-<session id>-s`,
served by the user's ordinary host (medium integrity) besides its ordinary
pipe. An elevated host never serves it, and nothing at low integrity or in
an AppContainer may be a host: `bind` refuses both. On Windows the host
opens it by default (`--no-sandboxed-endpoint` turns it off); if it cannot,
it says so in its log and serves its ordinary pipe as before, trying again
every 30 seconds.

**Its security descriptor:**
`O:<user>D:P(A;;0x12019f;;;<user>)(A;;0x12008b;;;AC)S:(ML;;NWNR;;;LW)`

* the user: read and write, as on the ordinary pipe;
* `AC`, *all application packages* (`S-1-15-2-1`): read, and write *data*
  (`0x12008b`). Not `FILE_CREATE_PIPE_INSTANCE`, which `FILE_GENERIC_WRITE`
  would include: an AppContainer cannot add an instance of the pipe;
* the label is **low**, so that low-integrity processes of the user get
  in;
* not *all restricted application packages* (`S-1-15-2-2`, "LPAC"): no
  text host is known to run in one, and the fewer kinds of process that
  can reach the host the better. A restricted token's second access check
  fails for the same reason, unless its restricting SIDs happen to be
  granted.

**Who is admitted.** The host reads the client's token from its first
bytes, as on the ordinary pipe, and requires the same user and the same
session, and then:

| Client | At the sandboxed pipe |
|---|---|
| AppContainer (Store applications, the Start menu's search, Settings) | **admitted**, marked sandboxed; counted per package |
| Low or untrusted integrity, not an AppContainer (browser sandboxes, protected modes) | **admitted**, marked sandboxed; counted per process |
| Restricted token (at any level) | refused by the host; the client side does not try |
| An ordinary process that asks for it explicitly (tests, the probe) | admitted, and treated exactly as a sandboxed one |
| Elevated, system | refused |
| Another user or session | refused |

A sandboxed process that asks for the plain endpoint gets this one (the
pipe name ends in `-s` for it); it cannot reach the ordinary pipe at all,
whose label is medium and whose DACL does not name application packages.

**The frontend in the sandbox checks the pipe** before it sends anything:
the label must be low (the sandboxed endpoint's), and the process that
created the instance must be an ordinary process (medium integrity, not
restricted, not an AppContainer) of the same user and session. For an
AppContainer to be able to look at the host's process and token at all, the
host adds two entries for *all application packages* when it starts serving
the endpoint: query-limited-information on its process and query on its
token. Nothing more: a sandboxed process cannot read the host's memory,
open its threads or duplicate its token.

**A gap that stays: other instances.** The user's entry in the DACL allows
`FILE_CREATE_PIPE_INSTANCE`, and the low label does not stop a low-integrity
process from using it. So a low-integrity process of the user can add
instances to the sandboxed pipe while the host serves it, and a sandboxed
client may open one of those instead of the host's. The client's check of
the server process refuses such an instance (its creator is not an
ordinary process), so nothing is sent to it; but the client then gets no
conversion until it tries again. The check knows the server by its
process id: if the process that made the instance had ended and its id
had been given to an ordinary process, the check would pass. That was not
shown, and needs the id to be reused within the client's connection
attempt (second security review, T1). This is a denial of service by one sandbox
against another, not a way to read their keys. An AppContainer cannot do
it (its entry lacks the right).

### The contract of a sandboxed connection

The listener that accepted a connection marks it; nothing the client says
changes the mark. The rules are in `crates/tsubame-host/src/sandbox.rs`.

**Requests: an allow-list.** A sandboxed connection may make these and no
others:

* `HELLO`, and `STATUS` (reduced: `connections` is always 0 and no late
  updates are offered, so it says nothing about other applications);
* typing and converting: `INPUT`, `BACKSPACE`, `SET_READING`, `CANDIDATES`,
  `PHRASES`, `PHRASE_CANDIDATES`, `PHRASE_PAGE` (protocol version 8),
  `COMMIT`, `CANCEL`, `SET_LEFT_CONTEXT`, `UNDO_COMMIT`;
* reconverting: `RECONVERT` (protocol version 4);
* reading the user's keys: `GET_SETTING` (protocol version 5) for
  `keys.preset`, `keys.table` and `input.method` (romaji or kana), and no
  other name;
* its own settings: `CONFIGURE` late updates and secure input.

Everything else is answered with error 12, `NotPermitted`, and the
connection stays usable: `USER_DATA`, `LIST_ENTRIES`, `ADD_ENTRY`,
`REMOVE_ENTRY`, `SET_LEARNING`, `CLEAR_LEARNING`, `NEURAL_STATUS`,
`SET_SETTING`, `GET_SETTING` for any other name (`private`, whether the
user has private mode on, among them), `CONFIGURE` romaji
table (the user's own table, `romaji.table`, is applied by the host to
every connection, sandboxed ones included; it is not sent from inside a
sandbox, and a sandbox cannot read it), everything of
suggestions (protocol version 6): `CONFIGURE` suggestions,
`SUGGESTION_STATUS`, `FORGET_SUGGESTION` and `CLEAR_HISTORY`, and live
conversion's `LIVE_STATUS`, `EDIT`, `DECIDE` and `CONVERTING` (protocol
version 7; below), and the lists of what was learned and committed,
`LIST_LESSONS`, `LIST_HISTORY` and `FORGET_LESSON` (protocol version 9).
**A request or a setting
added later is refused** until someone adds it to the list, with a test:
the list names what is allowed, not what is forbidden. The host's unit
tests classify every request by a `match` without a catch-all, and every
setting the protocol knows by name, so a new request does not compile
there, and a new setting fails a test, until somebody has decided which
side of the list it is on.

**The key table can be read, and no setting changed.** A text service
asks the host for the key table when the focus moves; in a sandbox it
needs the same answer, or keys would do something else in the Start
menu's search box than in every other application. What it tells a
sandbox is which keys do what for this user: the preset's name, and the
user's own table as they wrote or imported it, comment lines included.
That is a preference, not text the user typed, and it is not the user
dictionary or the learning. A change of a setting, by contrast, holds
for every application, so `SET_SETTING` is refused whatever its name and
value (the command-line tool changes settings, outside any sandbox). A
name that is not readable is refused the same way whether or not such a
setting exists. The count of changes that comes with a readable setting
(`generation`) counts only changes of the readable settings, for a
sandboxed connection: it used to count every change, and so told a
sandbox when the user switched private mode on or off. Nor does private
mode change how a sandboxed connection converts: it would have shown in
the costs after a commit (private mode drops what a commit leaves for
the next conversion), and a sandboxed connection keeps and teaches
nothing anyway. Both were found in the second security review and are
tested (`a_sandboxed_client_cannot_tell_private_mode`).

**Paging through a list is allowed.** `PHRASE_PAGE` gives the pages of a
phrase's candidate list after the first, which `PHRASE_CANDIDATES` gives
already. It is part of typing: the candidate window is drawn by the text
service inside the application, so when the user moves past the 64th
candidate there, the application's process is where the next page has to
go; refusing it would only leave the single kanji of `こう` out of reach in
Store applications. It teaches nothing, and what it reveals is of the
same kind as the first page and no more: the candidates of one reading the
application chose, from the same dictionaries and lessons, ranked the same
way, as one longer reply would have them. Nothing in it lists the user
dictionary or what was learned; a word of the user's or a lesson shows only
as a candidate of the reading asked for, as on the first page (one ranked
below the 64th place is now reachable, as it is for the user paging in
that application). What it costs the host is bounded: one list per
connection, at most 1,024 candidates and 128 KiB of text, dropped when the
reading changes; the search behind it looks for at most four times the
candidates a first page of 64 does, and no more than that first page for
a phrase of 128 characters or more; and its time is charged to the
connection's budget like any request's.

**Reconversion is allowed.** `RECONVERT` hands the host text from the
application's own document (the selection, or the text around the caret)
and gets back the reading and the phrases to convert it again. It is part
of typing: the user selects a word in a search box and presses the convert
key, as anywhere else. What it gives a sandbox is no more than a conversion
does, the other way round: a conversion turns a reading the application
chose into text, a reconversion turns text the application chose into a
reading, one guess at a time, under the same time budget, and nothing in it
lists the user dictionary or what was learned (a word of the user's own
comes back only if the application already has it). Two things had to be
made true for this, and are tested: a commit after a reconversion teaches
nothing on a sandboxed connection, like every other commit there (the
core's reconversion commit did not ask whether its session may teach until
this change); and the reading a reconversion finds is held to the
sandboxed reading limit, so a long text cannot put a longer reading into
the session than typing could. A reconversion reaches no other process.

**No live conversion.** A sandboxed text service types as with live
conversion off, whatever the user's setting: the text converts on Space
([live-conversion.md](live-conversion.md)). Live conversion's requests
are refused, and its settings (`live`, `live.preset`, `live.policy`,
`live.enter`) are not readable, so a text service in a sandbox does not
ask for them. Allowing it was not cheap to make safe:

* part of the display policy runs on the host's one live thread, which
  wakes the compositions of every connection when their pauses end and
  pushes their displays. Its work is not charged to the connection's time
  budget, so sandboxed connections could keep it busy and delay live
  conversion everywhere else;
* a push goes to a client that may not read it: until the push deadline
  (250 ms) passes, the live thread waits for that one connection;
* the pauses adapt to the key gaps the host measures across all
  connections, so a sandbox could set the pace of everybody's live
  conversion;
* `LIVE_STATUS` tells those measurements (how fast the user types
  elsewhere), which is why `STATUS` hides the connection count.

Running the policy only on the key's own request, with no timer and no
push, would avoid all four, but it is not the same policy: the word at
the caret would never convert by a pause, so Enter would commit it as
kana. Letting sandboxed compositions use the live thread needs their time
charged to their budget and pushes that never wait; until then, a
sandboxed application has the conversion of every other application with
live conversion off. Tested by the host (`a_sandboxed_client_has_no_live_conversion`,
the allow-list's exhaustive tests, and the `sandboxed_session` fuzz
target, which runs with the user's live conversion on) and by the
frontend (a text service on the sandboxed endpoint does not ask, and
types as with live conversion off).

**Replies tell texts and their order, nothing else.** A sandboxed
application converts with the user dictionary and what was learned, as it
does with Microsoft's input method and Google Japanese Input: the owner
decided so (2026-12-12, on the first security review's O1), because
tsubame must not be less than they are where people type, and the
Start menu's search box and Store applications are such places. So an
application in a sandbox can find out, by asking, whether the user has a
word for a reading or chose one spelling over another, as it can with
those input methods; that stays possible. What it is not told is anything
more than the user would see. An ordinary reply carries, for each
candidate, its cost and, if asked for, the words it is made of, each with
a "known" flag. Those tell the sources apart: a word of the user's has a
cost of its own and a lesson lowers a cost; a word the user registered or
taught is "known" where the same text made up for a reading no dictionary
has is not; and a registered word is one word where the dictionary's
spelling of the same reading may be several. So on a sandboxed connection
(`neutral` in `sandbox.rs`, through which every frame to such a connection
passes):

* each candidate's cost is its place in the list: 0 for the first, then 1,
  2, and so on (lower is still better);
* the words of a candidate, when asked for, are one word with the whole
  reading and the whole text, marked known;
* no suggestions, as above, whose source names where each comes from.

The protocol's form is unchanged, and the text service in a sandbox uses
neither field: it shows the texts in their order, and draws phrases from
`PHRASES`, which carries readings and texts only, as do the ways to write
a phrase (`PHRASE_CANDIDATES`, `PHRASE_PAGE`) and reconversion; those are
what an ordinary connection gets. Tested through a real host
(`a_sandboxed_client_is_told_texts_in_their_order_and_nothing_else`): a
registered word, a lesson and a learned spelling come to a sandboxed
connection as texts in the order an ordinary connection gets them, and
every candidate, before and after, is its text, its place and one known
word. What is left: the texts, their order and the phrases, which are what
the user sees; and how long a reply takes, which this does not change
(whether a reading with a word of the user's takes measurably longer to
convert than one without was not measured).

**Commits teach nothing.** What the user taught elsewhere decides the
conversions, but a commit from a sandboxed connection changes nothing that
is kept: no lesson, no learned word, no renewal of old lessons, no entry
in the input history. Its left
context is kept for that connection's next conversion only. Taking a commit
back is allowed and has nothing to take back. The alternatives were worse:

* *learning from sandboxes like everywhere else* lets any Store
  application, or a web page that gets code running in a browser's
  sandbox, steer the user's conversions everywhere, and evict real lessons
  by flooding;
* *learning, but marked*, does not stop a poisoned lesson acting on desktop
  typing until somebody notices, and needs a change to the learning file.

The price: corrections the user makes in the Start menu's search box or a
Store application are not remembered. Microsoft's input method and Google
Japanese Input do remember them. A learning layer that only sandboxed
connections see and teach is the option to discuss if this is missed.

**No suggestions.** A sandboxed application shows no list while the user
types. Suggestions come from the input history and the user dictionary,
and a connection that gets them can read the history one prefix at a time:
what the user wrote in every other application
([The user's data](#the-users-data)). A list of the system dictionary's
words alone would tell a sandbox nothing about the user. It was left out
anyway: it would be a different list from the one the user knows from
every other application, with nothing they typed in it. So the host
refuses `CONFIGURE` suggestions, and with it any suggestions on the
connection. It also refuses the requests that reveal or change the
history (`SUGGESTION_STATUS`, `FORGET_SUGGESTION`, `CLEAR_HISTORY`) and
`GET_SETTING` for the `suggest.*` settings. Whether Microsoft's input
method shows suggestions in Store applications was not checked. Google
Japanese Input serves them through the same pipe and converter as every
other application, so it probably does, but that was not checked either.
If the list is missed there, the system dictionary's list is the option
to discuss.

**No other process.** Nothing of a sandboxed connection reaches the neural
lane's inference process or a source of late updates. The model therefore
does not check conversions in sandboxed applications, which is a gap
against the requirement of the same conversions as elsewhere. What it
would take is below ([No other process, yet](#no-other-process-yet)).

**Limits**, so that sandboxed processes cannot take what typing elsewhere
needs:

| Limit | Value |
|---|---|
| Sandboxed connections open at once | 32, in addition to the ordinary ones, which they cannot take the place of. Counted once a connection has said something, which is when it is known whose it is; connections that have not yet are held to the handshake's time limit and the accept pace, with a backstop of 128 |
| Per application (AppContainer package; otherwise process) | 4. A text service opens one per thread with a focused text field |
| New sandboxed connections | 20 per second on average; more are made to wait, not refused |
| Host time per connection | a quarter of a second per second, saved up to one second; every request costs at least 1 ms. A connection in debt is not read until it has earned its next request. What a connection leaves when it closes is handed to the next connection of the same application until it has filled up again, so reconnecting does not refill it |
| Host time, all sandboxed connections together | one second per second (one processor's worth), saved up to one second; every request is charged here as well as to its connection. While this share is in debt no sandboxed connection is read. Since the second security review's N4 (below) |
| Reading | 1,536 bytes (512 kana), a third of the protocol's limit |
| Everything else | the protocol's limits, timeouts and the slow-reader rule, as for every connection |

An ordinary connection has no budget and none of its time is counted. An
earlier plan also lowered the threads that serve sandboxed connections to
a lower operating-system priority. **It was dropped:** those threads take
the locks around the user's data and the composition state for the length
of a lookup, and a low-priority thread holding a lock that an ordinary
connection's thread waits for is the classic priority inversion, which
would make typing elsewhere slower, not faster. The time budget does the
job without that risk.

**Why one processor for all of them.** The limits per connection and per
application hold one sandboxed application to one processor's worth of
the host's time (four connections at a quarter each). Before the share of
all of them, 32 connections of eight applications could take eight
processors' worth: more than many machines have, enough to make the host,
and so typing in every program, slow (second security review, N4); and a
sandbox that may start processes is not held to four connections at all,
because low-integrity processes are counted per process. With the share,
several applications, or many processes of one sandbox, take no more than
one application could. One processor and not less: Windows 11 needs a
processor of at least two cores, so ordinary typing keeps at least one,
and a sandboxed program that types uses a few hundredths of it. The
price is that one application that uses its whole share leaves none for
the other sandboxed applications: their requests wait their turn with its
own, a slower reply (after each round of the busy one's requests, about
the time those took), never a refusal; ordinary connections are not
affected. Tested in the host's unit tests, in simulated time (32
connections of eight applications get one processor's worth, each still
within its own budget, and a program that types alongside them waits at
most a round), and through a real host
(`sandboxed_connections_together_are_held_to_one_share`).

What the limits leave: one application with its four connections can keep
a whole processor busy, and then all sandboxed connections together have
used their share; low-integrity processes are counted per process
and a sandbox that may start processes can have more than four; 32
sandboxed connections from several applications at once fill the
sandboxed room and turn away the next sandboxed application (not ordinary
ones). An application that keeps connecting and saying nothing uses up
the accept pace, so that other sandboxed applications wait longer to be
accepted, and a text service that gives up connecting after a short wait
may not get through while that goes on; once accepted, they are served.
(Until the security review of 2026-12-12, 32 silent connections of one
application turned every other sandboxed application away, and closing a
connection and opening another gave an application a full time budget.) The shared work is also a timing signal: a sandboxed application
that measures how long its requests take can tell, coarsely, that the host
is busy elsewhere. Neither reveals text.

### No other process, yet

Until TSU-31 the inference process would have been the way out of the
sandbox: on Windows it could open sockets and read every file that every
user may read, and a sandboxed application that took it over (it tokenizes
the text it is given in C++) would have had both. Since TSU-31 it runs in
an AppContainer of its own with no capabilities ([The inference
process](#the-inference-process)): taken over, it can reach no network,
open nothing of the user's and write nothing, which is less than the
sandboxed application has already. That removes the reason given before.
What is left, and what letting sandboxed connections use the lane would
need, in order:

1. **An inference process of their own.** The inference process is shared:
   every ordinary connection's readings and the text before the cursor pass
   through it. A sandboxed application that took over a shared process
   would read what the user types in ordinary applications, and could hand
   it back to itself through the choices it makes among the candidates of
   its own readings (a narrow channel, but a channel). So sandboxed
   connections need a separate process, in an AppContainer of its own, that
   never sees an ordinary connection's text; better, one per application
   package, so that one sandboxed application cannot read what is typed in
   another. That costs the model's memory once more per process (100 to 110
   MiB each when ready, as [benchmarks.md](benchmarks.md#through-the-engine-host) measures it), unless the processes
   share one read-only mapping of the model file; a process would be
   started on demand and stopped when its application has gone quiet.
2. **The host's side.** The lane is gated off for sandboxed connections
   (`!conn.sandboxed`); that gate would lift for their own process only.
   Late updates would have to reach sandboxed connections (today they can
   be switched on there and never come). And a verification is mostly time
   in the inference process, on its own threads, which the time budget
   (250 ms per second per connection) does not count: it would have to, with
   a queue of its own, so that sandboxed requests never delay ordinary ones
   and a sandboxed application cannot keep the model busy until it rests
   for everyone (the lane rests after verifications keep running out of
   time).
3. **Nothing the lane admits is kept.** The verifier may admit a word that
   reads as the kana typed; a commit after a result the model showed
   (`Session::commit_shown`) is under the same rule as any other commit, and
   a sandboxed connection's session does not teach (`set_teaching(false)`),
   which covers it; a test should say so.
4. **Tests**: the probe's AppContainer and low-integrity runs checking that
   late updates arrive; the sandboxed-session fuzz target and the hostile
   sandboxed clients with the lane on, with a stand-in inference process
   that answers adversarially; this section and the gap in
   `docs/parity.md` brought up to date.
5. **The timing signal grows**: a shared CPU makes a verification's
   latency tell coarsely how busy the machine is. A process of its own does
   not remove that.

None of this is built; this pull request does not open the path.

### Files

* **The text service's DLLs** must be readable by AppContainers, or Windows
  cannot load them there. Files under `%ProgramFiles%` inherit read and
  execute for *all application packages* from the directory. The install
  script checks this on the two DLLs and, if an administrator has taken it
  away, grants read and execute on those two files only. Nothing else
  of tsubame needs to be readable from a sandbox: the host runs outside it
  and is reached through its pipe. The uninstaller removes the files and
  with them the entries. Low-integrity processes need nothing: Windows'
  default label on a file forbids writing from below, not reading.
* **The user's data directory** (`%LOCALAPPDATA%\tsubame`) gets a medium
  integrity label that forbids reading and writing from below, inherited by
  every file in it. Its access list names only the user, and a
  low-integrity process *is* the user: without the label it could read the
  user dictionary and what was learned straight from the files, whatever
  the host refuses it. AppContainers are kept out by the access list
  already. A directory made by an earlier version is labelled when the host
  next opens it.

### What the text service does in a sandbox

It claims *immersive support*, without which Windows does not offer it in
AppContainer applications at all, and works as anywhere else through the
sandboxed endpoint. It never starts a host from inside a sandbox: the host
would inherit the sandbox. If no host is running (the user has not signed
in with it starting, or it was stopped) a sandboxed application gets direct
input until an ordinary application has started one. A process with a
restricted token, or one the IPC layer cannot classify, gets direct input,
decided once. It does not ask the host for suggestions. A connection that
asks anyway (a `Link` that applies a fixed list of settings) is refused
that setting with `NotPermitted` and goes on without it.

### Signing

Owner's decision (TSU-21): no signing in this work. What was found out:

* Microsoft's current input-method requirements page lists the immersive
  support category, files readable from AppContainers and no circumvention
  of AppContainer rules. It does not require a signature for loading. An
  older Windows 8 page says input methods "must be digitally signed", and
  describes the consequences as download warnings and removal by Windows
  Defender, not as a refusal to load in AppContainers.
* What does refuse an unsigned DLL, sandboxed or not: Smart App Control,
  App Control for Business (WDAC) and AppLocker DLL rules (all documented
  in [windows-testing.md](windows-testing.md#what-you-will-be-warned-about)),
  and processes that turn on the mitigation that loads only
  Microsoft-signed code. A signature of tsubame's own does not help with
  the last one: only Microsoft's does.
* What CI shows: an AppContainer process of the probe's own loads the
  unsigned DLL and types through it, as does a low-integrity one. Whether
  the Start menu's search host, Settings or a given Store application turns
  on the Microsoft-signed-only mitigation is not something CI can find out.
  The testing guide asks a person to check.

### What is tested, and what is not

Tested in CI (Linux tests run on every push; macOS every night; Windows on
the Windows runner):

* the allow-list against every request the protocol has, the time budget,
  the share of all sandboxed connections (in simulated time), accept
  pacing, the application key, and that every reply is classified for
  what it may carry to a sandbox (unit tests in the host);
* through a real host (Unix socket in place of the pipe): conversions with
  the user's word and lessons and nothing taught (commit, a new word,
  undo), reconversion answered as on an ordinary connection with nothing
  taught by the commit after it, and a text whose reading is over the
  sandboxed limit refused, the key table's settings read as an ordinary
  connection reads them and every change of a setting refused with
  nothing changed, every refused request refused with the connection
  still usable,
  a reduced status and no late updates, the reading limit, four
  connections per application and the ordinary room kept separate, accept
  pacing, the share of all sandboxed connections, and replies that tell a
  word of the user's, a lesson or a learned spelling only by its text and
  place (`tests/sandboxed.rs`);
* hostile sandboxed clients: the handshake, malformed frames, unknown and
  refused requests sent as raw frames, silent and stalling clients and the
  room they take, a client that does not read, and a long random session
  of every kind of request that must leave the user's data as it was
  (`tests/sandboxed_hostile.rs`); a fuzz target that does the same with
  inputs from libFuzzer (`sandboxed_session`, below);
* the pipe (`tsubame-ipc/tests/access_windows.rs`): a low-integrity process
  reaches the sandboxed endpoint and not the ordinary one; only an ordinary
  host serves it; a sandboxed pipe created by a low-integrity process is
  never used; a restricted token is refused by the host; the descriptor; a
  low-integrity process cannot read the user's data files;
* the real thing on the Windows runner: the installed probe, as an ordinary
  program, teaches the user's host a word and a lesson, then starts itself
  in an AppContainer and at low integrity. Inside, it checks the endpoint,
  the word and the lesson, that a commit and a reconversion teach nothing,
  every refusal (changing a setting included), that the key table's
  settings can be read, the reduced status and the reading limit, and
  types through the text
  service in a rich edit control. Outside again it checks that nothing was
  learned or changed, and cleans up.

Not tested by anyone: a real Store application, the Start menu's search
box, Settings, a browser's sandbox (the testing guide asks a person,
[Sandboxed applications](windows-testing.md#sandboxed-applications)); LPAC processes; the candidate window over an
immersive application; another sandbox adding instances to the pipe (the
client-side check that refuses them is tested with a sandboxed pipe created
by a low-integrity process); the limits under a real flood on Windows; the
timing signal.

### What a reviewer should look at first

1. `verify_client` and `verify_server` in
   `crates/tsubame-ipc/src/transport/windows.rs`, and the descriptor of the
   sandboxed pipe: who gets in, and whether a sandboxed frontend can be
   made to talk to something other than the user's ordinary host.
2. `may` in `crates/tsubame-host/src/sandbox.rs` and where `conn.rs` calls
   it: whether any request reaches the user's data, the learning or the
   inference process from a sandboxed connection by another route
   (`SET_LEFT_CONTEXT`, `PHRASES`, `UNDO_COMMIT` and `RECONVERT` are the
   subtle ones). And `neutral` in the same file, with `Conn::told` in
   `conn.rs`: whether any reply carries to a sandbox more than texts and
   their order.
3. `Session::set_teaching` in `crates/tsubame-core/src/convert/mod.rs` and
   its use in `Session::commit` and `Session::commit_reconversion`
   (`convert/reconvert.rs`): that nothing a non-teaching session commits is
   kept, and that a later way to commit asks too.
4. The entries the host adds to its own process and token for
   AppContainers (`let_app_containers_identify_this_process`).
5. Whether the reasoning for B over C holds for how the code will grow,
   and whether the clock call above is rightly not counted against it.

### On macOS

*Added with TSU-71, for the macOS frontend (TSU-8), and revised with TSU-8
once CI had tried App Sandbox. Written by an AI model from the code, the
CI runs and Apple's documentation.*

**What there is.** The sandboxed endpoint is a second socket beside the
ordinary one (`sandboxed-host.sock`), with the same directory, modes and
peer checks. The host serves it under the contract of this section, but
`tsubame-host` opens it on macOS and Linux only when asked
(`--sandboxed-endpoint`). There it exists so that the contract can be
tested through a real host. Before TSU-71 those tests had never passed on
macOS. The test rigs' socket path did not fit in a socket address (see
[How long the path may be](#unix-macos-and-linux)), so the host never
opened that endpoint. And since `cargo test` stopped at the first test
binary that failed, the host's own sandboxed tests never ran on macOS at
all. The nightly macOS workflow now runs every test binary to the end.

**No application's sandbox reaches an input method on macOS.** On Windows
the text service is a DLL inside the application, so a Store application's
AppContainer is the text service's too, and that is what this section is
about. A macOS input method is a program of its own, which the system
starts. Applications reach it through the system's text input services
(InputMethodKit), and their App Sandbox restricts them, not the input
method. So no macOS client of the host is sandboxed in this section's
sense. tsubame's own input method is the only frontend there, and an
ordinary one: it should use the ordinary endpoint, with learning and
settings, even if it runs in App Sandbox itself. Putting it behind the
sandboxed endpoint would take learning away from every application on the
Mac.

**Applications in App Sandbox learn and get suggestions** (security
review of 2026-12-16, M2; the owner's decision the same day,
[macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)). The
review asked whether such an application could hand the input method key
events it makes itself, and so read the input history from the
suggestions or teach the host what to offer everywhere. The answer is
recorded here with its reasons:

- **Its own keys do not reach the input method.** On CI, key events a
  test window made itself went into its text unconverted when it gave
  them to its input context, put them in its own event queue or gave
  them to its window (`NSTextInputContext.handleEvent`,
  `NSApp.postEvent`, `NSWindow.sendEvent`), and did not arrive at all
  when it posted them to its own process as Quartz events
  (`CGEventPostToPid`), in App Sandbox and outside it, on macOS 15 and
  26. `ci-typing.sh` keeps
  that test as a guard: it fails if such keys ever reach the input
  method, and says that this decision rests on it.
- **The other known ways need a permission that reads every key.**
  Posting key events that reach the input method takes the Accessibility
  permission, which the user gives in System Settings. A program with it
  can already watch every key the user types, in every application, so
  the suggestions would tell it nothing it could not read.
- **The cost of Windows' rule would be most everyday typing.** On
  Windows the text service runs inside the application, so a sandboxed
  application holds it. On macOS Safari, Mail, Notes and TextEdit run in
  App Sandbox, as every application from the App Store does; keeping
  nothing there would take learning and suggestions away from most of
  what a person types.

What is left open: a way for an application without such a permission
to give the input method keys is not known, and not proven impossible.
One cannot be ruled out by a test that uses only the public APIs: the
connection to the input method lives in the application's process (its
text input context sends the keys on it), and code in the application
could send messages on it itself, through interfaces Apple does not
publish. The input method could not tell such keys from a person's:
every key it gets names its own process, since InputMethodKit makes the
event again inside it. Secure input is unchanged: while it is on (a password field, a
terminal's secure keyboard entry), nothing is composed, learned or sent
to the host.

**What App Sandbox on the input method changes** (TSU-8). The input
method does run in App Sandbox, and the sandbox refuses it the host's
socket (`connect` fails with EPERM; checked on CI's macOS 15 and 26
runners by `packaging/macos/check-sandbox.sh`). An app group container
was the documented way to share a socket: Apple's page on the
`com.apple.security.application-groups` entitlement lists Unix domain
sockets, with the requirement that "the path to the socket needs to be in
your app group container", `~/Library/Group Containers/<group id>/`. It
was not chosen. The group id begins with the Team ID of the account that
signs tsubame, which this public repository does not hold. And the path
begins with the user's home directory, so its length differs from user
to user: for a home of `/Users/` plus 8 characters and a group id of 30
characters, the present names bring it to 100 bytes, and to 110 for the
sandboxed name, against the 103 a socket address holds here.

Instead the input method gets its connection from the host's **Mach
service** (above, in the Unix section): one end of a socket pair, on the
ordinary endpoint, after the same peer checks as on the socket plus the
XPC peer's user and audit session
([macos-frontend.md](macos-frontend.md#how-the-input-method-reaches-the-host)).
Nothing on the socket path changes for it, and the command-line tools
keep using the socket.

## Messages

Every byte that arrives is treated as hostile, on both ends, even though
the peer has passed the checks above (the checks say who it is, not that
it is correct):

* frames are bounded (64 KiB) and every field has its own limit, checked
  before anything is allocated or copied;
* decoding is strict and total: unknown flags, trailing bytes, invalid
  UTF-8 and out-of-range values are errors, never panics. The decoders
  are fuzzed (below) and have a deterministic mutation test that runs with
  the ordinary tests;
* no request names a file or makes the host run anything. The host writes
  to one directory, chosen when it is started (next section);
* every wait has a deadline: the handshake, the rest of a frame once it
  has begun, every reply the host writes, every call a frontend makes;
* the host serves a bounded number of connections, isolates them from
  each other, and survives a panic in one request by closing that
  connection only.

The limits and timeouts are listed in the protocol document.

**The dictionary** is input too. `Dictionary::open` checks only the header,
so the host runs the full `verify` (checksum and every internal reference)
during warm-up, before it answers any conversion request, and then runs
one conversion under `catch_unwind`. If any of that fails the host stays
up in the *failed* state and answers `EngineUnavailable`; it never converts
with a dictionary that has not been verified, and it does not exit, so
that a supervisor does not restart it in a loop.

The parts of `verify` run at the same time, on three threads of the host
(the checksum; the trie, the entries and the tables; the index of reverse
lookup), and conversion waits for all of them, as it waited for the one
pass before. The checks of structure therefore read bytes whose checksum
is not confirmed yet. Each part reads only through bounds-checked slices
and returns an error instead of panicking; a test damages every byte of a
fixture dictionary in turn and runs each part on it, and a panic would
still be caught and counted as a damaged file. If several parts fail, the
error reported is the one the single pass would have reported. The index
that suggestions search by beginning of reading is built on the second of
those threads once the trie, the entries and the tables have passed, so
it too is built from bytes whose checksum is not confirmed yet, but it
walks only a trie whose ranges have been checked; if the checksum then
fails, it is thrown away with the dictionary.

The checksum is FNV-1a: it finds damage (a truncated copy, a bad disk), not
an attacker. Whoever can write the dictionary file can give it a valid
checksum, and so can make every conversion say what they want, or make
the host refuse to convert (keys then reach applications as typed). That
was so before the checks ran at the same time and is so now. What they
cannot do, before or after, is make the host read outside the file or
crash it through a lookup: every lookup is bounds-checked, and the checks
of structure all pass before the first conversion. On Windows the file is
under `Program Files`, where writing it takes an administrator, who could
as well replace the host program.

## The user's data

Since protocol version 2 the host keeps a user dictionary and what it
learned from commits ([user-data.md](user-data.md)). That changes what a
connection is worth: a process that can connect could already read what the
user types into it; now it can also add words to the user's dictionary,
switch learning off or clear it, and teach the converter by committing.
Until version 9 it could not *read* what was learned: no message returned
it (the user dictionary can be listed; that is its purpose). Since version
9 it can: `LIST_LESSONS` and `LIST_HISTORY` return the lessons and the
input history, for the settings program's page where the user sees them
and deletes some ([user-data.md](user-data.md#seeing-what-was-learned)).
This gives a connection nothing it did not have: whoever may connect to
the ordinary endpoint is a process of the user (on Windows at medium
integrity) that the files' permissions already let read `learning.tsv`
and `input-history.tsv`. A process they do not let read them, at low
integrity or in an AppContainer, comes in through the sandboxed endpoint
([Sandboxed processes](#sandboxed-processes)), which refuses the lists
too. The rule about who may connect is unchanged
and now carries this too.

The files are held to the same standard as the socket directory, by code in
the same crate (`tsubame-ipc/src/store`):

* **Unix.** The data directory must be a real directory owned by the user,
  mode `0700` (created so, or narrowed to it). Files are created `0600`
  through a new temporary name with `O_NOFOLLOW`, and renamed into place.
  A file is opened with `O_NOFOLLOW | O_NONBLOCK` and checked *after*
  opening, on the descriptor: a regular file, owned by the user. A symbolic
  link, a FIFO or somebody else's file in its place is not read.
* **Windows.** The directory must be owned by the user's SID (or by the
  Administrators group: the owner Windows gives to what an elevated
  process creates, and nobody an ordinary user can impersonate) and gets a
  protected DACL with a single entry (full control for the user's SID,
  inherited). Protected: nothing is inherited from the parent. It also
  gets a medium integrity label that forbids reading from below, inherited
  by the files, so that low-integrity processes of the user cannot read
  them ([Files](#files)). An elevated
  host keeps no user data unless it is given a directory, so that what is
  typed into elevated applications and the unelevated user's data do not
  mix in either direction.
* **Both.** Files have size limits that are checked before reading and
  again while reading. Contents are parsed as hostile: the learning file
  carries a checksum and is used whole or not at all, the dictionary file
  is read line by line with every field bounded, and loading happens under
  `catch_unwind` during warm-up, so that a file that breaks the parser
  costs the user data and not the host.
* **Secure input.** A frontend marks a connection as being in a place whose
  text must not be kept; the host then learns nothing from it and keeps
  nothing of its commits. This is a statement the frontend makes, and the
  host cannot check it: a frontend that does not say so is believed.

**The input history** (protocol version 6, [suggestions.md](suggestions.md))
is the first user data that holds what the user *wrote*: whole commits and
their phrases. A connection that asks for suggestions gets, with each
composition, the history's heaviest phrases that begin with what it typed.
So a process that can connect can read much of the history, one prefix at
a time. That includes phrases the user typed into other applications.

This is no wider than the trust a connection already had: it sees what
the user types into it, it can list the user dictionary, and the rule
about who may connect has not changed. It is still more than before, and
it sets these conditions:

* **Sandboxed processes stay out.** Connections through the endpoint for
  sandboxed applications get no suggestions at all, are refused every
  request that reveals or changes the history, and record nothing in it
  ([No suggestions](#the-contract-of-a-sandboxed-connection)). Host tests
  and the sandboxed-session fuzz target check this on Linux, and the
  probe checks it in an AppContainer and at low integrity on the Windows
  runner.
* **Secure input shows nothing.** A connection in secure input gets no
  suggestions at all, not even the system dictionary's. Nothing it
  commits is recorded.
* **No message returns the history as a list.** `SUGGESTION_STATUS`
  carries a count only. There is no request to page through the entries,
  unlike the user dictionary, which is meant to be listed.
* **The decoder is bounded like the rest.** At most 16 suggestions are
  decoded, each text and reading at most 1,024 bytes. The new message
  types are among the fuzzing seeds.

## The inference process

The host verifies conversions with a small language model
([the lane's README](../crates/tsubame-neural/README.md)). The model's
runtime is llama.cpp: some hundred thousand lines of C and C++ that parse a
74 MB file and are then fed the text in front of the cursor, reading after
reading. The host is the process that sees every keystroke and owns the
user's data. The two are kept apart: the runtime lives in a process of its
own, `tsubame-infer`, started by the host
(`crates/tsubame-ipc/src/worker`, `crates/tsubame-infer`,
`crates/tsubame-host/src/neural.rs`).

**What is being defended, and against what.** The threat is that the
inference process comes under someone else's control: through a model file
that was replaced, or through a flaw in the runtime reached by one. (What
is typed reaches the runtime as text, the last characters before the
cursor and the reading, which the runtime's tokenizer turns into token
numbers of a fixed vocabulary; that is a far narrower way in than the
file, and it is not relied on.) A
process under such control should not be able to keep what it is shown,
send it anywhere, read the user's files, or get the host to do anything.
The opposite direction matters as well: a process that crashes, hangs or
answers nonsense must cost the user the model's opinion and nothing more.

**What it is given.**

* *A pipe to the host, inherited.* One end of a socket pair (macOS, Linux)
  or of a named pipe made for this one process, with the same security
  descriptor as the host's public pipe, of which the host itself has
  opened the only other end before the process exists (Windows). It is the
  process's standard input. Never TCP, and nothing with a name another
  process could usefully connect to.
* *The model file, already open, read-only.* The host opens it; the
  process gets the open file as its standard output and is told no path.
  It checks the SHA-256 of what it was handed against the value compiled
  into it (from `models.lock`) before the runtime sees a byte, and refuses
  anything else. So the host cannot be made to hand over another file by
  a setting, and a file that is not the pinned model is never parsed.
* *Nothing else.* No other handle or descriptor, an almost empty
  environment (Unix: empty; Windows: where the system and the user's profile
  are, which Windows needs to make a process in an AppContainer, and which
  it points into the AppContainer's deleted profile folder), a working
  directory that is not the user's, standard error discarded. It gets no
  dictionary, no user dictionary, no learning data, and is not told which
  application is being typed into.

**What it is told.** Two questions, over and over: "where do you disagree
with this conversion of this reading, given this text before it", and "how
would you continue this". So it does see what is being typed, while it is
being typed: that is its job, and the reason for everything else in this
section. In secure input it is told nothing: the host does not send the
reading, the context or anything derived from them, and a test checks the
pipe for it.

**What its answers can do.** They choose among conversions the dictionary
could have produced. The loop that turns answers into a result runs in the
host, over the host's own lattice; an answer names a position and a
preferred continuation, and a continuation that is not a path through the
lattice is at most *admitted* as a single word after the host has derived
its reading itself and found it equal to the kana the user typed. So a
process under hostile control can make the first candidate a worse one, or
propose a word of the attacker's choosing that reads exactly as what the
user typed (the user sees it as the conversion and can commit it, which
would teach it). It cannot make the host return text for other kana, write
a file, start anything or talk to another connection. Its messages are
decoded as hostile, like a frontend's: bounded frames, strict and total
decoding, fuzzed (below).

**What is taken away.** As much as each system lets a program take away
without being installed specially, and the process refuses to load the
model if it could not be done (state "no sandbox" in `NEURAL_STATUS`).
The host, too, turns the lane off if the process reports less than that
no file, no socket and no other process can be had (since the second
security review; before it, Linux was an exception, below). The right-hand column is what the probe in
`crates/tsubame-ipc/tests/worker.rs` observed on the CI runners: it runs
inside a worker and tries each thing.

| | How | Observed on CI |
|---|---|---|
| **Windows** | The host starts the process in an *AppContainer* of its own, with no capabilities (a low-box token: low integrity, almost no privileges, and a package SID of its own; every access check must pass both as the user and as the package), a *less privileged* one (what is shared with *all application packages* does not count for it), its profile deleted before it runs, under *process mitigation policies* (no `win32k` calls, no dynamic code, no child processes, no legacy extension points, no images that Microsoft did not sign, none from remote shares or labelled low, system DLLs first, a handle that is not valid raises an exception, heap corruption ends it), inside a *job object* (one process, at most a gigabyte of committed memory, no clipboard, no window handles of others, no desktop or global atoms, killed with the host), with an explicit list of two inherited handles, at below-normal priority, and with an access list that lets nobody but SYSTEM open its process or threads (below). The process checks all of that, except the access list, before doing anything. | No file of the user's, no file that every user may read, not its own program by name; nothing written, and no folder of its own; none of the registry keys tried, the user's or the machine's; no socket of any kind (Windows does not start its sockets library for it: `WSAStartup` fails with 10107); no process; not the pipe that every ordinary AppContainer may open; not twice the memory limit. Windows' own files can be read (below). The same from a host that is elevated and from one that is an ordinary program. From outside: a process at a lower integrity level than the host cannot open the worker's process or threads. |
| **macOS** | The process applies the system's pure-computation sandbox profile to itself (`sandbox_init`) before reading anything, then checks from inside that it is in force (the kernel says the process is sandboxed, and the root folder cannot be examined) and refuses to run otherwise; lowers its priority; forbids core dumps. The host ends it if its footprint goes past a gigabyte (below). In the bundle it is signed with the hardened runtime and no entitlements (ad hoc on CI). | No file can be opened, read, listed or even examined; no socket of any kind; no process, neither a new one nor by becoming another program; no Mach service looked up, neither the host's (while its launchd agent serves it) nor system services that lead to the network or to the user's preferences, each of which the same probe without the sandbox finds. Asked of the kernel from outside (`sandbox_check`), the installed bundle's process is denied every file, network, fork and Mach-lookup question asked, the host's own Mach service among them ([macos-frontend.md](macos-frontend.md#the-inference-process)). |
| **Linux** | The process limits its data to a gigabyte (`RLIMIT_DATA`, which the model, mapped read-only, does not count), sets no-new-privileges and not-dumpable, then Landlock (no file-system access, no TCP, no signals or abstract sockets outside itself, as far as the kernel's Landlock goes) and a seccomp filter (no sockets, no `open`, no `exec`, no `fork`, no `ptrace`, no changing a file's mode, times or attributes by name or through the model file, no mounts, no `setpriority`, and resource limits and scheduling only of itself, and the like); lowers its priority. | No file, no socket, no process; no change to the mode or times of a file of the test's or of the file it was given; neither the limits nor the priority nor the scheduling of the test process; not twice the memory limit. |

What stays open on Windows is what Windows shares with every less
privileged AppContainer (*all restricted application packages*): the
system's own files, among them (the worker reads `win.ini`, lists
`System32` and reads `kernel32.dll` in the test, and must be able to read
the DLLs it loads), and whatever else carries such an entry, which was not
searched for beyond the registry keys above: named objects, and services
and brokers that admit such AppContainers. Which of these exist varies
with the Windows version; the test asserts the ones it tries, so a change
shows up as a failure.

On Linux each mechanism is used if the kernel has it, and
`NEURAL_STATUS` reports which are in force; without the seccomp filter (or
without no-new-privileges, which both it and Landlock need) the process
refuses to run, since Landlock alone leaves sockets and other processes
open. Until the second security review it ran all the same, with whatever
it had: Linux is a development platform, and containers without Landlock
or seccomp are common there. That is still possible, by name: the host's
`--allow-unconfined-inference` (development only; it says so on standard
error at start) passes `--allow-unconfined` to the process, which then
runs with what it could get, and the status says what that was. The
seccomp filter is a list of calls that are refused, not a list of the few
that are allowed: a new system call that does what a listed one did is not
covered until it is added (the second security review found `fchmodat2`,
`utimensat`, `open_tree`, and `prlimit64`, `setpriority` and
`sched_setscheduler` aimed at the host, among others, not covered, and
added them). Landlock closes the file system independently of that list,
but not a file's mode, owner, times or attributes.

**Memory.** At most a gigabyte of the process's own memory
(`worker::MEMORY_LIMIT`; Windows: committed memory, a limit of its job,
which the process checks from inside; Linux: `RLIMIT_DATA`; macOS: its
footprint, the memory it has written to, compressed or not, which the host
looks at every 100 ms: macOS enforces no such limit itself, and
`RLIMIT_DATA` does not hold there for mapped memory). Measured on Linux for
the model of 2026-12: about 37 MB of private memory in use, at most 111 MB
of data, on four threads. Past the limit allocations fail and the process
ends (Windows, Linux), or the host ends it (macOS); the host notices and
starts another, as for any crash. The test asks for twice the limit and
must be refused (Windows, Linux: macOS counts only memory written to), and
on macOS and Linux a worker that takes 64 MiB more every 50 ms, and writes
to it, must be ended before it holds twice the limit (on the macOS
runners it was ended holding 1024 MiB). The host holds the
list of the workers it has not reaped while it looks, so the process id it
ends cannot be another process's.

**Only designed, not built.**

* Windows: a token that cannot read even what Windows shares with every
  restricted AppContainer once the model is loaded (Chromium's split
  between an initial and a lockdown token, which needs the process's
  cooperation and a broker for what it still needs); hardware-enforced
  stack protection (CET shadow stacks) and strict Control Flow Guard,
  which were not tried.
* macOS: that the hardened runtime keeps a library from being handed to
  the process and a debugger out was not tried; the sandbox call that is
  used is one Apple marks as deprecated, though it is what the system's
  own tools still use.
* Linux: an allow-list filter.
* All: the model computes on the CPU only. A GPU backend would need device
  access that the pure-computation profile and the AppContainer do not
  give, and was switched off for that reason. On Windows two of the
  mitigation policies rule it out as well: no `win32k` calls, and only
  DLLs that Microsoft signed (a GPU's user-mode driver is signed by its
  vendor). Taking GPUs up means deciding about those two policies
  (`MITIGATIONS` in `crates/tsubame-ipc/src/worker/windows.rs`).

**When it fails.** The host talks to the process with a deadline on every
message. No answer in time: the process is killed and another started,
after a pause that doubles with each failure in a row, and from the second
failure on only once somebody types. A process that ended is noticed at the
next message. After a few starts in a row that never did any work the lane
stays off and says so. Throughout, requests are answered by the dictionary
at the usual speed: the request path never waits for the lane, which takes
a connection's lock only to hand over a finished result. Starting the
process, hashing and loading the model happen off that path too; the host
is ready to convert before any of it.

**The model file** is fetched only by a script the user runs
(`scripts/fetch-model.sh`, `fetch-model.ps1` in the Windows package), from
a pinned URL, and checked against a pinned SHA-256. The host never
downloads anything. On Windows the script puts the file next to the
programs, under `Program Files`, where only an administrator can write: so
the file that an elevated host hands to its inference process cannot be
replaced by unelevated code. A file there that is not the pinned model
costs one read of it by the inference process and is refused. The hash is
computed on every start of the inference process, off the request path
(the times are in [benchmarks.md](benchmarks.md#through-the-engine-host)); nothing is cached that could be made stale.

### The AppContainer on Windows

*Added with TSU-31. Written and checked by an AI model; no person has
reviewed it.*

**Who makes it, and when.** The engine host, each time it starts an
inference process, and nothing else. Windows starts a process in an
AppContainer only if the AppContainer's profile is registered for the user:
the first attempt, with a SID made up for the process and registered
nowhere, failed on the CI runner (`CreateProcess` answered "file not
found"). So the host registers a profile without capabilities
(`CreateAppContainerProfile`) named `tsubame.inference.<the host's process
id>.<a count>` (Windows derives the SID from the name, so every start has
an AppContainer of its own), creates the worker suspended, and deletes the
profile again (`DeleteAppContainerProfile`) before the worker runs its
first instruction. A profile comes with a folder under the user's
`AppData\Local\Packages` and a registry key, both of which its AppContainer
may write to; deleted before the worker runs, they never exist for it. The
worker test checks from inside that the worker cannot write to a folder of
its own (as a less privileged AppContainer it cannot even ask Windows where
that folder is; an ordinary AppContainer whose profile was deleted, tried
while this was built, was told there is none), and from outside that no
profile stays registered; CI checks the same after the installed hosts
have run. If the profile cannot be deleted, the worker is
killed before it ran anything and the start counts as one that could not
be confined (below). `userenv.dll`, where these two functions are, joined
the package's import check for this.

**What is left behind, and the uninstaller.** Nothing, while things go
right. A profile stays only if the host is killed between registering it
and deleting it (milliseconds, once per start of the inference process); a
host that later gets the same process id finds it and replaces it. The
MSI package removes the `tsubame.inference.*` profiles of the user who
installs, upgrades or uninstalls, as that user (`DeleteAppContainerProfile`
in an impersonated action), and no one else's: an action that runs as the
system account must not act in a user's profile, where the user could
steer it ([installer.md](installer.md#what-runs-elevated)). Other users'
left-overs stay (a folder and two registry keys each) until their host
deals with them; that the host removes its own user's at start is
proposed there. `uninstall.ps1`, the development script, keeps to the
same rule: it removes the profiles of the user running it, through
`DeleteAppContainerProfile`, and deletes no folder itself. CI leaves
profiles behind on purpose and checks that both uninstallers remove them,
and that both leave a canary planted in other users' profiles alone.

**Less privileged than an ordinary AppContainer.** The worker is a *less
privileged AppContainer* (`PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY`):
Windows' access check ignores entries for *all application packages*
(`S-1-15-2-1`), which many objects of the system carry, and which the
host's endpoint for sandboxed applications grants (above). Only entries
for *all restricted application packages* (`S-1-15-2-2`) or for the
worker's own SID count, and nothing names its SID but the object directory
Windows makes for its own named objects. The worker test opens, from
inside, a pipe with the sandboxed endpoint's entry for all application
packages, and must be refused.

**No privilege, no installer.** Starting a process in an AppContainer
needs no privilege, so the ordinary host (medium integrity) and the host
of elevated applications (high integrity) do the same thing, and both
workers are low-box processes at low integrity. The elevated host's worker
keeps the Administrators group in its token, as a low-box token made from
an elevated one does; it gains nothing by it, since every access check
must also pass as the package, which nothing grants write access to.
CI shows both. The worker test runs from the elevated test process and
again from a copy of it made into an ordinary program, which also serves
the endpoint for sandboxed applications first, as an ordinary host does;
the worker reports the same from inside in both. The installed host
becomes ready and verifies with the model when an elevated program starts
it and when such an ordinary program does (the Windows frontend
workflow). Making that ordinary program taught one thing: Windows makes
the AppContainer's token from the host's own token, on the host's behalf,
so the host must be able to open its own token, as every program that UAC
starts can. A token made from an elevated program's keeps that program's
access list (Administrators, which are for deny only in it, SYSTEM, and
the logon session), and the installed host started with it failed every
start with "access denied"; given to its user, as UAC's own token is, it
works. A real UAC token was not tried.

**When Windows will not make it** (a profile that cannot be registered or
deleted, an edition or a policy without AppContainers, a Windows older
than the attributes, a failure creating the low-box token),
`Worker::spawn` returns an error that says so
(`worker::Unconfinable`); the host's lane is then off with "the inference
process could not be confined" in `NEURAL_STATUS` and in its log, and is
not retried until the model file changes or the host restarts. There is no
fallback to a weaker sandbox. The same holds if the worker finds any of
it missing from inside (a policy that did not take, capabilities that
should not be there): it refuses to load the model, and the lane is off in
the same state. Windows 10 version 1709 or later is needed for every
policy used. A start that Windows refuses for another reason, such as
"access denied" when the host cannot open its own token (above), counts
as a failed start: it is retried with growing waits and the lane is then
off, and the status says how many starts failed, not why.

**The pipe and the file.** Neither is opened by the worker: the host
creates the private pipe, opens its other end itself before the process
exists, and hands that end over by inheritance, together with the model
file it opened; the explicit handle list lets nothing else through. A
low-box token does not change what an inherited handle can do. The host
makes no check of who is at the other end of the private pipe: there is
nothing to check, since the pipe has one instance, connected by the host
itself before the worker existed. (The host's checks of its *public* pipes
are unchanged; the worker cannot open them anyway: their access lists name
only the user, and the sandboxed endpoint's also *all application
packages*, which does not count for a less privileged AppContainer.)

**Who may open the worker** (added in the second security review). The
worker holds what is being typed, in its memory, and the pipe to the host.
Its own integrity level, low, protects it from nothing that is low or
higher, and Windows' default access list for a process and its threads
comes from the token of whoever creates them. Before this, on the CI
runner, an ordinary (medium) process of the user opened the worker of the
elevated host with every right it tried: reading and writing its memory,
taking its handles, changing its access list, and reading and setting the
registers of its threads; a low-integrity process tried the same against
the worker of an ordinary host and was refused every one (why was not
established; nothing in tsubame made it so). The host therefore creates
the worker's process and first thread with an access list of its own, `D:P(A;;GA;;;SY)(A;;RC;;;OW)` (SYSTEM
only; the owner may read the list and not change it), and makes the same
list the default of the worker's token before it runs, so that every
thread and object the worker makes later gets it too. The host needs
nothing more: it has the handles it got from creating the process. The
worker needs nothing either; it opens nothing by name, and as a low-box
process it could not open what does not name its package anyway. The
worker test tries, from a copy of itself at a lower integrity level than
its host (low against the worker of an ordinary host, medium against that
of an elevated one), to open the worker's process to read or write its
memory, take its handles or change its access list, and its main thread
and a later one to read or set their registers or change their access
lists; every one is refused, and an open is counted as refused only for
"access denied", so that a wrong process id is not taken for a refusal.

**What a reviewer should look at first:**

1. `Worker::spawn`, `Attributes` and `lockdown` in
   `crates/tsubame-ipc/src/worker/windows.rs`: that every attribute is
   applied with the value and length it takes, and that the worker checks
   everything the host claims to have done. The mitigation bits are copied
   by hand from the SDK's `winbase.h` (`windows-sys` does not carry them);
   the worker's check of each policy is what would catch a wrong one.
2. Whether a less privileged low-box token without capabilities has a way
   to the user's data that is not a file: registry keys shared with all
   restricted application packages, named objects, and the brokers and
   services that admit AppContainers (Store applications talk to many;
   fewer admit less privileged ones). On the CI runner the worker could
   read none of the three keys the test tries (two of the user's, one of
   the machine's, under `SOFTWARE\Microsoft\Windows NT\CurrentVersion`),
   which an ordinary AppContainer could read. The host lets
   every AppContainer query its process and token, for the sandboxed
   endpoint (`let_app_containers_identify_this_process`), by an entry for
   all application packages, which does not count for the worker.
3. The network. In a less privileged AppContainer without capabilities
   Windows does not start its sockets library (`WSAStartup` answers 10107,
   `WSASYSCALLFAILURE`, on the CI runner), presumably because what it reads
   at start is not shared with such AppContainers; this is observed, not
   documented. Behind that is AppContainer network isolation, Windows' own
   enforcement through the Windows Filtering Platform and the firewall
   service: in an *ordinary* AppContainer (tried in CI while this was
   built) sockets could be made, a datagram sent and a port listened on,
   and nothing arrived at the test's loopback listener or datagram socket.
   What happens when that service is stopped, or the isolation is exempted
   for a package by an administrator, was not tried. The SID is new for
   every start (the count and the host's process id are in the name it is
   derived from), so no exemption can be made for it in advance by name,
   short of guessing.
4. The profile's short life: registered, the worker created suspended,
   deleted, then the worker resumed (`Profile` and `Worker::spawn`). That
   a deleted profile leaves the worker nothing to write to is what the
   test observes on one Windows version; that Windows will keep starting
   processes whose profile is deleted before they run is not documented.
5. The "ordinary program" of the tests and of CI (`ordinary` in
   `crates/tsubame-ipc/tests/worker.rs`, the probe's `ordinary`
   subcommand): whether a token filtered as UAC filters one (`LUA_TOKEN`,
   the Administrators and local-administrator groups for deny only, no
   privileges, medium integrity, the token object and its default DACL
   given to the user), made by the elevated process itself, is a faithful
   stand-in for UAC's own filtered token for this purpose.

## Logging

The requirement is that nothing typed is ever logged in release builds.
The host does not rely on discipline at each log statement for that, and
does not distinguish build profiles:

* the host logs only values of one type, `Event`, whose variants hold
  counters, process ids, state names and fixed strings. There is no
  variant that could hold typed or converted text, so there is nothing to
  redact;
* every protocol type prints its text fields as `<N bytes>` under `Debug`,
  so a stray `{:?}` in a future log line or panic message cannot leak
  either;
* the panic hook prints the location of a panic and not its message;
* a test types recognisable strings through a real host process and
  searches everything the process wrote.

The client library logs nothing at all.

The inference process logs nothing either: it has no log, its standard
error is the null device (so whatever the runtime prints goes nowhere),
and the runtime's own log lines are dropped (the first lines of an
error while loading are kept in memory, to tell "no runtime" from "wrong
file"; they are about the file, and are not sent or written anywhere). What the host logs about it
are process ids, state names and counts. The messages between the two
print their text fields as `<N bytes>` under `Debug`, like the protocol's.
The test that searches the host's output for what was typed does so with
the lane running.

What this does not cover: crash dumps taken by the operating system contain
process memory, and the composition is in it.

## The host's own confinement

*Windows. Added with TSU-99. Written and checked by an AI model; no person
has reviewed it.*

The host holds everything the user types and the user's data, and the
ordinary host also serves sandboxed applications ([B, not
C](#b-not-c)). Until TSU-99 it ran with the full token of whoever started
it: every privilege of the user's (an elevated host: an administrator's),
and no mitigation policy. As it starts, before it opens anything,
`tsubame-host serve` now gives up what it does not need
(`crates/tsubame-ipc/src/confine`):

| What | How | What it takes away |
|---|---|---|
| Privileges | `AdjustTokenPrivileges` with `SE_PRIVILEGE_REMOVED`, for every privilege of the token except `SeChangeNotifyPrivilege` | An ordinary token has five privileges (shutting down, changing the time zone and the like). An elevated one has about two dozen: debugging any process, reading and writing any file past its access list (backup and restore), taking ownership, loading drivers, impersonating any token handed to it, creating symbolic links. Removed, not disabled: they are gone from the token, and nothing in the process can enable them again |
| No dynamic code | `ProcessDynamicCodePolicy`: `ProhibitDynamicCode` | No memory can be made executable and no code page writable (Arbitrary Code Guard): code that was not in an image file on disk cannot run |
| No extension points | `ProcessExtensionPointDisablePolicy` | AppInit DLLs, Winsock layered service providers, global window hooks and legacy input methods are not loaded into it |
| No remote or low-labelled images | `ProcessImageLoadPolicy`: `NoRemoteImages`, `NoLowMandatoryLabelImages` | No DLL from a share on another machine, nor one written by a sandboxed process (labelled low) |
| System32 first | `ProcessImageLoadPolicy`: `PreferSystem32Images` | A DLL is looked for in the system directory before the program's own |
| Strict handle checks | `ProcessStrictHandleCheckPolicy`: raise an exception on an invalid handle, permanently | A handle that is not valid ends the process instead of failing quietly, so a mistake with a handle cannot be steered into using somebody else's object |
| Microsoft-signed images only | `ProcessSignaturePolicy`: `MicrosoftSignedOnly` | No DLL loads that Microsoft did not sign. The host imports only Windows' own DLLs (CI checks every program of the package against the short list in `scripts/check-pe-imports.py`), its program was mapped before, and the Windows test lists the modules of the running host: all must be from the Windows directory |

Not taken, and why:

* **Child processes stay allowed.** The host starts the inference
  process, which gets far less again ([The AppContainer on
  Windows](#the-appcontainer-on-windows)). The tests start it from a
  confined process, ordinary and elevated: an image Microsoft did not
  sign, started by a process that loads only images Microsoft signed.
* **The `win32k` lockdown** cannot be taken by a process that has loaded
  `user32`, which Windows' own DLLs load into the host.
* **The heap policy**: Windows ends a 64-bit process on heap corruption
  already.

Before the strict handle checks, the host sets standard handles that are
not open in it to null: a program started without them can find values
there that lead nowhere, which the standard library used to write to
quietly and which would now end the process.

**What the privileges were not needed for.** The host impersonates a
client only at the identification level the client opens the pipe with,
which needs no privilege; it sets owners and labels only to the user and
to its own integrity level or below; it registers and deletes the
worker's AppContainer profile, creates the worker in its job and sets the
worker's access lists, none of which needs a privilege (an ordinary host
had none of the elevated ones to begin with). The installer and the
updater end a running host from outside, which its privileges never
affected.

**Checked from inside, reported in `STATUS`.** After the last step the
host reads each of them back (`GetTokenInformation`,
`GetProcessMitigationPolicy`), as the worker checks its own lockdown, and
reports what is in force, not what it asked for: in its log (`confined:
...`), in `STATUS` on a connection of protocol version 13
([ipc-protocol.md](ipc-protocol.md#replies)), and in `tsubame-host
status`. Unlike the worker, a host where a step did not take still runs:
a host that cannot convert protects nothing, and the Windows tests fail
on it instead. A sandboxed connection is not told.

**What it does not change.** The host's token keeps its groups: an
elevated host is still in the Administrators group and may open what that
group may (files under `Program Files`, `HKLM`); a process cannot drop a
group of its own token that Windows marks as mandatory. Code that does
run in the host has the user's rights, as before: their files, the
network, every process of the user at the host's level. The policies make
a flaw harder to turn into such code; they are no boundary against code
that is already running.

**Tested** in three places: the host program's own test asks a host it
started for `STATUS` and looks at the same process from outside (its
token's privileges by name, each policy) and has it convert; the worker
test confines a copy of itself as the host does, elevated and as an
ordinary program, and has it start a worker that must have everything
the worker test checks; and the Windows workflow's probe asks the
installed host of each pass (the ordinary one, the elevated ones; on the
runner each started by the text service from inside a job that keeps
what it starts, as in an accessibility helper's, TSU-78), looks at it from
outside and lists its modules (`setup/host-confined`,
`setup/host-confined-outside`, `setup/host-modules`). macOS and Linux:
nothing is taken away yet, and `STATUS` says so with zeros.

## Starting the host

A frontend may start the host when none is running (`Supervisor`). Since
the frontend lives inside somebody else's application and the host
outlives it:

* on Windows the host is created with handle inheritance switched off, so
  it holds none of the application's files, pipes or sockets;
* it starts in its own directory, in its own process group, without a
  console window;
* the program is named by an absolute path and nothing is searched for;
* it is never started when the endpoint is untrusted or the process is
  forbidden from using a host, and starts are rate-limited so that a host
  that dies at once is not restarted in a tight loop.

## Known gaps

* **The inference process on Windows can read what Windows shares with
  every less privileged AppContainer** (the system's own files, among
  them), and its lack of sockets rests on Windows not starting its sockets
  library for such a process, which is observed, not documented; behind
  that, network isolation is Windows' enforcement of AppContainer rules,
  which depends on the firewall service. See
  [The inference process](#the-inference-process).
* **The inference process sees what is typed**, outside secure input.
  The restrictions above are what stands between a flaw in the model's
  runtime and that text leaving the machine.
* **A hostile inference process can degrade conversion and propose words**
  that read as what was typed. It cannot be told apart from a model with
  bad taste.
* **The model file is trusted once its hash matches.** The hash pins the
  file that was evaluated; it says nothing about whether that file is
  benign. It was published by its authors on a model hub, and has not been
  examined beyond running it.
* **The Linux seccomp filter is a deny-list** (above).
* **Crash dumps of the inference process** are forbidden on macOS and
  Linux by the process itself; on Windows nothing forbids them, and they
  would contain the text the model was reading.

* **Unix descriptors without close-on-exec.** A host started by a frontend
  inherits descriptors the application opened without `O_CLOEXEC`. On
  macOS the installed host is a `launchd` agent, started by launchd and
  never by a frontend ([macos-frontend.md](macos-frontend.md#the-launchd-agent)),
  which removes the question there; it remains for a host started by the
  command-line tools.
* **The Linux session check is best-effort.** It reads `/proc` for a
  process id obtained a moment earlier, and means nothing on kernels
  without audit support.
* **Same user, same level.** Not defended against, by decision (see "The
  rule"). On macOS the next step up would be to require the peer's code
  signature via its audit token.
* **Sandboxed processes reach the user's ordinary host** (Windows). The
  bet is that everything a sandboxed request touches there is memory-safe;
  see [B, not C](#b-not-c) for what a bug would give away and
  [When C becomes required](#when-c-becomes-required) for when a separate
  host becomes necessary. The host's own confinement narrows what such a
  bug gives away, not the bet.
* **A low-integrity process can add instances to the sandboxed pipe** and
  so keep sandboxed applications from converting (detected and refused by
  the frontend, not prevented). See [The way in](#the-way-in).
* **Sandboxed applications can test guesses about the user's data** one
  reading at a time, and see coarse timing of the host's other work. See
  [The contract of a sandboxed connection](#the-contract-of-a-sandboxed-connection).
* **Corrections made in sandboxed applications on Windows are not
  learned**, unlike in Microsoft's and Google's input methods, and the
  model does not check conversions there. Both are decisions, described
  in the same place. On macOS, applications in App Sandbox learn like any
  other ([On macOS](#on-macos)).
* **The elevated host trusts its install location.** Nothing checks that
  the host program and dictionary are not writable by unelevated code.
* **The elevated host is still an administrator.** It has given up every
  privilege but one, and takes the mitigation policies, but its token
  keeps the Administrators group, which Windows does not let a process
  drop ([The host's own confinement](#the-hosts-own-confinement)).
* **The host's confinement is checked, not enforced.** A host where a
  step did not take still serves, and says so in its log and in
  `STATUS`; the Windows tests fail on it, a user's machine does not.
* **A dictionary file changed while mapped.** `verify` runs once. A process
  that can write the file can truncate it afterwards and crash the host.
  It has to be the same user (or, for an elevated host, an administrator)
  to do so.
* **Denial of service by squatting** is detected, not prevented.
* **Restricted tokens at medium integrity** are told apart from ordinary
  processes only by looking at the server process's token, which a
  patient squatter can get around by process-id reuse (see "A frontend
  checks the pipe"). No test creates such a process: the check is
  exercised with an elevated process behind an ordinary host's pipe.
* **The macOS temporary-directory cleaner** has not been observed against
  a host that runs for days. The host marks its files as used and exits
  if they disappear all the same. The input method does not depend on
  them: it reaches the host through the agent's Mach service, which no
  cleaner touches, and launchd starts a new host if the old one exits.
  The socket matters there only to the command-line tools.
* **A development build on macOS checks identifiers only, at the host's
  end.** Its host accepts any program signed ad hoc with the input
  method's identifier; only a release has a team to check. The input
  method's end is safe in both: it pins the hash of the host's code.
  `tsubame-host signing` says which kind of build it is, and
  `check-release.sh` refuses a development build.
* **Crash dumps** may contain what was being typed, and now also what was
  learned.
* **The user's data is not encrypted.** It is protected by file permissions
  only: root, a backup, or the disk in someone else's hands reads it.
* **The checks on the data directory are made on paths.** The default
  directory is under the user's home, where only the user can replace a
  path component. `--user-data-dir` in a place others can write to (a
  shared folder) would let them swap a parent directory between the check
  and the use; the option is for tests and unusual setups and is not
  checked for this.
* **Any process that may connect to the ordinary pipe can change the
  user's data** (add dictionary entries, teach, clear). That is every
  process of the same user at the same level, which could also edit the
  files. Sandboxed processes, which could not edit the files, are refused
  all of it at the sandboxed endpoint.
* **Secure input depends on the frontend saying so.** The Windows text
  service does, for the password and PIN input scopes, password edit
  controls, fields closed to input and Windows' secure mode
  ([windows-frontend.md](windows-frontend.md)); a field that none of these
  marks is converted as an ordinary one.

## What is tested, and where

`cargo test` runs these on every CI run (on macOS: every night, and on
demand, in `macos.yml`). "Second user" tests run the test
binary again as another account through `sudo`; "other integrity level"
tests run it again with a copy of the process token at a lowered level.

| | Linux | macOS | Windows |
|---|---|---|---|
| Protocol, codec, limits, mutation test | run | run | run |
| Host against malformed, stalling and silent peers | run | run | run |
| Client against a dead, silent or lying host | run | run | run |
| Real host process: second instance, kill and reconnect, supervisor restart, log contents | run | run | run |
| User data through the host: learning, undo, secure input, off and clear, restart, truncated and garbage files, a killed host keeps what it saved, nothing of it in the log | run | run | run |
| Data directory and files: modes, narrowing of wider modes, symbolic links refused, atomic replacement leaves no temporary file | run | run | n/a |
| Data directory: owner and access-control list (exactly one entry, the user's), an existing open directory is closed | n/a | n/a | run |
| Directory and socket modes, symbolic links, non-sockets, stale socket, lock | run | run | n/a |
| A socket path as long as a socket address holds works; one byte longer is refused by both ends before anything is created; the real host's endpoints fit in the system's per-user directory | run | run | n/a |
| A deleted socket: the listener notices, can still be closed, and leaves a replacement alone; the host exits and the next one starts | run | run | n/a |
| Connecting to a host that has stopped accepting times out | run | n/a (refused at once) | not tested |
| Second user: cannot reach the socket; rejected by credentials when permissions are opened; directory or socket owned by someone else is refused | run | run | n/a |
| Low integrity: denied by the label; the crate refuses inside such a process | n/a | n/a | run |
| Medium cannot open the elevated host's pipe; an elevated client is refused by the ordinary host | n/a | n/a | run |
| A pipe pre-created by a less trusted process, or with the wrong label or owner, is refused by host and frontend | n/a | n/a | run |
| A pipe with the right owner and label whose server process is of another class is refused | n/a | n/a | run |
| Host and frontend both at medium integrity (the everyday case; the test process itself is elevated on the runners) | n/a | n/a | run |
| A client that hides its identity (anonymous impersonation level) is refused | n/a | n/a | run |
| Sandboxed connections through a real host: allow-list, nothing taught, reduced status, limits, hostile clients, a long random session that changes nothing | run | run | n/a (the rules are the host's; the Windows test process is elevated, and an elevated host does not serve sandboxed processes) |
| The sandboxed pipe: a low-integrity process reaches it and not the ordinary one; only an ordinary host serves it; a pipe created by a low-integrity process is refused; a restricted token is refused by the host; a low-integrity process cannot read the user's data files | n/a | n/a | run |
| A real AppContainer and a real low-integrity process (the installed probe): the user's word and lesson apply, commits teach nothing, every refusal, typing through the text service | n/a | n/a | run (Windows workflow) |

| A worker process: what it was given works; the user's files, a file every user may read, writing, connecting a socket (loopback), and new processes are refused from inside it; the same probes succeed without the restrictions (Unix) | run | run | run, from the elevated test and again from a copy of it that is an ordinary program and serves the endpoint for sandboxed applications, as an ordinary host does; also refused there: making any socket (the sockets library does not start), reading its own program by name, the registry keys tried, the pipe every ordinary AppContainer may open, writing to a folder of its own; and readable, as stated: Windows' own files |
| A worker that is killed is noticed; dropping the handle ends it; stopping the host ends the inference process | run | run | run |
| The host program's own confinement: what it says in `STATUS` (protocol 13) and `tsubame-host status`, the same seen from outside (privileges by name, each mitigation policy), and it still converts | run (nothing taken away; zeros) | run (as Linux) | run, from the elevated test; the ordinary case through the worker test's copy and the probe |
| A worker started by a confined process (no privileges, every policy of the host's) has everything the worker test checks | n/a | n/a | run, elevated and as an ordinary program |
| The installed host of each probe pass (ordinary, elevated from a 64-bit and a 32-bit program) is confined, from inside and from outside, and loads only modules from the Windows directory | n/a | n/a | run (Windows workflow; the module list from the 64-bit passes only) |
| The lane through a real host, with a stand-in for the inference program: updates pushed and leading the candidates; a frontend that does not ask is served as before; a moved-on reading abandoned; process killed, crashing, hanging, never starting; no model, wrong file, no program, old processor, a slow start that rests, out of time; secure input sends nothing; learning with the lane | run | run | run |
| The real inference program: refuses a file that is not the model, bad arguments, and being started by hand | run | run | run |
| The real inference program with the real model, through the host (benchmark smoke run) | run | run | run (also from the installed package, by the elevated programs' host and by a host started from an ordinary program) |
| The messages between host and inference process: codec tests, fuzz seeds | run | run | run |
| The Mach service: a socket pair handed over and checked at both ends; a sender of another session or version refused; code signing requirements met and unmet at either end, and a host whose code hash is not the one pinned; a name launchd does not keep reported; a launchd job serving it, killed and started again; two other hosts under the same name (the host's identifier with other code, another identifier) refused by a frontend, and a client signed only by the linker refused by the host; a program in App Sandbox with the input method's entitlements and its own identifier is refused by the host and refused the socket and the network | n/a | run (the `frontend` job of `macos.yml`, macOS 15 and 26) | n/a |

Not tested anywhere, because the CI runners cannot produce the situation
or no test was written for it: a second login session; a real Store
application, the Start menu's search box or Settings (the probe runs in an
AppContainer of its own); a process with a restricted token *talking to
the ordinary pipe* (the sandboxed pipe's refusal is tested); a second
Windows user; a system or
service account; a temporary-directory cleaner at work; a second user
trying to read the data directory (the modes and the access-control list
are checked, the attempt itself is not made); a crash in the middle of
replacing a file (the sequence is write, flush, rename, and each step is
tested, but no test kills the process between them); an elevated Windows
host declining user data (the runners' test processes are elevated, so the
ordinary case is what cannot be told apart there); the inference process
on a kernel without Landlock or seccomp (that it then refuses to run is
tested only through the decision, with the bits such a kernel would give,
and through a stand-in that reports less to the host); a model file built to attack the
runtime (the hash check is tested, with a file that is merely different);
the inference process reaching anything but the loopback interface (no
test makes a connection off the machine, by the rule that tsubame uses no
network); its AppContainer with the Windows firewall service stopped; a
real user's host on a machine where UAC is on (the "ordinary program" of
the tests is made by the elevated test from its own token: the
Administrators group for deny only, no privileges, medium integrity, the
token its user's, which is what UAC gives a program, but not UAC's own
token).

## Fuzzing

`fuzz/` holds libFuzzer targets for the request decoder, the reply decoder
and the frame splitter of the protocol, and for the same three of the
messages between the host and the inference process (`wire_request`, which
is what the inference process parses, `wire_reply`, which is what the host
parses, and `wire_frames`). A seventh, `sandboxed_session`, runs a whole
host in the fuzzing process and sends it request sequences through the
endpoint for sandboxed processes, checking the rules of [Sandboxed
processes](#sandboxed-processes) after every input (Unix socket in place of
the pipe). They run on a schedule and on demand in CI (the `Fuzz` workflow)
and by hand:

```
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
```
