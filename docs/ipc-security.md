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
(llama.cpp, which the inference process is built from, is compiled without
its download and server code; and that process is the one that is forbidden
to create sockets at all, where the system lets it be.)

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

**The input history** (protocol version 5, [suggestions.md](suggestions.md))
is the first user data that holds what the user *wrote*: whole commits and
their phrases. A connection that asks for suggestions gets, with each
composition, the history's heaviest phrases that begin with what it typed.
So a process that can connect can read much of the history, one prefix at
a time. That includes phrases the user typed into other applications.

This is no wider than the trust a connection already had: it sees what
the user types into it, it can list the user dictionary, and the rule
about who may connect has not changed. It is still more than before, and
it sets these conditions:

* **Sandboxed processes stay out.** If a second endpoint for sandboxed
  applications is built (see [Sandboxed and elevated
  processes](#sandboxed-and-elevated-processes) and the Windows frontend's
  plan), its connections must get no history and no user-dictionary
  suggestions. At most they may get the system dictionary's. They must
  also be refused the requests that change or reveal the user's data:
  * `FORGET_SUGGESTION`, `CLEAR_HISTORY`, and `SET_SETTING` (the
    suggestion settings among the user's settings);
  * `SUGGESTION_STATUS`, which reveals the size of the history;
  * the learning and user-dictionary requests of version 2.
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
is typed reaches the runtime only as token numbers of a fixed vocabulary;
that is a far narrower way in than the file, and it is not relied on.) A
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
  environment (Unix: empty), a working directory that is not the user's,
  standard error discarded. It gets no dictionary, no user dictionary, no
  learning data, and is not told which application is being typed into.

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
model if it could not be done (state "no sandbox" in `NEURAL_STATUS`;
Linux is the exception, below). The right-hand column is what the probe in
`crates/tsubame-ipc/tests/worker.rs` observed on the CI runners: it runs
inside a worker and tries each thing.

| | How | Observed on CI |
|---|---|---|
| **Windows** | The host starts the process with a *restricted token* (all privileges removed; restricting SIDs Users, Everyone and RESTRICTED, so that an access check must also pass without the user's own SID), at *low integrity*, inside a *job object* (one process, no clipboard, no window handles of others, no desktop or global atoms, killed with the host), with an explicit list of two inherited handles, at below-normal priority. The process checks that its token is restricted, low and in a job before doing anything. | The user's own files cannot be read or listed, nothing can be written, no process can be started. **A file every user may read can be read. Sockets can be created.** |
| **macOS** | The process applies the system's pure-computation sandbox profile to itself (`sandbox_init`) before reading anything; lowers its priority; forbids core dumps. | No file can be opened, read, listed or even examined; no socket of any kind; no process. |
| **Linux** | The process sets no-new-privileges and not-dumpable, then Landlock (no file-system access, no TCP, no signals or abstract sockets outside itself, as far as the kernel's Landlock goes) and a seccomp filter (no sockets, no `open`, no `exec`, no `fork`, no `ptrace` and the like); lowers its priority. | No file, no socket, no process. |

The two gaps on Windows are real, and they are the reason the table has
that column.

* *Sockets.* Nothing in a restricted token or a job object stops a process
  from creating a socket. What would is an AppContainer (without the
  network capabilities) or a firewall rule. The installer adds two firewall
  rules that block the installed `tsubame-infer.exe` in both directions,
  and `diagnose.ps1` reports whether they are there. That the rules are
  present is checked on CI; **that they stop a connection is not tested**,
  and a host run from a build directory has no such rule at all. A
  compromised inference process on Windows must therefore be assumed able
  to send what it is shown, until this is an AppContainer.
* *Files every user may read.* The restricted token keeps out what belongs
  to the user (the profile, tsubame's data directory, the host's pipes and
  process). Windows itself, installed programs and anything else readable
  by the Users group stay readable. They are not the user's data, but "no
  access to anything but the model file" is not what Windows gives here.

On Linux each mechanism is used if the kernel has it, and
`NEURAL_STATUS` reports which are in force, instead of refusing to run:
Linux is a development platform, and containers without Landlock or
seccomp are common there. The seccomp filter is a list of calls that are
refused, not a list of the few that are allowed: a new system call that
does what a listed one did is not covered until it is added. Landlock
closes the file system independently of that list.

**Only designed, not built.**

* Windows: an AppContainer for the inference process (closes both gaps
  above; needs the model file and the program to carry an entry for the
  container, which is an installer matter), and
  `PROCESS_MITIGATION` policies (no dynamic code, no Win32k calls).
* macOS: a hardened-runtime signature without entitlements, so that the
  process cannot be handed a library or be debugged; the sandbox call that
  is used is one Apple marks as deprecated, though it is what the system's
  own tools still use.
* Linux: an allow-list filter.
* All: the model computes on the CPU only. A GPU backend would need device
  access that the pure-computation profile and the restricted token do
  not give, and was switched off for that reason.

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
(the times are in the README); nothing is cached that could be made stale.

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

* **The inference process on Windows can create sockets and read files
  that every user may read.** See [The inference
  process](#the-inference-process). The firewall rules the installer adds
  have not been tested to stop anything.
* **The inference process sees what is typed**, outside secure input.
  The restrictions above are what stands between a flaw in the model's
  runtime and that text leaving the machine; on Windows that is, today,
  the firewall rule.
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

| A worker process: what it was given works; files, sockets and new processes are refused from inside it; the same probes succeed without the restrictions (Unix) | run | run | run (sockets and world-readable files: asserted to be *possible*, as documented) |
| A worker that is killed is noticed; dropping the handle ends it; stopping the host ends the inference process | run | run | run |
| The lane through a real host, with a stand-in for the inference program: updates pushed and leading the candidates; a frontend that does not ask is served as before; a moved-on reading abandoned; process killed, crashing, hanging, never starting; no model, wrong file, no program, old processor, too slow, out of time; secure input sends nothing; learning with the lane | run | run | run |
| The real inference program: refuses a file that is not the model, bad arguments, and being started by hand | run | run | run |
| The real inference program with the real model, through the host (benchmark smoke run) | run | run | run (also from the installed package) |
| The messages between host and inference process: codec tests, fuzz seeds | run | run | run |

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
ordinary case is what cannot be told apart there); whether the Windows
firewall rules stop the inference program from connecting anywhere; the
inference process on a kernel without Landlock or seccomp; a model file
built to attack the runtime (the hash check is tested, with a file that is
merely different); a host that is not elevated starting the inference
process on Windows (the runners' shells are elevated; the restricted token
is made from whatever token the host has, and the Administrators group in
it is turned into a deny-only group, but the ordinary case is, again, the
one the runners cannot show).

## Fuzzing

`fuzz/` holds libFuzzer targets for the request decoder, the reply decoder
and the frame splitter of the protocol, and for the same three of the
messages between the host and the inference process (`wire_request`, which
is what the inference process parses, `wire_reply`, which is what the host
parses, and `wire_frames`). They run on a schedule and on demand in CI (the
`Fuzz` workflow) and by hand:

```
cargo install cargo-fuzz --locked
cargo +nightly fuzz run decode_request -- -max_total_time=60
```
