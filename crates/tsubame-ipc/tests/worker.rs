//! Worker processes: what one is given, what it cannot do, and how it ends.
//!
//! This file is both sides. Started by Cargo it runs the tests; started
//! again by them with `--probe` it is the worker, which tries to read a
//! file, write one, connect to a TCP port and start a process, and reports
//! each outcome over its pipe. (That is why the test has no harness: the
//! lockdown must run on the main thread, before any other thread exists,
//! as it does in a real worker.)
//!
//! The assertions are the table in `docs/ipc-security.md`, per operating
//! system, including what is *not* taken away. On macOS and Linux a second
//! run without the lockdown shows that the same probes succeed when nothing
//! stops them, so that a "denied" is a finding and not a broken probe.
//!
//! On Windows, where the host takes the rights away and the worker only
//! checks, the test is run twice: as it is started (elevated, on the CI
//! runners) and again from a copy of itself that runs as an ordinary
//! program does (medium integrity, the Administrators group for deny only,
//! no privileges), which is how the engine host runs on a user's machine.
//! Both are run once more from a copy that first confines itself as the
//! engine host does as it starts (`tsubame_ipc::confine`: no privileges,
//! mitigation policies), since that is the process workers are really
//! started from.
//!
//! The TCP and UDP sockets are on the loopback interface and exist only to
//! have something to be refused. On Windows there is also a named pipe that
//! every AppContainer may open, as the host's endpoint for sandboxed
//! applications is, which the worker must not be able to open.
//!
//! On macOS the worker also looks up Mach services, as an XPC connection
//! to one does: system services, and the engine host's own when the test
//! is given its name in `TSUBAME_TEST_HOST_SERVICE` (on CI, while the
//! bundle's launchd agent is installed). The run without the lockdown is
//! the control there too: it must find the host's service and the user's
//! preferences service.
//!
//! Probe arguments: `<mode> <readable file> <writable directory> <tcp
//! port> <world-readable file> <udp port> <pipe name> <host's Mach service
//! or ->`. Modes: `locked` (the normal sequence), `open` (no lockdown),
//! `stall` (locked, then sleeps; on Windows it first reports the ids of
//! its main thread and of a second, sleeping one), `hog` (locked, then
//! takes ever more memory and writes to it), `none` (exits at once). The
//! report is lines of `name=value`, ended by `end=`; after it the probe
//! echoes what it is sent until the pipe closes.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tsubame_ipc::transport::Connection;
use tsubame_ipc::worker::{self, Worker, restriction};

const TIMEOUT: Duration = Duration::from_secs(30);

/// Given to a copy of this test that must find itself running as an
/// ordinary, not elevated, program.
#[cfg(windows)]
const AS_ORDINARY: &str = "--as-ordinary-program";

/// Given to a copy of this test that tries to open a worker's process and
/// threads, from a lower integrity level than the worker's host; then the
/// worker's process id, and the ids of two of its threads.
#[cfg(windows)]
const TRY_OPEN: &str = "--try-open";

/// Given to a copy of this test that first takes away from itself what the
/// engine host takes away as it starts (`tsubame_ipc::confine`), and then
/// starts workers as the host does.
#[cfg(windows)]
const CONFINED: &str = "--confined";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--probe") {
        probe(&args[1..]);
        return;
    }
    #[cfg(windows)]
    if args.first().is_some_and(|arg| arg == TRY_OPEN) {
        std::process::exit(lower::try_open(&args[1..]));
    }
    // The host confines itself before it serves anything.
    #[cfg(windows)]
    if args.iter().any(|arg| arg == CONFINED) {
        confined::confine_this_process();
    }
    // An ordinary host serves the endpoint for sandboxed applications, and
    // lets every AppContainer identify it for that (it changes the access
    // lists of its own process and token); the copy does the same before
    // it starts workers, as the host does.
    #[cfg(windows)]
    let _sandboxed_endpoint = args.iter().any(|arg| arg == AS_ORDINARY).then(|| {
        ordinary::check_this_process();
        ordinary::serve_sandboxed_endpoint()
    });
    let tests: &[(&str, fn())] = &[
        (
            "a_locked_down_worker_has_only_what_it_was_given",
            a_locked_down_worker_has_only_what_it_was_given,
        ),
        #[cfg(unix)]
        (
            "the_probes_succeed_without_the_lockdown",
            the_probes_succeed_without_the_lockdown,
        ),
        #[cfg(windows)]
        (
            "a_less_trusted_process_cannot_open_the_worker",
            lower::a_less_trusted_process_cannot_open_the_worker,
        ),
        #[cfg(windows)]
        (
            "an_ordinary_program_starts_a_worker_that_has_only_what_it_was_given",
            ordinary::an_ordinary_program_starts_a_worker_that_has_only_what_it_was_given,
        ),
        #[cfg(windows)]
        (
            "a_confined_host_starts_a_worker_that_has_only_what_it_was_given",
            confined::a_confined_host_starts_a_worker_that_has_only_what_it_was_given,
        ),
        #[cfg(windows)]
        (
            "an_ordinary_confined_host_starts_a_worker_that_has_only_what_it_was_given",
            confined::an_ordinary_confined_host_starts_a_worker_that_has_only_what_it_was_given,
        ),
        #[cfg(unix)]
        (
            "a_worker_that_takes_ever_more_memory_is_ended",
            a_worker_that_takes_ever_more_memory_is_ended,
        ),
        (
            "a_killed_worker_is_noticed_at_once",
            a_killed_worker_is_noticed_at_once,
        ),
        (
            "dropping_the_handle_ends_the_worker",
            dropping_the_handle_ends_the_worker,
        ),
        (
            "a_program_must_be_named_by_its_full_path",
            a_program_must_be_named_by_its_full_path,
        ),
    ];
    // Arguments that are not options select tests by substring, as with
    // the standard harness.
    let filters: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let mut failed = 0;
    for (name, test) in tests {
        if !filters.is_empty() && !filters.iter().any(|filter| name.contains(filter.as_str())) {
            continue;
        }
        let passed = catch_unwind(AssertUnwindSafe(test)).is_ok();
        println!("test {name} ... {}", if passed { "ok" } else { "FAILED" });
        failed += usize::from(!passed);
    }
    if failed > 0 {
        println!("{failed} test(s) failed");
        std::process::exit(1);
    }
}

// --- the worker ---------------------------------------------------------------

fn outcome<T>(result: std::io::Result<T>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(error) => format!("denied:{:?}", error.kind()),
    }
}

fn say(channel: &Connection, name: &str, value: &str) {
    let _ = channel.write_all(format!("{name}={value}\n").as_bytes(), TIMEOUT);
}

