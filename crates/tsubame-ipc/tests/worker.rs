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
//!
//! The TCP and UDP sockets are on the loopback interface and exist only to
//! have something to be refused. On Windows there is also a named pipe that
//! every AppContainer may open, as the host's endpoint for sandboxed
//! applications is, which the worker must not be able to open.
//!
//! Probe arguments: `<mode> <readable file> <writable directory> <tcp
//! port> <world-readable file> <udp port> <pipe name>`. Modes: `locked` (the normal
//! sequence), `open` (no lockdown), `stall` (locked, then sleeps), `none`
//! (exits at once), `experiment` (the lockdown's verdict is reported, and
//! the probes run whatever it was). The report is lines of `name=value`,
//! ended by `end=`; after it the probe echoes what it is sent until the
//! pipe closes.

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "--probe") {
        probe(&args[1..]);
        return;
    }
    #[cfg(windows)]
    if args.iter().any(|arg| arg == AS_ORDINARY) {
        ordinary::check_this_process();
    }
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
            "an_ordinary_program_starts_a_worker_that_has_only_what_it_was_given",
            ordinary::an_ordinary_program_starts_a_worker_that_has_only_what_it_was_given,
        ),
        #[cfg(windows)]
        ("experiments", experiments::run),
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
            Err(error) if mode == "experiment" => say(channel, "lockdown", error.0),
            Err(error) => {
                say(channel, "lockdown", error.0);
                say(channel, "end", "");
                std::process::exit(4);
            }
        }
    }
    // TEMPORARY (TSU-31 CI rounds): what the token is, in every report.
    #[cfg(windows)]
    say(channel, "token", &worker::describe());
    if mode == "stall" {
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
        say(
            channel,
            "tcp-connect",
            &outcome(std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_secs(2),
            )),
        );
        say(
            channel,
            "tcp-listen",
            &outcome(TcpListener::bind(("127.0.0.1", 0))),
        );
        say(
            channel,
            "udp-socket",
            &outcome(UdpSocket::bind(("127.0.0.1", 0))),
        );
        say(
            channel,
            "udp-send",
            &outcome(
                UdpSocket::bind(("127.0.0.1", 0))
                    .and_then(|socket| socket.send_to(b"worker", ("127.0.0.1", udp_port))),
            ),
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
        // TEMPORARY (TSU-31 CI rounds): which variables, and whether Windows
        // pointed the temporary directory into the AppContainer's profile.
        #[cfg(windows)]
        {
            let mut names: Vec<String> = std::env::vars_os()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect();
            names.sort();
            say(channel, "environment-names", &names.join(","));
            say(
                channel,
                "temp-in-packages",
                &std::env::var_os("TEMP")
                    .is_some_and(|temp| temp.to_string_lossy().contains("\\Packages\\"))
                    .to_string(),
            );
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

fn probe_args(
    mode: &str,
    scratch: &Scratch,
    port: u16,
    udp_port: u16,
    pipe: &str,
) -> Vec<OsString> {
    vec![
        "--probe".into(),
        mode.into(),
        scratch.file.clone().into_os_string(),
        scratch.dir.clone().into_os_string(),
        port.to_string().into(),
        scratch.world_readable.clone().into_os_string(),
        udp_port.to_string().into(),
        pipe.into(),
    ]
}

fn sockets() -> (TcpListener, UdpSocket) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let datagrams = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    datagrams.set_nonblocking(true).unwrap();
    (listener, datagrams)
}

fn start(mode: &str, name: &str) -> Probe {
    try_start(mode, name, |program, args, given| {
        Worker::spawn(program, args, given)
    })
    .unwrap()
}

type Spawn<'a> =
    dyn FnOnce(&Path, &[OsString], Option<File>) -> std::io::Result<(Worker, Connection)> + 'a;

/// Starts this program as a probe in `mode`, with `spawn`.
fn try_start(
    mode: &str,
    name: &str,
    spawn: impl FnOnce(&Path, &[OsString], Option<File>) -> std::io::Result<(Worker, Connection)>,
) -> std::io::Result<Probe> {
    try_start_program(
        mode,
        name,
        &std::env::current_exe().unwrap(),
        Box::new(spawn),
    )
}

fn try_start_program(
    mode: &str,
    name: &str,
    program: &Path,
    spawn: Box<Spawn<'_>>,
) -> std::io::Result<Probe> {
    let scratch = Scratch::new(name);
    let (listener, datagrams) = sockets();
    #[cfg(windows)]
    let pipe = app_container_pipe::create(name);
    #[cfg(windows)]
    let pipe_name = pipe.name.clone();
    #[cfg(unix)]
    let pipe_name = "-".to_string();
    let args = probe_args(
        mode,
        &scratch,
        listener.local_addr().unwrap().port(),
        datagrams.local_addr().unwrap().port(),
        &pipe_name,
    );
    let given = File::open(&scratch.file).unwrap();
    let (worker, channel) = spawn(program, &args, Some(given))?;
    Ok(Probe {
        worker,
        channel,
        listener,
        datagrams,
        scratch,
        #[cfg(windows)]
        _pipe: pipe,
    })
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

    // What it was not given, on every system: the user's files, a file
    // that every user may read, writing anything, the network (loopback
    // included), other processes.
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
        "start-process",
    ] {
        assert!(denied(&report, what), "{what}: {report:?}");
    }
    assert!(!probe.scratch.dir.join("written-by-worker").exists());
    // Nobody reached the listener or the UDP socket.
    assert!(!probe.reached());

    #[cfg(unix)]
    {
        assert_eq!(bits, restriction::ALL, "{bits:#x}");
        for what in ["tcp-listen", "udp-socket", "udp-send"] {
            assert!(denied(&report, what), "{what}: {report:?}");
        }
        assert_eq!(report["environment"], "0");
    }
    #[cfg(target_os = "macos")]
    assert!(denied(&report, "stat-file"), "{report:?}");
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
    use windows_sys::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken,
        PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
    };

    use super::AS_ORDINARY;

    const ADMINISTRATORS: &str = "S-1-5-32-544";
    /// NT AUTHORITY\Local account and member of Administrators group: for
    /// deny only in what UAC gives an ordinary program, as Administrators is.
    const LOCAL_ADMINISTRATOR: &str = "S-1-5-114";
    const MEDIUM: &str = "S-1-16-8192";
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
    fn run_as_ordinary_program(args: &[&str]) -> u32 {
        let exe = std::env::current_exe().unwrap();
        let mut command = format!("\"{}\" {AS_ORDINARY}", exe.display());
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
            assert_ne!(
                OpenProcessToken(
                    GetCurrentProcess(),
                    TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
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

            let medium = sid(MEDIUM);
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: medium,
                    Attributes: GROUP_INTEGRITY,
                },
            };
            let set = SetTokenInformation(
                ordinary.as_raw_handle(),
                TokenIntegrityLevel,
                (&raw const label).cast(),
                size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(medium),
            );
            let error = std::io::Error::last_os_error();
            LocalFree(medium);
            assert_ne!(set, 0, "SetTokenInformation: {error}");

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
        let code = run_as_ordinary_program(&["a_locked_down_worker_has_only_what_it_was_given"]);
        assert_eq!(code, 0, "the copy that runs as an ordinary program failed");
    }
}

