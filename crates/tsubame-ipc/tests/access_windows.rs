//! Who can reach a host on Windows, and what a frontend refuses to connect
//! to.
//!
//! Processes of another integrity level are played by this test binary
//! itself, started again with a copy of its own token whose integrity level
//! has been lowered (see `helper` and `spawn_at`). That needs no privilege.
//! Tests that need a level *between* low and the test's own run only where
//! the test itself is elevated, as it is on the CI runners; elsewhere they
//! say that they were skipped.
//!
//! Restricted tokens are made the same way, with `CreateRestrictedToken`.
//!
//! The user's data directory is tried here too: a low-integrity process
//! must not read the files the host keeps there.
//!
//! What cannot be tested here: another user, another session, a real
//! AppContainer (the probe starts one in CI, from the installed package,
//! which an AppContainer can read; this test binary it could not).
#![cfg(windows)]

mod common;

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::time::{Duration, Instant};

use common::TestEndpoint;
use tsubame_ipc::store::PrivateDir;
use tsubame_ipc::transport::{
    Connection, Endpoint, IntegrityClass, Listener, TransportError, integrity_class, pipe_name,
};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, ConvertStringSidToSidW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, DuplicateTokenEx, GetLengthSid, PSID, SECURITY_ATTRIBUTES,
    SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
    TokenPrimary,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_READ_ATTRIBUTES, PIPE_ACCESS_DUPLEX, READ_CONTROL, SECURITY_ANONYMOUS, SYNCHRONIZE,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess,
    OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Integrity levels, as the string form of their SIDs.
const LOW: &str = "S-1-16-4096";
const MEDIUM: &str = "S-1-16-8192";
/// `SE_GROUP_INTEGRITY`.
const GROUP_INTEGRITY: u32 = 0x20;

// What the helper process reports, as its exit code.
const EXIT_OK: u32 = 10;
const EXIT_NOT_RUNNING: u32 = 11;
const EXIT_UNTRUSTED: u32 = 12;
const EXIT_FORBIDDEN: u32 = 13;
const EXIT_ALREADY_RUNNING: u32 = 14;
const EXIT_ACCESS_DENIED: u32 = 15;
const EXIT_PEER_REJECTED: u32 = 16;
const EXIT_OTHER: u32 = 19;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn exit_code_of(error: &TransportError) -> u32 {
    match error {
        TransportError::NotRunning => EXIT_NOT_RUNNING,
        TransportError::Untrusted(_) => EXIT_UNTRUSTED,
        TransportError::Forbidden(_) => EXIT_FORBIDDEN,
        TransportError::AlreadyRunning => EXIT_ALREADY_RUNNING,
        _ => EXIT_OTHER,
    }
}

/// Opens a pipe the way any program can, without any of this crate's
/// checks. The error is the Windows error code.
fn raw_open(name: &str, write: bool, qos: Option<u32>) -> Result<File, u32> {
    let mut options = OpenOptions::new();
    options.read(true).write(write);
    if let Some(qos) = qos {
        options.security_qos_flags(qos);
    }
    options
        .open(name)
        .map_err(|e| e.raw_os_error().unwrap_or(0) as u32)
}

/// Creates a pipe the way a squatter would. `sddl` of `None` leaves the
/// security descriptor to the system's defaults.
fn raw_pipe(name: &str, sddl: Option<&str>) -> Result<OwnedHandle, u32> {
    let name = wide(name);
    let mut descriptor: *mut c_void = ptr::null_mut();
    if let Some(sddl) = sddl {
        let sddl = wide(sddl);
        // SAFETY: `sddl` is NUL-terminated; `descriptor` is valid for
        // writes; the size is not wanted.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
        }
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // SAFETY: `name` is NUL-terminated; `attributes` holds either null (the
    // defaults) or the descriptor converted above, which is freed only
    // after the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            4096,
            4096,
            0,
            &raw const attributes,
        )
    };
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    if !descriptor.is_null() {
        // SAFETY: allocated by the conversion above with LocalAlloc, freed
        // exactly once.
        unsafe { LocalFree(descriptor) };
    }
    if handle == INVALID_HANDLE_VALUE {
        return Err(error);
    }
    // SAFETY: a valid handle this function has just been given ownership of.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The user's SID as text, taken from the pipe name this process would use:
/// `\\.\pipe\tsubame-host-<sid>-<session>-<class>-<instance>`.
fn own_sid(endpoint: &Endpoint) -> String {
    let name = pipe_name(endpoint).unwrap();
    let rest = name.strip_prefix(r"\\.\pipe\tsubame-host-").unwrap();
    let mut parts = rest.rsplitn(4, '-');
    let (_instance, _class, _session) = (parts.next(), parts.next(), parts.next());
    parts.next().unwrap().to_string()
}