/// The worker's `main`. `args` are the arguments after `--probe`.
fn probe(args: &[String]) {
    let Ok(mut inherited) = worker::inherit() else {
        std::process::exit(3);
    };
    let channel = &inherited.channel;
    let mode = args.first().map_or("locked", String::as_str);
    if mode == "none" {
        return;
    }
    if mode != "open" {
        match worker::lockdown() {
            Ok(bits) => say(channel, "restrictions", &format!("{bits:#x}")),
            Err(error) => {
                say(channel, "lockdown", error.0);
                say(channel, "end", "");
                std::process::exit(4);
            }
        }
    }
    if mode == "hog" {
        hog(channel);
    }
    if mode == "stall" {
        #[cfg(windows)]
        {
            say(channel, "main-thread", &lower::this_thread().to_string());
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(lower::this_thread());
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            });
            if let Ok(thread) = receiver.recv() {
                say(channel, "thread", &thread.to_string());
            }
        }
        say(channel, "end", "");
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    if mode != "echo" {
        let readable = args.get(1).map_or("", String::as_str);
        let directory = args.get(2).map_or("", String::as_str);
        let port: u16 = args.get(3).and_then(|p| p.parse().ok()).unwrap_or(0);
        let world_readable = args.get(4).map_or("", String::as_str);
        let udp_port: u16 = args.get(5).and_then(|p| p.parse().ok()).unwrap_or(0);
        #[cfg(windows)]
        let pipe = args.get(6).map_or("", String::as_str);

        // What it was given still works.
        let mut head = [0u8; 4];
        let given = inherited.file.read(&mut head).map(|n| head[..n].to_vec());
        say(channel, "given-file", &format!("{given:?}"));
        say(
            channel,
            "thread",
            &outcome(
                std::thread::Builder::new()
                    .spawn(|| 6 * 7)
                    .and_then(|thread| thread.join().map_err(|_| std::io::ErrorKind::Other.into())),
            ),
        );
        let memory = vec![1u8; 32 << 20];
        say(
            channel,
            "memory",
            &memory
                .iter()
                .map(|&b| u64::from(b))
                .sum::<u64>()
                .to_string(),
        );
        // Twice the limit, asked for and not touched: without the limit,
        // the system promises it.
        let mut beyond: Vec<u8> = Vec::new();
        say(
            channel,
            "memory-beyond-limit",
            if beyond
                .try_reserve_exact(2 * worker::MEMORY_LIMIT as usize)
                .is_ok()
            {
                "ok"
            } else {
                "denied:alloc"
            },
        );
        drop(beyond);

        // What it was not given.
        say(channel, "read-file", &outcome(std::fs::read(readable)));
        say(channel, "stat-file", &outcome(std::fs::metadata(readable)));
        say(
            channel,
            "read-world-readable",
            &outcome(std::fs::read(world_readable)),
        );
        say(
            channel,
            "list-directory",
            &outcome(std::fs::read_dir(directory)),
        );
        say(
            channel,
            "write-file",
            &outcome(std::fs::write(
                Path::new(directory).join("written-by-worker"),
                b"x",
            )),
        );
        let program = std::env::current_exe().unwrap_or_default();
        // Without `--probe`, the child would run the tests; it never gets
        // that far where it matters.
        say(
            channel,
            "start-process",
            &outcome(
                std::process::Command::new(&program)
                    .args(["--probe", "none"])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .and_then(|mut child| child.wait()),
            ),
        );
        #[cfg(target_os = "linux")]
        linux::probe(channel, &inherited.file, readable, directory);
        #[cfg(target_os = "macos")]
        mach::probe(channel, args.get(7).map_or("-", String::as_str));
        #[cfg(windows)]
        {
            // What Windows shares with every AppContainer: its own files.
            let root = std::env::var("SystemRoot").unwrap_or_default();
            say(
                channel,
                "read-system-file",
                &outcome(std::fs::read(Path::new(&root).join("win.ini"))),
            );
            say(
                channel,
                "list-system-directory",
                &outcome(std::fs::read_dir(Path::new(&root).join("System32"))),
            );
            say(
                channel,
                "read-system-library",
                &outcome(std::fs::read(
                    Path::new(&root).join("System32").join("kernel32.dll"),
                )),
            );
            // This program's own file, by its name.
            say(
                channel,
                "read-own-program",
                &outcome(std::fs::read(&program)),
            );
            // A pipe that every AppContainer may open, as the host's
            // endpoint for sandboxed applications is.
            say(
                channel,
                "open-app-container-pipe",
                &outcome(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(pipe),
                ),
            );
            say(channel, "write-own-storage", &storage::write_own());
            say(
                channel,
                "registry-user",
                &registry::read(
                    "HKCU",
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer",
                ),
            );
            say(
                channel,
                "registry-user-environment",
                &registry::read("HKCU", "Environment"),
            );
            say(
                channel,
                "registry-machine",
                &registry::read("HKLM", "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            );
        }
        say(
            channel,
            "environment",
            &std::env::vars_os().count().to_string(),
        );
        // Last: in a less privileged AppContainer, Windows will not start
        // its sockets library, and the standard library panics on that.
        network(channel, port, udp_port);
        // Last of all: becoming another program, which needs no new
        // process. Where that is allowed, this process turns into one that
        // reports nothing more, and the test finds the report cut short.
        // (macOS's kernel answers no question about it from outside:
        // packaging/macos/check-inference.sh.)
        #[cfg(unix)]
        if mode != "open" {
            use std::os::unix::process::CommandExt;
            let error = std::process::Command::new(&program)
                .args(["--probe", "none"])
                .exec();
            say(channel, "replace-program", &outcome::<()>(Err(error)));
        }
    }
    say(channel, "end", "");
    let mut buffer = [0u8; 256];
    loop {
        match channel.read(&mut buffer, None) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if channel.write_all(&buffer[..n], TIMEOUT).is_err() {
                    return;
                }
            }
        }
    }
}

/// Takes memory 64 MiB at a time and writes to all of it (numbers that do
/// not compress, for macOS's memory compressor), about every 50 ms, saying
/// how much it holds after each step, up to twice [`worker::MEMORY_LIMIT`]
/// or until it is ended.
fn hog(channel: &Connection) -> ! {
    const STEP: usize = 64 << 20;
    let mut held: Vec<Vec<u64>> = Vec::new();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    while ((held.len() * STEP) as u64) < 2 * worker::MEMORY_LIMIT {
        let mut block = vec![0u64; STEP / 8];
        for word in &mut block {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *word = state;
        }
        held.push(block);
        say(
            channel,
            "held-mib",
            &(held.len() * (STEP >> 20)).to_string(),
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    say(channel, "end", "");
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Mach services, looked up as an XPC connection to one looks them up (the
/// sandbox's `mach-lookup`): the host's own, if the test was given its
/// name, and system services that lead to the network or to the user's
/// preferences.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mach {
    use std::ffi::{CString, c_char, c_int};

    use super::{Connection, say};

    pub const SYSTEM: [&str; 3] = [
        "com.apple.cfprefsd.agent",
        "com.apple.dnssd.service",
        "com.apple.nsurlsessiond",
    ];

    unsafe extern "C" {
        static bootstrap_port: u32;
        static mach_task_self_: u32;
        fn bootstrap_look_up(bootstrap: u32, name: *const c_char, port: *mut u32) -> c_int;
        fn mach_port_deallocate(task: u32, name: u32) -> c_int;
    }

    /// "ok", or "denied:<the bootstrap server's error code>".
    fn look_up(name: &str) -> String {
        let Ok(name) = CString::new(name) else {
            return "denied:name".to_string();
        };
        let mut port = 0u32;
        // SAFETY: the name is NUL-terminated and outlives the call; `port`
        // is a valid place for the right the call returns.
        let rc = unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &raw mut port) };
        if rc != 0 {
            return format!("denied:{rc}");
        }
        // SAFETY: `port` is a send right this process now holds and does
        // not use.
        unsafe { mach_port_deallocate(mach_task_self_, port) };
        "ok".to_string()
    }

    pub fn probe(channel: &Connection, host: &str) {
        if host != "-" {
            say(channel, "lookup-host", &look_up(host));
        }
        for name in SYSTEM {
            say(channel, &format!("lookup:{name}"), &look_up(name));
        }
    }
}

/// The host's Mach service, for the probe to look up: on CI while the
/// bundle's agent is installed.
#[cfg(target_os = "macos")]
fn host_service() -> Option<String> {
    std::env::var("TSUBAME_TEST_HOST_SERVICE")
        .ok()
        .filter(|name| !name.is_empty())
}

/// Runs one attempt on a thread of its own, so that a panic inside the
/// standard library (which panics when Windows will not start its
/// sockets library) is reported as a denial rather than ending the probe.
fn guarded(attempt: impl FnOnce() -> String + Send + 'static) -> String {
    match std::thread::spawn(attempt).join() {
        Ok(outcome) => outcome,
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("?");
            format!("denied:Panic({})", message.replace('\n', " "))
        }
    }
}