/// TEMPORARY (TSU-31, CI rounds): variants of the confinement, tried on
/// the Windows runner and reported, never failed. They settle what can only
/// be found out there; this goes once they have.
#[cfg(windows)]
mod experiments {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use tsubame_ipc::worker::{Confinement, Worker};

    use super::{leftover_profiles, try_report, try_start_program};

    fn try_one(name: &str, program: &Path, confinement: &Confinement) {
        let confinement = confinement.clone();
        let started = try_start_program(
            "experiment",
            &format!("x-{name}"),
            program,
            Box::new(move |program, args, given| {
                Worker::spawn_confined(program, args, given, &confinement)
            }),
        );
        let line = match started {
            Err(error) => format!(
                "not started: {error} (unconfinable: {})",
                tsubame_ipc::worker::unconfinable(&error).is_some()
            ),
            Ok(mut probe) => {
                let result = try_report(&probe.channel, Duration::from_secs(20));
                let leftovers = leftover_profiles();
                probe.channel.shutdown();
                std::thread::sleep(Duration::from_millis(300));
                let code = probe.worker.exit_code();
                let reached = probe.reached();
                match result {
                    Ok(report) => format!(
                        "ran; reached the sockets: {reached}; profiles while it ran: {leftovers:?}; {:?}",
                        report.into_iter().collect::<BTreeMap<_, _>>()
                    ),
                    Err(failure) => format!("{failure}; exit code {code:x?}"),
                }
            }
        };
        println!("experiment {name}: {line}");
        println!(
            "experiment {name}: profiles afterwards: {:?}",
            leftover_profiles()
        );
    }

