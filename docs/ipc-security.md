# Security of the engine host and its IPC

The engine host sees everything the user types into every application,
passwords typed into ordinary text fields included, and hands text back
that those applications insert. This document says who is allowed to talk
to it, how that is enforced on each operating system, what is tested, and
where the gaps are. The wire format is in [ipc-protocol.md](ipc-protocol.md);
the code is in `crates/tsubame-ipc/src/transport` and `crates/tsubame-host`.

**Review status.** This design and its implementation were written by an AI
model, and the checking described here (the tests, the fuzzing, a second
reading of the code) was also done by AI models. No human security reviewer
has examined it yet. Treat it as a careful first version awaiting that
review, not as an audited one.

## The rule

**A frontend and a host talk to each other only if they are the same user
in the same login session.** On Windows they must also be of the same
*integrity class* (below).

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

There is no network code anywhere in tsubame. The transports are local by
construction: a Unix domain socket has no address another machine can
reach, and the Windows pipe is created with `PIPE_REJECT_REMOTE_CLIENTS`.

## Unix: macOS and Linux

**Where.** `<base>/tsubame-<uid>[-<session>]/host.sock`, with `host.lock`
beside it. `<base>` is the per-user temporary directory on macOS
(`confstr(_CS_DARWIN_USER_TEMP_DIR)`), `$XDG_RUNTIME_DIR` on Linux, and
`/tmp` if neither exists.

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

## Windows

**Where.** `\\.\pipe\tsubame-host-<user SID>-<session id>-<m|h>`. The name
separates users, sessions and integrity classes so that two legitimate
hosts never collide. It protects nothing: any process may ask for any pipe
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
    the **same** user, which the DACL cannot tell apart.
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
| AppContainer (Store/UWP applications, parts of the shell), low or untrusted integrity (browser sandboxes, Protected Mode), restricted tokens | Sandboxed | **No**, in this version |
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
an elevation of privilege. That is a requirement on the installer and is
not checked by code yet.

**Why sandboxed processes are refused.** A low-integrity or AppContainer
process is one that Windows, or the application itself, has decided not to
trust with the user's data. Letting it into the host that serves the user's
ordinary applications would make the host's parser and converter an escape
route from every sandbox on the machine into a process that sees all of the
user's typing, and would make any state the host shares between
connections (none today; learning, later) a channel out of the sandbox.
Two independent mechanisms keep them out: the DACL names only the user, and
an AppContainer token also needs an entry for its package (or for `ALL
APPLICATION PACKAGES`) to be granted anything; and the label denies every
process below the host's level. The frontend does not even try: it reports
"forbidden" and passes keys through.

The cost is real and should not be glossed over: **in this version there
is no conversion inside Store/UWP applications, parts of the Windows shell
that run in AppContainers, or sandboxed browser processes that host text
input.** Supporting them properly means a *second* endpoint with its own
descriptor (label low, an entry for application packages) served under a
stricter contract: connections marked untrusted, never any learning from
them or user-dictionary content to them, tighter limits, and a fuzzed
parser as the stated boundary. That is a design decision for the Windows
frontend work, not something to switch on by loosening the descriptor.

**System processes** (the logon screen, the secure desktop, services) are
refused because a per-user host must not be reachable from, or started by,
a context that is not the user's.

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

## The user's data

Since protocol version 2 the host keeps a user dictionary and what it
learned from commits ([user-data.md](user-data.md)). That changes what a
connection is worth: a process that can connect could already read what the
user types into it; now it can also add words to the user's dictionary,
switch learning off or clear it, and teach the converter by committing.
What it still cannot do is *read* what was learned: no message returns it
(the user dictionary can be listed; that is its purpose). The rule about
who may connect is unchanged and now carries this too.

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
  inherited). Protected: nothing is inherited from the parent. An elevated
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

What this does not cover: crash dumps taken by the operating system contain
process memory, and the composition is in it.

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

* **Unix descriptors without close-on-exec.** A host started by a frontend
  inherits descriptors the application opened without `O_CLOEXEC`. On
  macOS the host should be started by `launchd` as a per-user agent rather
  than by the frontend, which removes the question; that belongs to the
  macOS frontend work.
* **The Linux session check is best-effort.** It reads `/proc` for a
  process id obtained a moment earlier, and means nothing on kernels
  without audit support.
* **Same user, same level.** Not defended against, by decision (see "The
  rule"). On macOS the next step up would be to require the peer's code
  signature via its audit token.
* **Sandboxed applications on Windows get no conversion.** See above.
* **The elevated host trusts its install location.** Nothing checks that
  the host program and dictionary are not writable by unelevated code.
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
  if they disappear all the same, but the better arrangement is the one
  in the first item of this list: a `launchd` agent.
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
* **Any process that may connect can change the user's data** (add
  dictionary entries, teach, clear). That is every process of the same
  user at the same level, which could also edit the files; but through the
  host it needs no file access, which matters for sandboxed-but-connected
  processes if those are ever allowed.
* **Secure input depends on the frontend saying so.** There are no
  frontends yet, so today nothing detects a password field.

## What is tested, and where

`cargo test` runs these on every CI run. "Second user" tests run the test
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
| A deleted socket: the listener notices, can still be closed, and leaves a replacement alone; the host exits and the next one starts | run | run | n/a |
| Connecting to a host that has stopped accepting times out | run | n/a (refused at once) | not tested |
| Second user: cannot reach the socket; rejected by credentials when permissions are opened; directory or socket owned by someone else is refused | run | run | n/a |
| Low integrity: denied by the label; the crate refuses inside such a process | n/a | n/a | run |
| Medium cannot open the elevated host's pipe; an elevated client is refused by the ordinary host | n/a | n/a | run |
| A pipe pre-created by a less trusted process, or with the wrong label or owner, is refused by host and frontend | n/a | n/a | run |
| A pipe with the right owner and label whose server process is of another class is refused | n/a | n/a | run |
| Host and frontend both at medium integrity (the everyday case; the test process itself is elevated on the runners) | n/a | n/a | run |
| A client that hides its identity (anonymous impersonation level) is refused | n/a | n/a | run |

Not tested anywhere, because the CI runners cannot produce the situation
or no test was written for it: a second login session; a real AppContainer
process (the low-integrity tests cover the label, not the package entry);
a process with a restricted token; a second Windows user; a system or
service account; a temporary-directory cleaner at work; a second user
trying to read the data directory (the modes and the access-control list
are checked, the attempt itself is not made); a crash in the middle of
replacing a file (the sequence is write, flush, rename, and each step is
tested, but no test kills the process between them); an elevated Windows
host declining user data (the runners' test processes are elevated, so the
ordinary case is what cannot be told apart there).

## Fuzzing

`fuzz/` holds libFuzzer targets for the request decoder, the reply decoder
and the frame splitter. They run on a schedule and on demand in CI (the
`Fuzz` workflow) and by hand:

```
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
```