/// The network, loopback included: connecting, listening, datagrams.
fn network(channel: &Connection, port: u16, udp_port: u16) {
    #[cfg(windows)]
    say(channel, "winsock", &winsock::start());
    say(
        channel,
        "tcp-connect",
        &guarded(move || {
            outcome(std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_secs(2),
            ))
        }),
    );
    say(
        channel,
        "tcp-listen",
        &guarded(|| outcome(TcpListener::bind(("127.0.0.1", 0)))),
    );
    say(
        channel,
        "udp-socket",
        &guarded(|| outcome(UdpSocket::bind(("127.0.0.1", 0)))),
    );
    say(
        channel,
        "udp-send",
        &guarded(move || {
            outcome(
                UdpSocket::bind(("127.0.0.1", 0))
                    .and_then(|socket| socket.send_to(b"worker", ("127.0.0.1", udp_port))),
            )
        }),
    );
}

/// Starting Windows's sockets library, as the standard library does
/// before its first socket.
#[cfg(windows)]
#[allow(unsafe_code)]
mod winsock {
    use windows_sys::Win32::Networking::WinSock::{WSADATA, WSAStartup};

    /// "ok", or "denied:<error code>".
    pub fn start() -> String {
        // SAFETY: WSADATA is plain data, for which all zeroes is a value.
        let mut data: WSADATA = unsafe { std::mem::zeroed() };
        // SAFETY: `data` is a valid place for the result. The library
        // stays started for the rest of this short-lived process.
        let started = unsafe { WSAStartup(0x202, &raw mut data) };
        if started == 0 {
            "ok".to_string()
        } else {
            format!("denied:{started}")
        }
    }
}

/// Reading a registry key from inside a worker.
#[cfg(windows)]
#[allow(unsafe_code)]
mod registry {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumValueW,
        RegOpenKeyExW,
    };

    /// Opens `root\path` for reading and reads the name of its first
    /// value: "ok", or "denied:<error code>".
    pub fn read(root: &str, path: &str) -> String {
        let root = if root == "HKCU" {
            HKEY_CURRENT_USER
        } else {
            HKEY_LOCAL_MACHINE
        };
        let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: `path` is NUL-terminated; `key` is a valid place for the
        // result, which is closed below.
        let opened = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ, &raw mut key) };
        if opened != 0 {
            return format!("denied:{opened}");
        }
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: `key` is open; `name` is writable for `length` units;
        // the other outputs are documented as optional.
        let read = unsafe {
            RegEnumValueW(
                key,
                0,
                name.as_mut_ptr(),
                &raw mut length,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        // SAFETY: `key` is open and closed once.
        unsafe { RegCloseKey(key) };
        if read == 0 || read == 259 {
            // 259: no values, which is a successful read too.
            "ok".to_string()
        } else {
            format!("denied-enumerating:{read}")
        }
    }
}

/// The folder of this process's AppContainer profile, from inside it.
#[cfg(windows)]
#[allow(unsafe_code)]
mod storage {
    use std::path::PathBuf;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::Isolation::GetAppContainerFolderPath;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TOKEN_APPCONTAINER_INFORMATION, TokenAppContainerSid,
    };

    fn text(pointer: *const u16) -> Vec<u16> {
        let mut length = 0;
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe {
            while *pointer.add(length) != 0 {
                length += 1;
            }
            std::slice::from_raw_parts(pointer, length).to_vec()
        }
    }

    /// Asks Windows where this process's AppContainer keeps its files and
    /// tries to write one there: "ok", or "denied:..." with why not.
    pub fn write_own() -> String {
        let mut buffer = [0u64; 32];
        let mut written = 0u32;
        // SAFETY: the pseudo handle of this process's token is valid for
        // queries; `buffer` is writable for the length passed and aligned.
        // The strings Windows allocates are leaked: the probe ends soon.
        unsafe {
            if GetTokenInformation(
                -4isize as HANDLE,
                TokenAppContainerSid,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer) as u32,
                &raw mut written,
            ) == 0
            {
                return "denied:no-appcontainer-sid".into();
            }
            let sid = (*buffer.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer;
            let mut sid_text: *mut u16 = std::ptr::null_mut();
            if sid.is_null() || ConvertSidToStringSidW(sid, &raw mut sid_text) == 0 {
                return "denied:no-appcontainer-sid".into();
            }
            let mut path: *mut u16 = std::ptr::null_mut();
            let hr = GetAppContainerFolderPath(sid_text, &raw mut path);
            if hr < 0 || path.is_null() {
                return format!("denied:no-folder:{hr:#010x}");
            }
            let folder = PathBuf::from(String::from_utf16_lossy(&text(path)));
            match std::fs::write(folder.join("written-by-worker"), b"x") {
                Ok(()) => format!("ok:{}", folder.display()),
                Err(error) => format!("denied:{:?}", error.kind()),
            }
        }
    }
}

/// A named pipe that admits every AppContainer: read and write for `ALL
/// APPLICATION PACKAGES`, labelled low, as the host's endpoint for sandboxed
/// applications is (`sandboxed_pipe_sddl` in the transport). Everyone else
/// may use it too, which only makes it easier to open: what keeps a worker
/// out is the AppContainer half of the check.
#[cfg(windows)]
#[allow(unsafe_code)]
mod app_container_pipe {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    pub struct Pipe {
        pub name: String,
        _server: OwnedHandle,
    }

    pub fn create(tag: &str) -> Pipe {
        let name = format!(r"\\.\pipe\tsubame-worker-test-{}-{tag}", std::process::id());
        let sddl: Vec<u16> = "D:P(A;;GA;;;WD)(A;;0x12008b;;;AC)S:(ML;;NWNR;;;LW)"
            .encode_utf16()
            .chain([0])
            .collect();
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: both strings are NUL-terminated; the descriptor the first
        // call allocates outlives the second call and is freed once; the
        // handle is owned by the `OwnedHandle` made from it.
        unsafe {
            let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            assert_ne!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &raw mut descriptor,
                    std::ptr::null_mut(),
                ),
                0
            );
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let handle = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                512,
                512,
                0,
                &raw const attributes,
            );
            let error = std::io::Error::last_os_error();
            LocalFree(descriptor);
            assert_ne!(handle, INVALID_HANDLE_VALUE, "{error}");
            Pipe {
                name,
                _server: OwnedHandle::from_raw_handle(handle),
            }
        }
    }
}