/// The name of the sandboxed endpoint's pipe, derived from the name of the
/// ordinary or elevated one (this process may not ask for it if elevated).
fn sandboxed_pipe_name(endpoint: &Endpoint) -> String {
    let name = pipe_name(endpoint).unwrap();
    let instance = endpoint.instance().unwrap();
    for class in ["m", "h"] {
        if let Some(stem) = name.strip_suffix(&format!("-{class}-{instance}")) {
            return format!("{stem}-s-{instance}");
        }
    }
    panic!("unexpected pipe name {name}");
}

/// The name of the ordinary (medium-integrity) host's pipe for an endpoint,
/// derived from the name an elevated process uses.
fn ordinary_pipe_name(endpoint: &Endpoint) -> String {
    let name = pipe_name(endpoint).unwrap();
    let instance = endpoint.instance().unwrap();
    let stem = name
        .strip_suffix(&format!("-h-{instance}"))
        .expect("called from an elevated process");
    format!("{stem}-m-{instance}")
}

// ---------------------------------------------------------------------------
// The helper process
// ---------------------------------------------------------------------------

fn argument(key: &str) -> Option<String> {
    std::env::args().find_map(|arg| arg.strip_prefix(key).map(str::to_string))
}

/// Not a test of its own: what the tests below run in a process of another
/// integrity level. The role and its parameters arrive as extra arguments
/// (which the test harness takes for filters that match nothing) and the
/// result leaves as the exit code.
#[test]
#[ignore = "helper: runs at another integrity level on behalf of the tests below"]
fn helper() {
    let Some(role) = argument("role=") else {
        return;
    };
    // `kind=sandboxed`: the sandboxed endpoint, asked for explicitly. (A
    // sandboxed process gets it from the plain endpoint too.)
    let endpoint = || {
        let endpoint = Endpoint::new()
            .with_instance(&argument("instance=").unwrap())
            .unwrap();
        if argument("kind=").as_deref() == Some("sandboxed") {
            endpoint.sandboxed()
        } else {
            endpoint
        }
    };
    let name = || argument("name=").unwrap();
    let code = match role.as_str() {
        // Through this crate, like a well-behaved frontend.
        "connect" => match Connection::connect(&endpoint(), TIMEOUT) {
            Ok(_) => EXIT_OK,
            Err(e) => exit_code_of(&e),
        },
        // The same, for a pipe that may not be there yet.
        "connect-patient" => {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                match Connection::connect(&endpoint(), TIMEOUT) {
                    Ok(_) => break EXIT_OK,
                    Err(TransportError::NotRunning) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(e) => break exit_code_of(&e),
                }
            }
        }
        // Like a frontend that arrives while the host is starting: wait for
        // it, then say something.
        "talk" => {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                match Connection::connect(&endpoint(), TIMEOUT) {
                    Ok(connection) => match connection.write_all(b"hello", TIMEOUT) {
                        Ok(()) => {
                            // Stay until the host has looked at who this
                            // is and hung up.
                            let mut buf = [0u8; 8];
                            let _ = connection.read(&mut buf, Some(TIMEOUT));
                            break EXIT_OK;
                        }
                        Err(_) => break EXIT_OTHER,
                    },
                    Err(TransportError::NotRunning) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(e) => break exit_code_of(&e),
                }
            }
        }
        // Like a second host.
        // Reads the file whose path is in `file=`, as hexadecimal UTF-8;
        // or, as `stat-file`, opens it only to read its size and times.
        "read-file" | "stat-file" => {
            let hex = argument("file=").unwrap();
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            let path = String::from_utf8(bytes).unwrap();
            let result = if role == "read-file" {
                std::fs::read(path).map(drop)
            } else {
                OpenOptions::new()
                    .access_mode(FILE_READ_ATTRIBUTES)
                    .open(path)
                    .and_then(|file| file.metadata())
                    .map(drop)
            };
            match result {
                Ok(()) => EXIT_OK,
                Err(e) if e.kind() == ErrorKind::PermissionDenied => EXIT_ACCESS_DENIED,
                Err(_) => EXIT_OTHER,
            }
        }
        "bind" => match Listener::bind(&endpoint()) {
            Ok(_) => EXIT_OK,
            Err(e) => exit_code_of(&e),
        },
        // Straight at the pipe, like a program that ignores every
        // client-side rule.
        "open" | "open-read" => match raw_open(&name(), role == "open", None) {
            Ok(_) => EXIT_OK,
            Err(ERROR_ACCESS_DENIED) => EXIT_ACCESS_DENIED,
            Err(ERROR_FILE_NOT_FOUND) => EXIT_NOT_RUNNING,
            Err(_) => EXIT_OTHER,
        },
        // With none of the rights to read or write: only the attributes,
        // or only the access list. Opening a pipe connects to it, whatever
        // the rights asked for, so a lower process that got this far would
        // take one of the host's places for connections.
        "open-attributes" | "open-control" => {
            let access = if role == "open-attributes" {
                FILE_READ_ATTRIBUTES | SYNCHRONIZE
            } else {
                READ_CONTROL
            };
            match OpenOptions::new().access_mode(access).open(name()) {
                Ok(_) => EXIT_OK,
                Err(e) => match e.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_ACCESS_DENIED) => EXIT_ACCESS_DENIED,
                    Some(ERROR_FILE_NOT_FOUND) => EXIT_NOT_RUNNING,
                    _ => EXIT_OTHER,
                },
            }
        }
        // The same, then say something and wait for the host to judge.
        "raw-talk" => {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                match raw_open(&name(), true, None) {
                    Ok(mut pipe) => {
                        if pipe.write_all(b"hello").is_err() {
                            break EXIT_OTHER;
                        }
                        let mut buf = [0u8; 8];
                        let _ = pipe.read(&mut buf);
                        break EXIT_OK;
                    }
                    Err(ERROR_FILE_NOT_FOUND) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(ERROR_ACCESS_DENIED) => break EXIT_ACCESS_DENIED,
                    Err(_) => break EXIT_OTHER,
                }
            }
        }
        // Take the name before the real host does, then hold it.
        "squat" => match raw_pipe(&name(), None) {
            Ok(_pipe) => {
                std::thread::sleep(Duration::from_secs(60));
                EXIT_OK
            }
            Err(_) => EXIT_OTHER,
        },
        // A real host, at this process's integrity level: serve one client
        // and report whether it passed the identity check.
        "host" => match Listener::bind(&endpoint()) {
            Err(e) => exit_code_of(&e),
            Ok(listener) => match listener.accept() {
                Err(_) => EXIT_OTHER,
                Ok(connection) => {
                    let mut buf = [0u8; 16];
                    match connection.read(&mut buf, Some(Duration::from_secs(20))) {
                        Ok(n) if n > 0 => EXIT_OK,
                        Err(e) if e.kind() == ErrorKind::PermissionDenied => EXIT_PEER_REJECTED,
                        _ => EXIT_OTHER,
                    }
                }
            },
        },
        _ => EXIT_OTHER,
    };
    std::process::exit(code as i32);
}