    pub fn run() {
        let exe = std::env::current_exe().unwrap();
        let all = Confinement::default();
        let variants: Vec<(&str, Confinement)> = vec![
            ("default", all.clone()),
            (
                "not-lpac",
                Confinement {
                    lpac: false,
                    ..all.clone()
                },
            ),
            (
                "profile-kept",
                Confinement {
                    keep_profile: true,
                    ..all.clone()
                },
            ),
            (
                "profile-kept-not-lpac",
                Confinement {
                    keep_profile: true,
                    lpac: false,
                    ..all.clone()
                },
            ),
            (
                "restricted-token-and-appcontainer",
                Confinement {
                    restricted_token: true,
                    ..all.clone()
                },
            ),
            (
                "no-mitigations",
                Confinement {
                    mitigations: 0,
                    no_children: false,
                    ..all.clone()
                },
            ),
            (
                "strict-handle-checks",
                Confinement {
                    mitigations: all.mitigations | 1 << 24,
                    ..all.clone()
                },
            ),
            (
                "microsoft-signed-only",
                Confinement {
                    mitigations: all.mitigations | 1 << 44,
                    ..all.clone()
                },
            ),
            (
                "environment-system-only",
                Confinement {
                    environment: Some(vec!["SystemRoot", "SystemDrive", "windir"]),
                    ..all.clone()
                },
            ),
            (
                "environment-localappdata",
                Confinement {
                    environment: Some(vec!["SystemRoot", "SystemDrive", "windir", "LOCALAPPDATA"]),
                    ..all.clone()
                },
            ),
            (
                "environment-userprofile",
                Confinement {
                    environment: Some(vec!["SystemRoot", "SystemDrive", "windir", "USERPROFILE"]),
                    ..all.clone()
                },
            ),
            (
                "environment-localappdata-temp",
                Confinement {
                    environment: Some(vec![
                        "SystemRoot",
                        "SystemDrive",
                        "windir",
                        "LOCALAPPDATA",
                        "TEMP",
                        "TMP",
                    ]),
                    ..all.clone()
                },
            ),
            (
                "environment-inherited",
                Confinement {
                    environment: None,
                    ..all.clone()
                },
            ),
        ];
        for (name, confinement) in &variants {
            try_one(name, &exe, confinement);
        }

        // The program where no AppContainer may read it: the user's
        // temporary directory.
        let dir: PathBuf =
            std::env::temp_dir().join(format!("tsubame-worker-{}-copy", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("worker-copy.exe");
        std::fs::copy(&exe, &copy).unwrap();
        try_one("program-in-user-temp", &copy, &all);
        let granted = std::process::Command::new("icacls")
            .arg(&copy)
            .args(["/grant", "*S-1-15-2-2:(RX)"])
            .output();
        println!(
            "experiment program-in-user-temp: icacls {:?}",
            granted.map(|output| output.status)
        );
        try_one(
            "program-in-user-temp-readable-by-restricted-appcontainers",
            &copy,
            &all,
        );
        for path in [exe.parent().unwrap(), &exe] {
            if let Ok(output) = std::process::Command::new("icacls").arg(path).output() {
                println!(
                    "experiment acl {}: {}",
                    path.display(),
                    String::from_utf8_lossy(&output.stdout).replace(['\r', '\n'], " ")
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