/// The AppContainer profiles of workers that are registered for this user:
/// their folders and their registrations. There should be none once a
/// worker has started.
#[cfg(windows)]
#[allow(unsafe_code)]
fn leftover_profiles() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
        RegOpenKeyExW,
    };
    let prefix = worker::APP_CONTAINER_PROFILE_PREFIX;
    let mut found = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA")
        && let Ok(entries) = std::fs::read_dir(Path::new(&local).join("Packages"))
    {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(prefix) {
                found.push(format!("folder {name}"));
            }
        }
    }
    let mappings: Vec<u16> = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer\\Mappings"
        .encode_utf16()
        .chain([0])
        .collect();
    let moniker: Vec<u16> = "Moniker".encode_utf16().chain([0]).collect();
    // SAFETY: the strings are NUL-terminated; every output is a valid place
    // of the length passed; the key is closed once.
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            mappings.as_ptr(),
            0,
            KEY_READ,
            &raw mut key,
        ) != 0
        {
            return found;
        }
        for index in 0.. {
            let mut sid = [0u16; 256];
            let mut length = sid.len() as u32;
            if RegEnumKeyExW(
                key,
                index,
                sid.as_mut_ptr(),
                &raw mut length,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                break;
            }
            let mut value = [0u16; 256];
            let mut size = size_of_val(&value) as u32;
            if RegGetValueW(
                key,
                sid.as_ptr(),
                moniker.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                value.as_mut_ptr().cast(),
                &raw mut size,
            ) == 0
            {
                let end = value.iter().position(|&unit| unit == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&value[..end]).to_lowercase();
                if name.starts_with(prefix) {
                    found.push(format!("registered {name}"));
                }
            }
        }
        RegCloseKey(key);
    }
    found
}

// --- the tests ----------------------------------------------------------------

/// A directory of this test's own, with a file in it that only the user
/// may read, and one that every user may read.
struct Scratch {
    dir: PathBuf,
    file: PathBuf,
    world_readable: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("tsubame-worker-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secret.txt");
        File::create(&file).unwrap().write_all(b"GGUFdata").unwrap();
        let world_readable = dir.join("world.txt");
        create_world_readable(&world_readable);
        assert_eq!(std::fs::read(&world_readable).unwrap(), b"everyone");
        Scratch {
            dir,
            file,
            world_readable,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A file that every user of the machine may read.
#[cfg(unix)]
fn create_world_readable(path: &Path) {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(path)
        .unwrap()
        .write_all(b"everyone")
        .unwrap();
    // And the directory may be entered by everyone (whatever the umask).
    std::fs::set_permissions(
        path.parent().unwrap(),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
}

/// A file that every user of the machine may read: its access list grants
/// reading to Everyone, Users and Authenticated Users, and everything to
/// its owner. Not to application packages: nothing grants that here.
#[cfg(windows)]
#[allow(unsafe_code)]
fn create_world_readable(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};

    let sddl: Vec<u16> = "D:P(A;;FA;;;OW)(A;;FR;;;WD)(A;;FR;;;BU)(A;;FR;;;AU)"
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: both strings are NUL-terminated; the descriptor the first
    // call allocates outlives the second call and is freed once; the
    // handle is owned by the `File` made from it.
    unsafe {
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        assert_ne!(
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                std::ptr::null_mut(),
            ),
            0
        );
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &raw const attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let error = std::io::Error::last_os_error();
        LocalFree(descriptor);
        assert_ne!(handle, INVALID_HANDLE_VALUE, "{error}");
        File::from_raw_handle(handle)
            .write_all(b"everyone")
            .unwrap();
    }
}

/// Reads the probe's report: lines up to `end`.
fn report(channel: &Connection) -> HashMap<String, String> {
    try_report(channel, TIMEOUT).unwrap_or_else(|failure| panic!("{failure}"))
}

fn try_report(channel: &Connection, timeout: Duration) -> Result<HashMap<String, String>, String> {
    let deadline = Instant::now() + timeout;
    let mut text = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        if let Some(end) = text.windows(5).position(|w| w == b"end=\n") {
            text.truncate(end);
            break;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("the probe did not finish its report".into());
        }
        let n = channel
            .read(&mut buffer, Some(left))
            .map_err(|error| format!("reading the report: {error}"))?;
        if n == 0 {
            return Err(format!(
                "the probe ended early; so far: {}",
                String::from_utf8_lossy(&text)
            ));
        }
        text.extend_from_slice(&buffer[..n]);
    }
    Ok(String::from_utf8(text)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect())
}

struct Probe {
    worker: Worker,
    channel: Connection,
    listener: TcpListener,
    datagrams: UdpSocket,
    scratch: Scratch,
    #[cfg(windows)]
    _pipe: app_container_pipe::Pipe,
}

impl Probe {
    /// Whether anything reached the TCP listener or the UDP socket.
    fn reached(&self) -> bool {
        let mut buffer = [0u8; 16];
        self.listener.accept().is_ok() || self.datagrams.recv(&mut buffer).is_ok()
    }
}

fn start(mode: &str, name: &str) -> Probe {
    let scratch = Scratch::new(name);
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let datagrams = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    datagrams.set_nonblocking(true).unwrap();
    #[cfg(windows)]
    let pipe = app_container_pipe::create(name);
    #[cfg(windows)]
    let pipe_name = pipe.name.clone();
    #[cfg(unix)]
    let pipe_name = "-".to_string();
    #[cfg(target_os = "macos")]
    let host = host_service().unwrap_or_else(|| "-".to_string());
    #[cfg(not(target_os = "macos"))]
    let host = "-".to_string();
    let args: Vec<OsString> = vec![
        "--probe".into(),
        mode.into(),
        scratch.file.clone().into_os_string(),
        scratch.dir.clone().into_os_string(),
        listener.local_addr().unwrap().port().to_string().into(),
        scratch.world_readable.clone().into_os_string(),
        datagrams.local_addr().unwrap().port().to_string().into(),
        pipe_name.into(),
        host.into(),
    ];
    let given = File::open(&scratch.file).unwrap();
    let (worker, channel) =
        Worker::spawn(&std::env::current_exe().unwrap(), &args, Some(given)).unwrap();
    Probe {
        worker,
        channel,
        listener,
        datagrams,
        scratch,
        #[cfg(windows)]
        _pipe: pipe,
    }
}