/// A helper process that is running or has finished.
struct Helper {
    process: OwnedHandle,
}

impl Helper {
    /// Waits for the helper and returns its exit code.
    fn finish(self) -> u32 {
        let handle = self.process.as_raw_handle();
        // SAFETY: `handle` is a live process handle owned by `self`.
        let wait = unsafe { WaitForSingleObject(handle, 60_000) };
        assert_eq!(wait, WAIT_OBJECT_0, "the helper process did not finish");
        let mut code = 0u32;
        // SAFETY: as above; `code` is valid for writes.
        assert_ne!(unsafe { GetExitCodeProcess(handle, &raw mut code) }, 0);
        code
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // SAFETY: the handle is a live process handle; terminating a process
        // that has already exited fails harmlessly.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

/// Starts this test binary again as the helper, with this process's token
/// lowered to the integrity level `level`.
fn spawn_at(level: &str, role: &str, parameters: &[String]) -> Helper {
    spawn_with(level, None, role, parameters)
}

/// [`spawn_at`], with a restricted token whose restricting SIDs are
/// `restricting` (as strings) besides.
fn spawn_with(
    level: &str,
    restricting: Option<&[&str]>,
    role: &str,
    parameters: &[String],
) -> Helper {
    let exe = std::env::current_exe().unwrap();
    let mut command = format!(
        "\"{}\" --ignored --exact helper --nocapture role={role}",
        exe.display()
    );
    for parameter in parameters {
        assert!(!parameter.contains([' ', '"']));
        command.push(' ');
        command.push_str(parameter);
    }
    let mut command = wide(&command);
    let level = wide(level);

    // SAFETY: every pointer passed below points to a live local of the right
    // type; handles are checked before use and owned by `OwnedHandle`s; the
    // SID allocated by ConvertStringSidToSidW outlives its use in
    // SetTokenInformation and is freed exactly once.
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        assert_ne!(
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
                &raw mut token,
            ),
            0,
            "OpenProcessToken: {}",
            std::io::Error::last_os_error()
        );
        let token = OwnedHandle::from_raw_handle(token);

        // The new token is made from this process's own token directly: a
        // copy (DuplicateTokenEx) or a restricted token of it. Windows lets
        // a process start another with such a token without any privilege;
        // a restricted token made from a copy is neither, and would need
        // SeAssignPrimaryTokenPrivilege (error 1314).
        let copy = match restricting {
            None => {
                let mut copy: HANDLE = ptr::null_mut();
                assert_ne!(
                    DuplicateTokenEx(
                        token.as_raw_handle(),
                        0,
                        ptr::null(),
                        SecurityImpersonation,
                        TokenPrimary,
                        &raw mut copy,
                    ),
                    0,
                    "DuplicateTokenEx: {}",
                    std::io::Error::last_os_error()
                );
                OwnedHandle::from_raw_handle(copy)
            }
            Some(restricting) => {
                let sids: Vec<PSID> = restricting
                    .iter()
                    .map(|text| {
                        let text = wide(text);
                        let mut sid: PSID = ptr::null_mut();
                        assert_ne!(ConvertStringSidToSidW(text.as_ptr(), &raw mut sid), 0);
                        sid
                    })
                    .collect();
                let entries: Vec<SID_AND_ATTRIBUTES> = sids
                    .iter()
                    .map(|&sid| SID_AND_ATTRIBUTES {
                        Sid: sid,
                        Attributes: 0,
                    })
                    .collect();
                let mut restricted: HANDLE = ptr::null_mut();
                let ok = CreateRestrictedToken(
                    token.as_raw_handle(),
                    0,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    entries.len() as u32,
                    entries.as_ptr(),
                    &raw mut restricted,
                );
                let error = std::io::Error::last_os_error();
                for sid in sids {
                    LocalFree(sid);
                }
                assert_ne!(ok, 0, "CreateRestrictedToken: {error}");
                OwnedHandle::from_raw_handle(restricted)
            }
        };

        let mut sid: PSID = ptr::null_mut();
        assert_ne!(ConvertStringSidToSidW(level.as_ptr(), &raw mut sid), 0);
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: GROUP_INTEGRITY,
            },
        };
        let set = SetTokenInformation(
            copy.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid),
        );
        let set_error = std::io::Error::last_os_error();
        LocalFree(sid);
        assert_ne!(set, 0, "SetTokenInformation: {set_error}");

        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut info = PROCESS_INFORMATION::default();
        assert_ne!(
            CreateProcessAsUserW(
                copy.as_raw_handle(),
                ptr::null(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                0,
                CREATE_NO_WINDOW,
                ptr::null(),
                ptr::null(),
                &raw const startup,
                &raw mut info,
            ),
            0,
            "CreateProcessAsUserW: {}",
            std::io::Error::last_os_error()
        );
        drop(OwnedHandle::from_raw_handle(info.hThread));
        Helper {
            process: OwnedHandle::from_raw_handle(info.hProcess),
        }
    }
}