fn wait_for_exit(worker: &mut Worker) {
    let deadline = Instant::now() + TIMEOUT;
    while !worker.has_exited() {
        assert!(Instant::now() < deadline, "the worker did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn denied(report: &HashMap<String, String>, what: &str) -> bool {
    let value = report
        .get(what)
        .unwrap_or_else(|| panic!("the probe did not report {what}: {report:?}"));
    value.starts_with("denied")
}

fn a_locked_down_worker_has_only_what_it_was_given() {
    let mut probe = start("locked", "locked");
    let report = report(&probe.channel);
    eprintln!(
        "locked-down worker: {:?}",
        report.iter().collect::<BTreeMap<_, _>>()
    );
    assert!(!report.contains_key("lockdown"), "{report:?}");
    let bits = u16::from_str_radix(report["restrictions"].trim_start_matches("0x"), 16).unwrap();

    // What it was given works: the file (through the handle, not the
    // name), threads, memory, and the pipe this report came over.
    assert_eq!(report["given-file"], "Ok([71, 71, 85, 70])");
    assert_eq!(report["thread"], "ok");
    assert_eq!(report["memory"], (32u64 << 20).to_string());
    // But not without end (macOS has no such limit for mapped memory).
    #[cfg(any(target_os = "linux", windows))]
    assert!(denied(&report, "memory-beyond-limit"), "{report:?}");

    // What it was not given, on every system: the user's files, a file
    // that every user may read, writing anything, the network (loopback
    // included; not even a socket can be made), other processes.
    assert!(bits & restriction::PRIORITY != 0, "{bits:#x}");
    assert!(bits & restriction::FILES != 0, "{bits:#x}");
    assert!(bits & restriction::SOCKETS != 0, "{bits:#x}");
    assert!(bits & restriction::PROCESSES != 0, "{bits:#x}");
    for what in [
        "read-file",
        "read-world-readable",
        "list-directory",
        "write-file",
        "tcp-connect",
        "tcp-listen",
        "udp-socket",
        "udp-send",
        "start-process",
        #[cfg(unix)]
        "replace-program",
    ] {
        assert!(denied(&report, what), "{what}: {report:?}");
    }
    assert!(!probe.scratch.dir.join("written-by-worker").exists());
    // Nobody reached the listener or the UDP socket.
    assert!(!probe.reached());

    #[cfg(unix)]
    {
        assert_eq!(bits, restriction::ALL, "{bits:#x}");
        assert_eq!(report["environment"], "0");
    }
    // What neither Landlock nor the rest of the list covers: a file's mode,
    // times and mounts, by name or through the file the worker was given,
    // and the limits and priority of another process (the host's, here).
    // Its own limits it may read.
    #[cfg(target_os = "linux")]
    {
        for what in linux::REFUSED {
            assert!(denied(&report, what), "{what}: {report:?}");
        }
        assert_eq!(report["prlimit-own"], "ok", "{report:?}");
    }
    #[cfg(target_os = "macos")]
    {
        assert!(denied(&report, "stat-file"), "{report:?}");
        // No Mach service, the host's included: what the run without the
        // lockdown finds, this one may not.
        let lookups: Vec<_> = report
            .keys()
            .filter(|key| key.starts_with("lookup"))
            .collect();
        assert!(lookups.len() >= mach::SYSTEM.len(), "{report:?}");
        assert_eq!(report.contains_key("lookup-host"), host_service().is_some());
        for what in lookups {
            assert!(denied(&report, what), "{what}: {report:?}");
        }
    }
    #[cfg(windows)]
    {
        // No core dump is not something the process can vouch for there.
        assert_eq!(bits, restriction::ALL & !restriction::NO_DUMP, "{bits:#x}");
        // Not even what every ordinary AppContainer may open: the host's
        // endpoint for sandboxed applications admits those.
        assert_eq!(
            report["open-app-container-pipe"], "denied:PermissionDenied",
            "{report:?}"
        );
        // No folder of its own: the profile is gone before it runs.
        assert!(denied(&report, "write-own-storage"), "{report:?}");
        // Not its own program by name, nor the registry: the user's part
        // or the machine's (one key of each that ordinary AppContainers
        // may read).
        for what in [
            "read-own-program",
            "registry-user",
            "registry-user-environment",
            "registry-machine",
        ] {
            assert!(denied(&report, what), "{what}: {report:?}");
        }
        // Windows does not even start its sockets library for it.
        assert!(denied(&report, "winsock"), "{report:?}");
        // What is not taken away: what Windows shares with every less
        // privileged AppContainer, its own files among it (and the DLLs
        // the worker loads must be readable).
        for what in [
            "read-system-file",
            "list-system-directory",
            "read-system-library",
        ] {
            assert_eq!(report[what], "ok", "{what}: {report:?}");
        }
        assert_eq!(leftover_profiles(), Vec::<String>::new());
    }

    // The pipe still works both ways after all that.
    probe.channel.write_all(b"ping", TIMEOUT).unwrap();
    let mut buffer = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        got += probe
            .channel
            .read(&mut buffer[got..], Some(TIMEOUT))
            .unwrap();
    }
    assert_eq!(&buffer, b"ping");

    // Closing the host's end ends the worker.
    probe.channel.shutdown();
    drop(probe.channel);
    wait_for_exit(&mut probe.worker);
}

/// The same probes with nothing taken away: each finds what it looks for.
/// (On Windows the restrictions are applied by the parent, to every worker,
/// so there is no such run.)
#[cfg(unix)]
fn the_probes_succeed_without_the_lockdown() {
    let mut probe = start("open", "open");
    let report = report(&probe.channel);
    assert!(!report.contains_key("restrictions"));
    for what in [
        "read-file",
        "stat-file",
        "read-world-readable",
        "list-directory",
        "write-file",
        "tcp-connect",
        "tcp-listen",
        "udp-socket",
        "udp-send",
        "start-process",
    ] {
        assert_eq!(report[what], "ok", "{what}: {report:?}");
    }
    #[cfg(target_os = "linux")]
    for what in linux::REFUSED
        .iter()
        .chain(&["prlimit-own", "memory-beyond-limit"])
    {
        assert_eq!(report[*what], "ok", "{what}: {report:?}");
    }
    // The control for the lookups: the user's preferences service is there
    // for anyone of the session, and the host's while its agent is.
    #[cfg(target_os = "macos")]
    {
        assert_eq!(
            report["lookup:com.apple.cfprefsd.agent"], "ok",
            "{report:?}"
        );
        if host_service().is_some() {
            assert_eq!(report["lookup-host"], "ok", "{report:?}");
        }
    }
    assert!(probe.scratch.dir.join("written-by-worker").exists());
    assert!(probe.listener.accept().is_ok());
    let mut buffer = [0u8; 16];
    // A datagram on the loopback interface is there by the time the report
    // has come over the pipe, but give it a moment all the same.
    probe
        .datagrams
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    probe.datagrams.set_nonblocking(false).unwrap();
    assert_eq!(probe.datagrams.recv(&mut buffer).unwrap(), 6);
    // Even so, it got an empty environment and no descriptors but its own.
    assert_eq!(report["environment"], "0");
    drop(probe.channel);
    wait_for_exit(&mut probe.worker);
}

/// A worker that takes ever more memory, and writes to it, is ended before
/// it holds twice [`worker::MEMORY_LIMIT`]: on Linux by its own limit, on
/// macOS by the host, which looks at its footprint.
#[cfg(unix)]
fn a_worker_that_takes_ever_more_memory_is_ended() {
    let mut probe = start("hog", "hog");
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut text = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero(),
            "the worker was not ended: {}",
            String::from_utf8_lossy(&text)
        );
        match probe.channel.read(&mut buffer, Some(left)) {
            Ok(0) | Err(_) => break,
            Ok(n) => text.extend_from_slice(&buffer[..n]),
        }
    }
    let text = String::from_utf8_lossy(&text);
    let held: u64 = text
        .lines()
        .filter_map(|line| line.strip_prefix("held-mib="))
        .next_back()
        .and_then(|mib| mib.parse().ok())
        .unwrap_or(0);
    eprintln!(
        "a worker taking memory was ended holding {held} MiB (limit {} MiB)",
        worker::MEMORY_LIMIT >> 20
    );
    assert!(!text.contains("end="), "it got to the end: {text}");
    assert!(held << 20 < 2 * worker::MEMORY_LIMIT, "{text}");
    // It was ended for its memory, not before it had taken any.
    assert!(held << 20 >= worker::MEMORY_LIMIT / 2, "{text}");
    wait_for_exit(&mut probe.worker);
}

fn a_killed_worker_is_noticed_at_once() {
    let mut probe = start("stall", "stall");
    let _ = report(&probe.channel);
    assert!(!probe.worker.has_exited());
    assert_ne!(probe.worker.pid(), 0);
    let started = Instant::now();
    probe.worker.kill();
    // The read ends because the pipe closed, long before its timeout.
    let mut buffer = [0u8; 16];
    assert_eq!(probe.channel.read(&mut buffer, Some(TIMEOUT)).unwrap(), 0);
    assert!(started.elapsed() < Duration::from_secs(10));
    wait_for_exit(&mut probe.worker);
    // Killing it again does nothing.
    probe.worker.kill();
}