fn instance_parameter(endpoint: &Endpoint) -> String {
    format!("instance={}", endpoint.instance().unwrap())
}

const SANDBOXED: &str = "kind=sandboxed";

fn name_parameter(name: &str) -> String {
    format!("name={name}")
}

/// A path as a helper parameter: hexadecimal, since paths may hold spaces.
fn file_parameter(path: &std::path::Path) -> String {
    let hex: String = path
        .to_str()
        .unwrap()
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("file={hex}")
}

fn elevated(test: &str) -> bool {
    let elevated = integrity_class().unwrap() == IntegrityClass::Elevated;
    if !elevated {
        eprintln!("{test}: SKIPPED the part that needs an elevated test process");
    }
    elevated
}

/// Polls until something has created the pipe `name`.
fn wait_for_pipe(name: &str) -> File {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match raw_open(name, true, None) {
            Ok(pipe) => return pipe,
            Err(code) => {
                assert!(
                    Instant::now() < deadline,
                    "the pipe never appeared (last error {code})"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn assert_untrusted<T: std::fmt::Debug>(result: Result<T, TransportError>) -> &'static str {
    match result {
        Err(TransportError::Untrusted(why)) => why,
        other => panic!("expected the pipe to be refused as untrusted, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn a_frontend_of_the_same_user_connects_and_a_second_host_is_detected() {
    let test = TestEndpoint::new();
    assert!(matches!(
        Connection::connect(&test.endpoint, TIMEOUT),
        Err(TransportError::NotRunning)
    ));
    let listener = Listener::bind(&test.endpoint).unwrap();

    let accepting = std::thread::spawn(move || {
        let connection = listener.accept().unwrap();
        // Nothing is written to a client before it has been identified,
        // which is only possible once it has sent something.
        let early = connection.write_all(b"early", TIMEOUT);
        let mut buf = [0u8; 16];
        let n = connection.read(&mut buf, Some(TIMEOUT)).unwrap();
        connection.write_all(b"pong", TIMEOUT).unwrap();
        (
            listener,
            early.map_err(|e| e.kind()),
            buf[..n].to_vec(),
            connection.peer().pid,
        )
    });
    let client = Connection::connect(&test.endpoint, TIMEOUT).unwrap();
    assert_eq!(client.peer().pid, Some(std::process::id()));
    client.write_all(b"ping", TIMEOUT).unwrap();
    let mut buf = [0u8; 16];
    let n = client.read(&mut buf, Some(TIMEOUT)).unwrap();
    assert_eq!(&buf[..n], b"pong");
    let (listener, early, received, client_pid) = accepting.join().unwrap();
    assert_eq!(early, Err(ErrorKind::PermissionDenied));
    assert_eq!(received, b"ping");
    assert_eq!(client_pid, Some(std::process::id()));

    // A second host on the same endpoint finds the first and says so. It
    // finds out by connecting like a frontend and leaving at once, which the
    // first host may or may not get to see as a connection: `accept` skips
    // a client that is already gone. So the accepting thread is stopped
    // rather than waited for.
    let closer = listener.closer();
    let serving = std::thread::spawn(move || {
        let _ = listener.accept();
        listener
    });
    assert!(matches!(
        Listener::bind(&test.endpoint),
        Err(TransportError::AlreadyRunning)
    ));
    closer.close();
    let listener = serving.join().unwrap();

    // Once the host is gone its name is free again.
    drop(client);
    drop(listener);
    assert!(matches!(
        Connection::connect(&test.endpoint, TIMEOUT),
        Err(TransportError::NotRunning)
    ));
    Listener::bind(&test.endpoint).unwrap();
}

#[test]
fn a_low_integrity_process_is_kept_out_of_the_ordinary_pipe() {
    let test = TestEndpoint::new();
    let _listener = Listener::bind(&test.endpoint).unwrap();
    let name = pipe_name(&test.endpoint).unwrap();

    // The pipe's integrity label stops it in the kernel, for writing and
    // for reading, whatever code the process runs; and for rights that are
    // neither, with which it would connect all the same.
    for role in ["open", "open-read", "open-attributes", "open-control"] {
        assert_eq!(
            spawn_at(LOW, role, &[name_parameter(&name)]).finish(),
            EXIT_ACCESS_DENIED,
            "{role}"
        );
    }
    // This crate, inside such a process, looks for the sandboxed endpoint
    // instead, which nobody serves here ...
    assert_eq!(
        spawn_at(LOW, "connect", &[instance_parameter(&test.endpoint)]).finish(),
        EXIT_NOT_RUNNING
    );
    // ... and does not try to be a host.
    assert_eq!(
        spawn_at(LOW, "bind", &[instance_parameter(&test.endpoint)]).finish(),
        EXIT_FORBIDDEN
    );
}

#[test]
fn a_low_integrity_process_cannot_read_the_user_data() {
    let root = std::env::temp_dir().join(format!("tsubame-access-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    // A file of the user without the data directory's label: a
    // low-integrity process reads it, so the refusal below is the label's.
    let plain = root.join("plain.txt");
    std::fs::write(&plain, b"x").unwrap();
    let dir = PrivateDir::open(root.join("data")).unwrap();
    dir.write("learning.tsv", b"x").unwrap();
    let private = dir.path().join("learning.tsv");

    for role in ["read-file", "stat-file"] {
        assert_eq!(
            spawn_at(LOW, role, &[file_parameter(&plain)]).finish(),
            EXIT_OK,
            "{role}"
        );
        // Not even when the user last saved what was learned, or how much.
        assert_eq!(
            spawn_at(LOW, role, &[file_parameter(&private)]).finish(),
            EXIT_ACCESS_DENIED,
            "{role}"
        );
    }
    // An ordinary process of the user reads it.
    assert_eq!(
        spawn_at(MEDIUM, "read-file", &[file_parameter(&private)]).finish(),
        EXIT_OK
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn sandboxed_and_ordinary_processes_reach_the_sandboxed_endpoint() {
    // A low-integrity process asks for the plain endpoint and gets the
    // sandboxed one; an ordinary process may ask for it. (An AppContainer
    // is tried by the probe in CI.)
    for (level, parameters) in [(LOW, vec![]), (MEDIUM, vec![SANDBOXED.to_string()])] {
        let test = TestEndpoint::new();
        let host = spawn_at(
            MEDIUM,
            "host",
            &[instance_parameter(&test.endpoint), SANDBOXED.to_string()],
        );
        let mut client_parameters = parameters;
        client_parameters.push(instance_parameter(&test.endpoint));
        assert_eq!(
            spawn_at(level, "talk", &client_parameters).finish(),
            EXIT_OK,
            "{level}"
        );
        assert_eq!(host.finish(), EXIT_OK, "{level}");
    }
}

#[test]
fn only_an_ordinary_host_serves_the_sandboxed_endpoint() {
    let test = TestEndpoint::new();
    // Not a sandboxed process ...
    assert_eq!(
        spawn_at(
            LOW,
            "bind",
            &[instance_parameter(&test.endpoint), SANDBOXED.to_string()]
        )
        .finish(),
        EXIT_FORBIDDEN
    );
    // ... and not an elevated one, which does not use it as a client either.
    if elevated("only_an_ordinary_host_serves_the_sandboxed_endpoint") {
        let sandboxed = test.endpoint.clone().sandboxed();
        assert!(matches!(
            Listener::bind(&sandboxed),
            Err(TransportError::Forbidden(_))
        ));
        assert!(matches!(
            Connection::connect(&sandboxed, TIMEOUT),
            Err(TransportError::Forbidden(_))
        ));
        assert!(matches!(
            pipe_name(&sandboxed),
            Err(TransportError::Forbidden(_))
        ));
    }
}

#[test]
fn a_sandboxed_pipe_served_by_a_sandboxed_process_is_never_used() {
    let test = TestEndpoint::new();
    let name = sandboxed_pipe_name(&test.endpoint);
    // A low-integrity process takes the sandboxed endpoint's name first.
    // Owner, DACL and label of its pipe would pass; the process behind it
    // does not.
    let squatter = spawn_at(LOW, "squat", &[name_parameter(&name)]);
    assert_eq!(
        spawn_at(
            LOW,
            "connect-patient",
            &[instance_parameter(&test.endpoint)]
        )
        .finish(),
        EXIT_UNTRUSTED
    );
    // An ordinary host refuses to start on it rather than share the name.
    assert_eq!(
        spawn_at(
            MEDIUM,
            "bind",
            &[instance_parameter(&test.endpoint), SANDBOXED.to_string()]
        )
        .finish(),
        EXIT_UNTRUSTED
    );
    drop(squatter);
}

#[test]
fn a_restricted_token_is_refused_at_the_sandboxed_endpoint() {
    let test = TestEndpoint::new();
    let sid = own_sid(&test.endpoint);
    // Restricting SIDs that include the user, so that the pipe's DACL lets
    // the process in and the host's own check is what stops it.
    let restricting = [
        sid.as_str(),
        "S-1-1-0",
        "S-1-5-11",
        "S-1-5-12",
        "S-1-5-32-545",
    ];
    // This crate, in such a process, does not try ...
    assert_eq!(
        spawn_with(
            MEDIUM,
            Some(&restricting),
            "connect",
            &[instance_parameter(&test.endpoint)]
        )
        .finish(),
        EXIT_FORBIDDEN
    );
    // ... and the host turns it away when it tries regardless.
    let host = spawn_at(
        MEDIUM,
        "host",
        &[instance_parameter(&test.endpoint), SANDBOXED.to_string()],
    );
    let client = spawn_with(
        MEDIUM,
        Some(&restricting),
        "raw-talk",
        &[name_parameter(&sandboxed_pipe_name(&test.endpoint))],
    );
    assert_eq!(client.finish(), EXIT_OK, "the restricted process got in");
    assert_eq!(host.finish(), EXIT_PEER_REJECTED);
}

#[test]
fn an_ordinary_process_cannot_reach_an_elevated_host() {
    if !elevated("an_ordinary_process_cannot_reach_an_elevated_host") {
        return;
    }
    let test = TestEndpoint::new();
    let _listener = Listener::bind(&test.endpoint).unwrap();
    let name = pipe_name(&test.endpoint).unwrap();

    for role in ["open", "open-read", "open-attributes", "open-control"] {
        assert_eq!(
            spawn_at(MEDIUM, role, &[name_parameter(&name)]).finish(),
            EXIT_ACCESS_DENIED,
            "{role}"
        );
    }
    // A well-behaved ordinary frontend looks for the ordinary host, under
    // another name, and finds none.
    assert_eq!(
        spawn_at(MEDIUM, "connect", &[instance_parameter(&test.endpoint)]).finish(),
        EXIT_NOT_RUNNING
    );
}

#[test]
fn an_elevated_process_does_not_use_the_ordinary_host_and_is_not_served_by_it() {
    if !elevated("an_elevated_process_does_not_use_the_ordinary_host_and_is_not_served_by_it") {
        return;
    }
    let test = TestEndpoint::new();
    // An ordinary host, in a process of medium integrity.
    let host = spawn_at(MEDIUM, "host", &[instance_parameter(&test.endpoint)]);
    let mut pipe = wait_for_pipe(&ordinary_pipe_name(&test.endpoint));

    // This crate, in this elevated process, does not see that host at all.
    assert!(matches!(
        Connection::connect(&test.endpoint, TIMEOUT),
        Err(TransportError::NotRunning)
    ));

    // Windows lets a more privileged process of the same user open the
    // pipe. The host itself refuses to serve it.
    pipe.write_all(b"hello").unwrap();
    assert_eq!(host.finish(), EXIT_PEER_REJECTED);
    let mut buf = [0u8; 16];
    assert!(matches!(pipe.read(&mut buf), Ok(0) | Err(_)));
}

/// The tests above run in the test process, which is elevated on the CI
/// runners. This is the everyday case: host and frontend both ordinary.
#[test]
fn ordinary_processes_reach_the_ordinary_host() {
    if !elevated("ordinary_processes_reach_the_ordinary_host") {
        return;
    }
    let test = TestEndpoint::new();
    let host = spawn_at(MEDIUM, "host", &[instance_parameter(&test.endpoint)]);
    let frontend = spawn_at(MEDIUM, "talk", &[instance_parameter(&test.endpoint)]);
    assert_eq!(frontend.finish(), EXIT_OK);
    assert_eq!(host.finish(), EXIT_OK);
}

#[test]
fn a_pipe_whose_server_is_not_what_its_descriptor_says_is_never_used() {
    if !elevated("a_pipe_whose_server_is_not_what_its_descriptor_says_is_never_used") {
        return;
    }
    let test = TestEndpoint::new();
    let sid = own_sid(&test.endpoint);
    // The ordinary host's name, owner and label, all as they should be: but
    // the process behind the pipe is this one, which is not an ordinary
    // process. Only looking at the server process itself tells.
    let pipe = raw_pipe(
        &ordinary_pipe_name(&test.endpoint),
        Some(&format!("O:{sid}D:P(A;;GA;;;{sid})S:(ML;;NWNR;;;ME)")),
    )
    .unwrap();
    assert_eq!(
        spawn_at(MEDIUM, "connect", &[instance_parameter(&test.endpoint)]).finish(),
        EXIT_UNTRUSTED
    );
    assert_eq!(
        spawn_at(MEDIUM, "bind", &[instance_parameter(&test.endpoint)]).finish(),
        EXIT_UNTRUSTED
    );
    drop(pipe);
}

#[test]
fn a_pipe_created_by_a_less_trusted_process_is_never_used() {
    let mut levels = vec![LOW];
    if elevated("a_pipe_created_by_a_less_trusted_process_is_never_used") {
        levels.push(MEDIUM);
    }
    for level in levels {
        let test = TestEndpoint::new();
        let name = pipe_name(&test.endpoint).unwrap();
        // The other process takes the host's name before the host starts.
        let squatter = spawn_at(level, "squat", &[name_parameter(&name)]);
        let deadline = Instant::now() + Duration::from_secs(20);
        let refusal = loop {
            match Connection::connect(&test.endpoint, TIMEOUT) {
                Err(TransportError::NotRunning) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => break other,
            }
        };
        // A frontend refuses it before sending anything ...
        assert_untrusted(refusal);
        // ... and the host refuses to start rather than share the name.
        assert_untrusted(Listener::bind(&test.endpoint));
        drop(squatter);
    }
}

/// What a frontend's check of the host rests on: Windows names the process
/// that created a pipe instance as its server, and the server cannot name
/// another. (`SetNamedPipeAttribute` sets attributes of a pipe; the one a
/// client of a file server may set, its own process id as the server sees
/// it, is the reason to try.) If a process could name another, anything
/// that may add an instance to the sandboxed endpoint, low-integrity
/// processes among them, would pass for an ordinary host by naming one.
#[test]
fn a_pipe_server_cannot_claim_another_process_id() {
    let name = format!(
        r"\\.\pipe\tsubame-test-claim-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let server = raw_pipe(&name, None).unwrap();
    // The System process: one that certainly exists and is not this one.
    let claimed = 4u32;
    let set = set_pipe_attribute(&server, "ServerProcessId", &claimed.to_ne_bytes());
    eprintln!("setting the server's process id: {set:?}");
    let client = raw_open(&name, true, None).unwrap();
    let mut pid = 0u32;
    // SAFETY: a live pipe handle; `pid` is valid for writes.
    assert_ne!(
        unsafe { GetNamedPipeServerProcessId(client.as_raw_handle(), &raw mut pid) },
        0
    );
    assert_eq!(
        pid,
        std::process::id(),
        "the pipe's server is named as {pid} (setting it: {set:?})"
    );
}

/// Calls `SetNamedPipeAttribute` (exported by Windows, not in its headers)
/// with a pipe attribute; the error is Windows's, or says the function was
/// not found.
fn set_pipe_attribute(pipe: &OwnedHandle, attribute: &str, value: &[u8]) -> Result<(), String> {
    type SetNamedPipeAttribute =
        unsafe extern "system" fn(HANDLE, i32, *const u8, *const c_void, usize) -> i32;
    /// `PipeAttribute` of `PIPE_ATTRIBUTE_TYPE`.
    const PIPE_ATTRIBUTE: i32 = 0;
    let mut function = None;
    for module in ["kernel32.dll", "kernelbase.dll"] {
        let module = wide(module);
        // SAFETY: NUL-terminated names; the module stays loaded (both are
        // in every process), and the function found has the signature
        // above.
        unsafe {
            let handle = GetModuleHandleW(module.as_ptr());
            if handle.is_null() {
                continue;
            }
            if let Some(found) = GetProcAddress(handle, c"SetNamedPipeAttribute".as_ptr().cast()) {
                function = Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    SetNamedPipeAttribute,
                >(found));
                break;
            }
        }
    }
    let function = function.ok_or("SetNamedPipeAttribute not found")?;
    let name: Vec<u8> = attribute.bytes().chain([0]).collect();
    // SAFETY: a live pipe handle, a NUL-terminated name, and a value of the
    // length given.
    let ok = unsafe {
        function(
            pipe.as_raw_handle(),
            PIPE_ATTRIBUTE,
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

#[test]
fn a_pipe_with_the_wrong_label_or_owner_is_never_used() {
    let test = TestEndpoint::new();
    let name = pipe_name(&test.endpoint).unwrap();
    let sid = own_sid(&test.endpoint);

    // Owned by the user and open to the user, but labelled low: what a
    // sandboxed process of the same user could create.
    let squatter = raw_pipe(
        &name,
        Some(&format!("O:{sid}D:P(A;;GA;;;{sid})S:(ML;;NW;;;LW)")),
    )
    .unwrap();
    let why = assert_untrusted(Connection::connect(&test.endpoint, TIMEOUT));
    assert!(why.contains("integrity label"), "{why}");
    assert_untrusted(Listener::bind(&test.endpoint));
    drop(squatter);

    // Labelled like the real one, but owned by somebody else. Only an
    // administrator can create such a thing in a test.
    if elevated("a_pipe_with_the_wrong_label_or_owner_is_never_used") {
        let squatter = raw_pipe(
            &name,
            Some(&format!("O:BAD:P(A;;GA;;;{sid})S:(ML;;NWNR;;;HI)")),
        )
        .unwrap();
        let why = assert_untrusted(Connection::connect(&test.endpoint, TIMEOUT));
        assert!(why.contains("another user"), "{why}");
        assert_untrusted(Listener::bind(&test.endpoint));
        drop(squatter);
    }

    // With the squatter gone, the host starts normally.
    Listener::bind(&test.endpoint).unwrap();
}

#[test]
fn a_client_that_hides_its_identity_is_rejected() {
    let test = TestEndpoint::new();
    let listener = Listener::bind(&test.endpoint).unwrap();
    let name = pipe_name(&test.endpoint).unwrap();

    let accepting = std::thread::spawn(move || {
        let connection = listener.accept().unwrap();
        let mut buf = [0u8; 16];
        let result = connection.read(&mut buf, Some(TIMEOUT));
        // Nothing the client sent is handed on.
        (
            result.map_err(|e| e.kind()),
            connection.write_all(b"x", TIMEOUT).is_err(),
        )
    });
    // An anonymous-level client: the host may not learn who it is.
    let mut pipe = raw_open(&name, true, Some(SECURITY_ANONYMOUS)).unwrap();
    pipe.write_all(b"hello").unwrap();
    let (read, write_refused) = accepting.join().unwrap();
    assert_eq!(read, Err(ErrorKind::PermissionDenied));
    assert!(write_refused);
    let mut buf = [0u8; 16];
    assert!(matches!(pipe.read(&mut buf), Ok(0) | Err(_)));
}