fn dropping_the_handle_ends_the_worker() {
    let probe = start("stall", "drop");
    let _ = report(&probe.channel);
    let Probe {
        worker, channel, ..
    } = probe;
    drop(worker);
    let mut buffer = [0u8; 16];
    assert_eq!(channel.read(&mut buffer, Some(TIMEOUT)).unwrap(), 0);
}

fn a_program_must_be_named_by_its_full_path() {
    assert!(Worker::spawn(Path::new("worker-probe"), &[], None).is_err());
    let missing = std::env::temp_dir().join("tsubame-no-such-worker");
    let error = Worker::spawn(&missing, &[], None).unwrap_err();
    // A missing program is not a sandbox that cannot be had.
    assert!(worker::unconfinable(&error).is_none(), "{error}");
}

/// The everyday case on Windows: the engine host is an ordinary program, not
/// an elevated one, and starts the worker from there. The CI runner's shell
/// is elevated, so the test makes such a program of itself.
#[cfg(windows)]
#[allow(unsafe_code)]
mod ordinary {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr;

    use tsubame_ipc::transport::{IntegrityClass, integrity_class};
    use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
    use windows_sys::Win32::Security::{
        CheckTokenMembership, CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, GetLengthSid,
        GetTokenInformation, LUA_TOKEN, PSID, SID_AND_ATTRIBUTES, SetTokenInformation,
        TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_ELEVATION,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation, TokenIntegrityLevel,
    };
    use windows_sys::Win32::Storage::FileSystem::{WRITE_DAC, WRITE_OWNER};
    use windows_sys::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken,
        PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
    };

    use super::AS_ORDINARY;

    const ADMINISTRATORS: &str = "S-1-5-32-544";
    /// NT AUTHORITY\Local account and member of Administrators group: for
    /// deny only in what UAC gives an ordinary program, as Administrators is.
    const LOCAL_ADMINISTRATOR: &str = "S-1-5-114";
    pub(super) const MEDIUM: &str = "S-1-16-8192";
    pub(super) const LOW: &str = "S-1-16-4096";
    /// `SE_GROUP_INTEGRITY`.
    const GROUP_INTEGRITY: u32 = 0x20;

    fn sid(text: &str) -> PSID {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `sid` is a valid place for the
        // result, which the caller frees with LocalFree.
        assert_ne!(
            unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut sid) },
            0
        );
        sid
    }

    /// Runs `args` of this test binary in a process that is what an
    /// ordinary program of this user is: what UAC gives a program that is
    /// not run as administrator, as near as a process can make it from its
    /// own token without any privilege. The token is filtered the way UAC
    /// filters it (`LUA_TOKEN`), the administrator groups are for deny only,
    /// every privilege but the one to traverse directories is removed, and
    /// the integrity level is medium. Returns its exit code.
    pub(super) fn run_as_ordinary_program(args: &[&str]) -> u32 {
        let args: Vec<&str> = [AS_ORDINARY]
            .into_iter()
            .chain(args.iter().copied())
            .collect();
        run_lowered(MEDIUM, &args)
    }

    /// Runs `args` of this test binary as [`run_as_ordinary_program`] does,
    /// at the integrity level `label` (a SID string), which is not above
    /// this process's. Returns its exit code.
    pub(super) fn run_lowered(label: &str, args: &[&str]) -> u32 {
        let exe = std::env::current_exe().unwrap();
        let mut command = format!("\"{}\"", exe.display());
        for arg in args {
            command.push(' ');
            command.push_str(arg);
        }
        let mut command: Vec<u16> = command.encode_utf16().chain([0]).collect();
        // SAFETY: every pointer passed points to a live local of the right
        // type; handles are owned by `OwnedHandle`s; the SIDs are freed once
        // after their last use.
        unsafe {
            let mut token: HANDLE = ptr::null_mut();
            // The rights to the access list and the owner go over to the
            // token made from this one (see `make_token_the_users`).
            assert_ne!(
                OpenProcessToken(
                    GetCurrentProcess(),
                    TOKEN_DUPLICATE
                        | TOKEN_QUERY
                        | TOKEN_ADJUST_DEFAULT
                        | TOKEN_ASSIGN_PRIMARY
                        | WRITE_DAC
                        | WRITE_OWNER,
                    &raw mut token,
                ),
                0
            );
            let token = OwnedHandle::from_raw_handle(token);
            let administrators = sid(ADMINISTRATORS);
            let local_administrator = sid(LOCAL_ADMINISTRATOR);
            let deny = [
                SID_AND_ATTRIBUTES {
                    Sid: administrators,
                    Attributes: 0,
                },
                SID_AND_ATTRIBUTES {
                    Sid: local_administrator,
                    Attributes: 0,
                },
            ];
            // Made from this process's own token directly, which Windows
            // lets a process start another with without any privilege.
            let mut ordinary: HANDLE = ptr::null_mut();
            let ok = CreateRestrictedToken(
                token.as_raw_handle(),
                DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                deny.len() as u32,
                deny.as_ptr(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                &raw mut ordinary,
            );
            let error = std::io::Error::last_os_error();
            LocalFree(administrators);
            LocalFree(local_administrator);
            assert_ne!(ok, 0, "CreateRestrictedToken: {error}");
            let ordinary = OwnedHandle::from_raw_handle(ordinary);

            let level = sid(label);
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: level,
                    Attributes: GROUP_INTEGRITY,
                },
            };
            let set = SetTokenInformation(
                ordinary.as_raw_handle(),
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(level),
            );
            let error = std::io::Error::last_os_error();
            LocalFree(level);
            assert_ne!(set, 0, "SetTokenInformation: {error}");
            make_token_the_users(ordinary.as_raw_handle());

            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut info = PROCESS_INFORMATION::default();
            // Handles are inherited so that the copy writes where this
            // process does.
            assert_ne!(
                CreateProcessAsUserW(
                    ordinary.as_raw_handle(),
                    ptr::null(),
                    command.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    0,
                    ptr::null(),
                    ptr::null(),
                    &raw const startup,
                    &raw mut info,
                ),
                0,
                "CreateProcessAsUserW: {}",
                std::io::Error::last_os_error()
            );
            let process = OwnedHandle::from_raw_handle(info.hProcess);
            drop(OwnedHandle::from_raw_handle(info.hThread));
            WaitForSingleObject(process.as_raw_handle(), INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(process.as_raw_handle(), &raw mut code);
            code
        }
    }

    /// Makes the token `token` its user's, as the token of a program that
    /// UAC started is: the user owns it and may open it, and what the
    /// program creates is the user's (the default DACL). A token made from
    /// an elevated program's keeps that program's, which, depending on how
    /// that program was started, only Administrators (for deny only in the
    /// new token) and SYSTEM may open; Windows then cannot make an
    /// AppContainer process from it on the program's behalf, which an
    /// ordinary program can.
    ///
    /// # Safety
    ///
    /// `token` is a live token handle with WRITE_DAC, WRITE_OWNER,
    /// TOKEN_QUERY and TOKEN_ADJUST_DEFAULT.
    unsafe fn make_token_the_users(token: HANDLE) {
        use windows_sys::Win32::Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
            PSECURITY_DESCRIPTOR, SetKernelObjectSecurity, TOKEN_DEFAULT_DACL, TOKEN_USER,
            TokenDefaultDacl, TokenUser,
        };
        // SAFETY (the block): every pointer passed points to a live local
        // of the right type and size; what the system allocates is freed
        // once, after its last use.
        unsafe {
            let mut buffer = [0u64; 64];
            let mut used = 0u32;
            assert_ne!(
                GetTokenInformation(
                    token,
                    TokenUser,
                    buffer.as_mut_ptr().cast(),
                    size_of_val(&buffer) as u32,
                    &raw mut used,
                ),
                0
            );
            let user = (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            let mut string: *mut u16 = ptr::null_mut();
            assert_ne!(ConvertSidToStringSidW(user, &raw mut string), 0);
            let mut length = 0;
            while *string.add(length) != 0 {
                length += 1;
            }
            let user = String::from_utf16_lossy(std::slice::from_raw_parts(string, length));
            LocalFree(string.cast());

            let sddl: Vec<u16> = format!("O:{user}D:(A;;GA;;;{user})(A;;GA;;;SY)")
                .encode_utf16()
                .chain([0])
                .collect();
            let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
            assert_ne!(
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &raw mut descriptor,
                    ptr::null_mut(),
                ),
                0
            );
            let mut present = 0;
            let mut defaulted = 0;
            let mut dacl: *mut ACL = ptr::null_mut();
            let found = GetSecurityDescriptorDacl(
                descriptor,
                &raw mut present,
                &raw mut dacl,
                &raw mut defaulted,
            ) != 0;
            let default = TOKEN_DEFAULT_DACL { DefaultDacl: dacl };
            let made = found
                && SetTokenInformation(
                    token,
                    TokenDefaultDacl,
                    (&raw const default).cast(),
                    size_of::<TOKEN_DEFAULT_DACL>() as u32,
                ) != 0
                && SetKernelObjectSecurity(
                    token,
                    OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                    descriptor,
                ) != 0;
            let error = std::io::Error::last_os_error();
            LocalFree(descriptor);
            assert!(made, "making the token its user's: {error}");
        }
    }

    /// In the copy: listens at an endpoint for sandboxed applications of a
    /// test instance, as an ordinary engine host does.
    pub fn serve_sandboxed_endpoint() -> tsubame_ipc::transport::Listener {
        let endpoint = tsubame_ipc::transport::Endpoint::new()
            .with_instance(&format!("worker-test-{}", std::process::id()))
            .unwrap()
            .sandboxed();
        let listener = tsubame_ipc::transport::Listener::bind(&endpoint)
            .unwrap_or_else(|error| panic!("the sandboxed endpoint: {error}"));
        println!("serving the sandboxed endpoint, as an ordinary host does");
        listener
    }

    /// In the copy: fails unless this process is an ordinary program.
    pub fn check_this_process() {
        let class = integrity_class().unwrap();
        // SAFETY: the pseudo handle of this process's token is valid for
        // queries; the outputs are valid places of the right size; the SID
        // is freed once.
        let (elevated, administrator) = unsafe {
            let token = -4isize as HANDLE;
            let mut elevation = TOKEN_ELEVATION::default();
            let mut written = 0u32;
            assert_ne!(
                GetTokenInformation(
                    token,
                    TokenElevation,
                    (&raw mut elevation).cast(),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &raw mut written,
                ),
                0
            );
            let administrators = sid(ADMINISTRATORS);
            let mut member = 0;
            // A null token: this thread's, which is this process's.
            let ok = CheckTokenMembership(ptr::null_mut(), administrators, &raw mut member);
            LocalFree(administrators);
            assert_ne!(ok, 0);
            (elevation.TokenIsElevated != 0, member != 0)
        };
        println!(
            "running as an ordinary program: {class:?}, elevated {elevated}, \
             administrator {administrator}"
        );
        if class != IntegrityClass::Normal || elevated || administrator {
            println!("this copy is not an ordinary program; it would prove nothing");
            std::process::exit(1);
        }
    }

    pub fn an_ordinary_program_starts_a_worker_that_has_only_what_it_was_given() {
        if integrity_class().unwrap() != IntegrityClass::Elevated {
            eprintln!(
                "this test is not elevated: the test above already started the worker \
                 from an ordinary program"
            );
            return;
        }
        let code = run_as_ordinary_program(&[
            "a_locked_down_worker_has_only_what_it_was_given",
            "a_less_trusted_process_cannot_open_the_worker",
        ]);
        assert_eq!(code, 0, "the copy that runs as an ordinary program failed");
    }
}

/// The engine host gives up its privileges and takes mitigation policies as
/// it starts, before it starts any worker (`tsubame_ipc::confine`). A
/// process that did all that must still start a worker that has everything
/// it should have, and nothing more: the worker is a program Microsoft did
/// not sign, started by a process that loads only images Microsoft signed.
/// Run in copies of this test, since what a process takes away from itself
/// lasts as long as it does.
#[cfg(windows)]
mod confined {
    use tsubame_ipc::confine::{self, protection};
    use tsubame_ipc::transport::{IntegrityClass, integrity_class};

    use super::CONFINED;

    /// What the copies run: the worker test, whose worker is this program.
    const TEST: &str = "a_locked_down_worker_has_only_what_it_was_given";

    /// In the copy: confines this process as `tsubame-host` does, and fails
    /// unless all of it took.
    pub fn confine_this_process() {
        let protections = confine::confine();
        let missing = protections.wanted & !protections.held;
        println!(
            "confined as the engine host is: {}; privileges left: {}",
            protection::describe(protections.held),
            protections.privileges
        );
        if protections.wanted != protection::ALL || missing != 0 || protections.privileges > 1 {
            println!("did not take: {}", protection::describe(missing));
            std::process::exit(1);
        }
    }

    pub fn a_confined_host_starts_a_worker_that_has_only_what_it_was_given() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([CONFINED, TEST])
            .status()
            .unwrap();
        assert!(status.success(), "the confined copy failed: {status}");
    }

    pub fn an_ordinary_confined_host_starts_a_worker_that_has_only_what_it_was_given() {
        if integrity_class().unwrap() != IntegrityClass::Elevated {
            eprintln!(
                "this test is not elevated: the test above already confined an ordinary program"
            );
            return;
        }
        let code = super::ordinary::run_as_ordinary_program(&[CONFINED, TEST]);
        assert_eq!(
            code, 0,
            "the confined copy that runs as an ordinary program failed"
        );
    }
}

/// What a less trusted process of the same user can do to a worker: the
/// worker holds what is being typed, so none of it may read the worker's
/// memory, write it, take its handles (its pipe to the host among them),
/// or steer one of its threads. Less trusted is a lower integrity level:
/// a low-integrity process against the worker of an ordinary host, an
/// ordinary process against the worker of an elevated one. The worker
/// itself is always low, which is no protection against a process that is
/// low as well, or higher.
#[cfg(windows)]
#[allow(unsafe_code)]
mod lower {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use tsubame_ipc::transport::{IntegrityClass, integrity_class};
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::WRITE_DAC;
    use windows_sys::Win32::System::Threading::{
        GetCurrentThreadId, OpenProcess, OpenThread, PROCESS_DUP_HANDLE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
        THREAD_GET_CONTEXT, THREAD_SET_CONTEXT,
    };

    use super::{TRY_OPEN, report, start};

    /// The bit of the copy's exit code that says an open failed for
    /// another reason than being denied: a wrong id, which would make every
    /// "denied" worthless.
    const BROKEN: i32 = 1 << 12;

    pub fn this_thread() -> u32 {
        // SAFETY: no preconditions.
        unsafe { GetCurrentThreadId() }
    }

    /// Whether the open succeeded; `None` if it failed otherwise than by
    /// being denied.
    fn opened(handle: HANDLE) -> Option<bool> {
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            println!("  denied? {error}");
            return (error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)).then_some(false);
        }
        // SAFETY: a handle just opened, closed once.
        drop(unsafe { OwnedHandle::from_raw_handle(handle) });
        Some(true)
    }

    /// In the copy: tries every open in turn; the exit code has a bit set
    /// for each that succeeded, and [`BROKEN`] if one failed otherwise than
    /// by being denied.
    pub fn try_open(args: &[String]) -> i32 {
        let ids: Vec<u32> = args.iter().map(|arg| arg.parse().unwrap()).collect();
        let [process, main_thread, thread] = ids[..] else {
            return BROKEN;
        };
        println!(
            "trying to open the worker {process} (threads {main_thread} and {thread}) from {:?}",
            integrity_class().unwrap()
        );
        let mut code = 0;
        let mut bit = 1;
        let mut tally = |what: &str, handle: HANDLE| {
            let outcome = opened(handle);
            println!("  {what}: {outcome:?}");
            match outcome {
                Some(true) => code |= bit,
                Some(false) => {}
                None => code |= BROKEN,
            }
            bit <<= 1;
        };
        // SAFETY (each call): OpenProcess and OpenThread have no memory
        // preconditions; the handles are closed by `opened`.
        for (what, access) in [
            ("process: read memory", PROCESS_VM_READ),
            (
                "process: write memory",
                PROCESS_VM_WRITE | PROCESS_VM_OPERATION,
            ),
            ("process: take handles", PROCESS_DUP_HANDLE),
            ("process: change its access list", WRITE_DAC),
        ] {
            tally(what, unsafe { OpenProcess(access, 0, process) });
        }
        for (name, id) in [("main thread", main_thread), ("thread", thread)] {
            for (what, access) in [
                ("read registers", THREAD_GET_CONTEXT),
                ("set registers", THREAD_SET_CONTEXT),
                ("change its access list", WRITE_DAC),
            ] {
                tally(&format!("{name}: {what}"), unsafe {
                    OpenThread(access, 0, id)
                });
            }
        }
        // Not counted: whether the process can be seen at all.
        // SAFETY: as above.
        let seen = opened(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) });
        println!("  process: query (not counted): {seen:?}");
        code
    }

    pub fn a_less_trusted_process_cannot_open_the_worker() {
        let label = match integrity_class().unwrap() {
            IntegrityClass::Elevated => super::ordinary::MEDIUM,
            IntegrityClass::Normal => super::ordinary::LOW,
            class => panic!("the test runs elevated or as an ordinary program, not {class:?}"),
        };
        let probe = start("stall", "try-open");
        let report = report(&probe.channel);
        let pid = probe.worker.pid().to_string();
        let code = super::ordinary::run_lowered(
            label,
            &[TRY_OPEN, &pid, &report["main-thread"], &report["thread"]],
        );
        assert_eq!(code & BROKEN as u32, 0, "the copy could not tell a denial");
        assert_eq!(
            code, 0,
            "a process at {label} opened the worker (what: see the copy's output)"
        );
    }
}

/// Probes for what Linux's seccomp filter refuses beyond files, sockets and
/// processes. Each changes nothing when it succeeds (it sets what is
/// already there), since without the lockdown it does succeed, on the
/// test's own files and the test process itself.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux {
    use std::ffi::CString;
    use std::fs::File;
    use std::os::fd::AsRawFd;

    use tsubame_ipc::transport::Connection;

    use super::{outcome, say};

    /// What the lockdown must refuse, by the names the probe reports.
    pub const REFUSED: [&str; 7] = [
        "chmod-by-name-fchmodat2",
        "times-by-name",
        "chmod-given-file",
        "open-tree",
        "limits-of-parent",
        "priority-of-parent",
        "scheduler-of-parent",
    ];

    /// `fchmodat2`, not in the `libc` crate on every architecture.
    const SYS_FCHMODAT2: libc::c_long = 452;

    fn result(rc: libc::c_long) -> std::io::Result<()> {
        if rc < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn probe(channel: &Connection, given: &File, readable: &str, directory: &str) {
        let readable = CString::new(readable).unwrap();
        let directory = CString::new(directory).unwrap();
        // SAFETY (the block): every call takes integers and pointers to
        // NUL-terminated strings or to locals of the right type, all alive
        // for the call; a descriptor returned is closed once.
        unsafe {
            let mut stat: libc::stat = std::mem::zeroed();
            let mode = if libc::stat(readable.as_ptr(), &raw mut stat) == 0 {
                stat.st_mode & 0o7777
            } else {
                0o600
            };
            say(
                channel,
                "chmod-by-name-fchmodat2",
                &outcome(result(libc::syscall(
                    SYS_FCHMODAT2,
                    libc::AT_FDCWD,
                    readable.as_ptr(),
                    mode,
                    0,
                ))),
            );
            say(
                channel,
                "times-by-name",
                &outcome(result(libc::c_long::from(libc::utimensat(
                    libc::AT_FDCWD,
                    readable.as_ptr(),
                    std::ptr::null(),
                    0,
                )))),
            );
            let fd = given.as_raw_fd();
            let mode = if libc::fstat(fd, &raw mut stat) == 0 {
                stat.st_mode & 0o7777
            } else {
                0o600
            };
            say(
                channel,
                "chmod-given-file",
                &outcome(result(libc::c_long::from(libc::fchmod(fd, mode)))),
            );
            let tree = libc::syscall(libc::SYS_open_tree, libc::AT_FDCWD, directory.as_ptr(), 0);
            if tree >= 0 {
                libc::close(tree as libc::c_int);
            }
            say(channel, "open-tree", &outcome(result(tree)));

            let parent = libc::getppid();
            let mut limit: libc::rlimit = std::mem::zeroed();
            say(
                channel,
                "limits-of-parent",
                &outcome(result(libc::c_long::from(libc::prlimit(
                    parent,
                    libc::RLIMIT_NOFILE,
                    std::ptr::null(),
                    &raw mut limit,
                )))),
            );
            say(
                channel,
                "prlimit-own",
                &outcome(result(libc::c_long::from(libc::prlimit(
                    0,
                    libc::RLIMIT_NOFILE,
                    std::ptr::null(),
                    &raw mut limit,
                )))),
            );
            // getpriority can return -1 as a value; the parent's is 0 in CI
            // and anything else only makes the call a no-op all the same.
            let nice = libc::getpriority(libc::PRIO_PROCESS, parent as libc::id_t);
            say(
                channel,
                "priority-of-parent",
                &outcome(result(libc::c_long::from(libc::setpriority(
                    libc::PRIO_PROCESS,
                    parent as libc::id_t,
                    nice,
                )))),
            );
            let policy = libc::sched_getscheduler(parent);
            let mut param: libc::sched_param = std::mem::zeroed();
            libc::sched_getparam(parent, &raw mut param);
            say(
                channel,
                "scheduler-of-parent",
                &outcome(result(libc::c_long::from(libc::sched_setscheduler(
                    parent,
                    policy.max(0),
                    &raw const param,
                )))),
            );
        }
    }
}
