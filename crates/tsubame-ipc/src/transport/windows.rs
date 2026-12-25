//! Named pipe transport (Windows).
//!
//! The pipe is `\\.\pipe\tsubame-host-<user SID>-<session id>-<m|h|s>`, with
//! an optional `-<instance>` suffix (`m` ordinary, `h` elevated, `s` the
//! sandboxed endpoint). The name alone gives no protection (any
//! process can ask for any pipe name), so both ends check who they are
//! talking to:
//!
//! * **The host** creates the pipe with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so
//!   it fails rather than joining a pipe somebody else created under its
//!   name, and with an explicit security descriptor:
//!   owner = the user; a protected DACL with one entry that lets the user
//!   read and write; and a mandatory integrity label at the host's own
//!   integrity class with no-write-up and no-read-up, which keeps out every
//!   process of lower integrity, sandboxed ones included, even though they
//!   run as the same user. `PIPE_REJECT_REMOTE_CLIENTS` keeps out other
//!   machines. After a client has sent its first bytes the host
//!   impersonates it just long enough to read its token and requires the
//!   same user, the same session and the same integrity class.
//! * **A frontend** opens the pipe with `SECURITY_IDENTIFICATION`, so that
//!   whoever serves it can identify the frontend but not act as it, and
//!   before sending anything requires that the pipe's owner is the user,
//!   that its integrity label is in the frontend's own class (a process of
//!   lower integrity cannot label a pipe higher than itself, so this defeats
//!   a squatter that is less privileged than the frontend) and that the
//!   server is in the same session.
//!
//! Which processes may talk to a host is decided by [`integrity_class`]; the
//! reasoning is in `docs/ipc-security.md`.
//!
//! **The sandboxed endpoint** is a second pipe of the ordinary (medium)
//! host, `...-<session id>-s[-<instance>]`, for sandboxed processes of the
//! same user and session. Its descriptor differs from the ordinary one in
//! two places: an entry that lets every AppContainer (`ALL APPLICATION
//! PACKAGES`) read and write, but not add instances, and a low integrity
//! label instead of a medium one. The host admits AppContainers and
//! low-integrity processes there, never restricted tokens, and treats
//! every connection as untrusted (the host's rules, not this file's). A
//! client checks the pipe as it would the ordinary one, except that it
//! expects the low label and a server that is an ordinary process. The low
//! label proves little about who serves an instance, so it is the check of
//! the server process that has a client refuse a server that is not an
//! ordinary process of the same user and session before it sends anything;
//! that such a server can be in the client's way is not prevented. So that
//! an AppContainer client can make that check, the host lets AppContainers
//! query its process and its token.
//!
//! All I/O is overlapped so that every read and write can have a deadline
//! and can be interrupted by [`Connection::shutdown`].
//!
//! Every `unsafe` block in this file is a call into the Windows API; each
//! says what makes it sound.

use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_HANDLE_EOF,
    ERROR_INSUFFICIENT_BUFFER, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, ERROR_SUCCESS, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetSecurityInfo, NO_MULTIPLE_TRUSTEE,
    SDDL_REVISION_1, SE_KERNEL_OBJECT, SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID,
    TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, GetLengthSid, GetSidSubAuthority,
    GetSidSubAuthorityCount, GetTokenInformation, IsTokenRestricted, IsValidSid,
    LABEL_SECURITY_INFORMATION, NO_INHERITANCE, OWNER_SECURITY_INFORMATION, PSID, RevertToSelf,
    SECURITY_ATTRIBUTES, SYSTEM_MANDATORY_LABEL_ACE, TOKEN_APPCONTAINER_INFORMATION,
    TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenAppContainerSid,
    TokenIntegrityLevel, TokenIsAppContainer, TokenSessionId, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_GENERIC_READ,
    FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, READ_CONTROL, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WRITE_DAC, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::JobObjects::{
    IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    QueryInformationJobObject,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    GetNamedPipeServerProcessId, GetNamedPipeServerSessionId, ImpersonateNamedPipeClient,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
    PIPE_WAIT, PeekNamedPipe,
};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateEventW,
    CreateProcessW, GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, INFINITE,
    OpenProcess, OpenProcessToken, OpenThreadToken, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW, SetEvent, WaitForMultipleObjects,
};

use super::{Endpoint, PeerInfo, TransportError, clamp_timeout};

/// Integrity level RIDs (the last sub-authority of an integrity SID).
const RID_MEDIUM: u32 = 0x2000;
const RID_HIGH: u32 = 0x3000;
const RID_SYSTEM: u32 = 0x4000;
/// `SYSTEM_MANDATORY_LABEL_ACE_TYPE`.
const ACE_TYPE_MANDATORY_LABEL: u8 = 0x11;

/// What the pipe's DACL grants the user: `FILE_GENERIC_READ |
/// FILE_GENERIC_WRITE`. This includes `FILE_CREATE_PIPE_INSTANCE`, which
/// cannot be withheld: the host itself needs it for every further instance,
/// and host and frontends are the same user. On the ordinary pipe the
/// mandatory label keeps lower-integrity processes from it, since it is a
/// write access.
const PIPE_ACCESS_FOR_USER: &str = "0x12019f";

/// What the sandboxed endpoint's DACL grants every AppContainer (`ALL
/// APPLICATION PACKAGES`): `FILE_GENERIC_READ | FILE_WRITE_DATA`, which is
/// enough to connect, read, write and look at the pipe's security
/// descriptor. Not `FILE_CREATE_PIPE_INSTANCE`: an AppContainer cannot add
/// an instance of its own to the pipe. Less privileged sandboxes
/// (`ALL RESTRICTED APPLICATION PACKAGES`) are not named, so they stay out.
const PIPE_ACCESS_FOR_APP_CONTAINERS: &str = "0x12008b";

/// What a frontend asks for when it opens a host's pipe: what reading and
/// writing need, which is also no more than an AppContainer is granted.
const CLIENT_ACCESS: u32 = FILE_GENERIC_READ | FILE_WRITE_DATA;

/// `ALL APPLICATION PACKAGES`: every AppContainer has this SID.
const ALL_APP_PACKAGES: &str = "S-1-15-2-1";

/// Buffer sizes requested for the pipe; a frame is at most 64 KiB.
const PIPE_BUFFER: u32 = 65_536;

/// How trusted a process is, which decides whether it may use a host and
/// which one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrityClass {
    /// Low or untrusted integrity, an AppContainer, or a restricted token.
    /// Uses the ordinary host's sandboxed endpoint, where it may only type;
    /// a process with a restricted token may not use a host at all.
    Sandboxed,
    /// Medium integrity: ordinary applications. Uses the user's ordinary
    /// host.
    Normal,
    /// High integrity: elevated through UAC, or an administrator with UAC
    /// switched off. Uses a separate host that itself runs elevated, never
    /// the ordinary one.
    Elevated,
    /// System integrity or a service account. May not use a host.
    System,
}

/// The integrity class of the calling process.
pub fn integrity_class() -> io::Result<IntegrityClass> {
    Ok(own_identity()?.class)
}

pub(crate) fn last_error() -> io::Error {
    io::Error::last_os_error()
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Takes ownership of a handle returned by a Windows API.
pub(crate) fn owned(handle: HANDLE) -> OwnedHandle {
    // SAFETY: callers pass a handle they have just received from an API that
    // transfers ownership to the caller, have checked that it is valid, and
    // do not use the raw value again except through the returned object.
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

/// A manual-reset event, initially not signalled.
fn new_event() -> io::Result<OwnedHandle> {
    // SAFETY: null security attributes and a null name are documented as
    // valid; the call has no other preconditions.
    let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if handle.is_null() {
        return Err(last_error());
    }
    Ok(owned(handle))
}

/// An 8-byte aligned buffer of at least `bytes` bytes, for structures the
/// system fills in.
fn aligned_buffer(bytes: usize) -> Vec<u64> {
    vec![0u64; bytes.div_ceil(8).max(1)]
}

// ---------------------------------------------------------------------------
// Tokens and identity
// ---------------------------------------------------------------------------

struct Token(OwnedHandle);

impl Token {
    fn of_current_process() -> io::Result<Token> {
        let mut handle: HANDLE = ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo handle that is always
        // valid; `handle` is a valid place for the result.
        let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut handle) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(Token(owned(handle)))
    }

    /// The token of another process, to read who it is.
    fn of_process(pid: u32) -> io::Result<Token> {
        // SAFETY: OpenProcess has no memory-safety preconditions; the result
        // is checked before use.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(last_error());
        }
        let process = owned(process);
        let mut handle: HANDLE = ptr::null_mut();
        // SAFETY: `process` is a live process handle opened with the right
        // this call needs; `handle` is a valid place for the result.
        let ok = unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &raw mut handle) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(Token(owned(handle)))
    }

    /// The token the calling thread is impersonating.
    fn of_impersonating_thread() -> io::Result<Token> {
        let mut handle: HANDLE = ptr::null_mut();
        // SAFETY: GetCurrentThread returns a pseudo handle that is always
        // valid; `handle` is a valid place for the result. The token is
        // opened with the process's own rights (OpenAsSelf), because an
        // identification-level token may not be used for the access check.
        let ok = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &raw mut handle) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(Token(owned(handle)))
    }

    /// Reads a variable-size token property into an aligned buffer.
    fn information(&self, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
        let mut needed = 0u32;
        // SAFETY: a null buffer of length zero is the documented way to ask
        // for the required size; `needed` is valid for writes.
        let ok = unsafe {
            GetTokenInformation(
                self.0.as_raw_handle(),
                class,
                ptr::null_mut(),
                0,
                &raw mut needed,
            )
        };
        if ok != 0 || needed == 0 {
            return Err(io::Error::other("unexpected empty token information"));
        }
        // SAFETY: GetLastError has no preconditions.
        if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            return Err(last_error());
        }
        let mut buffer = aligned_buffer(needed as usize);
        let capacity = (buffer.len() * 8) as u32;
        // SAFETY: `buffer` is writable for `capacity` bytes and suitably
        // aligned for any token structure; `needed` is valid for writes.
        let ok = unsafe {
            GetTokenInformation(
                self.0.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                capacity,
                &raw mut needed,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(buffer)
    }

    /// Reads a token property that is a single 32-bit value.
    fn information_u32(&self, class: TOKEN_INFORMATION_CLASS) -> io::Result<u32> {
        let mut value = 0u32;
        let mut written = 0u32;
        // SAFETY: `value` is writable for the four bytes passed as the
        // length; `written` is valid for writes.
        let ok = unsafe {
            GetTokenInformation(
                self.0.as_raw_handle(),
                class,
                (&raw mut value).cast(),
                4,
                &raw mut written,
            )
        };
        if ok == 0 || written != 4 {
            return Err(last_error());
        }
        Ok(value)
    }

    /// The user's SID, as its binary form.
    fn user_sid(&self) -> io::Result<Vec<u8>> {
        let buffer = self.information(TokenUser)?;
        // SAFETY: on success the buffer starts with a TOKEN_USER whose SID
        // pointer points into the same buffer, which is alive and aligned.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        copy_sid(sid)
    }

    fn session_id(&self) -> io::Result<u32> {
        self.information_u32(TokenSessionId)
    }

    fn is_app_container(&self) -> io::Result<bool> {
        Ok(self.information_u32(TokenIsAppContainer)? != 0)
    }

    /// Whether the token carries a list of restricting SIDs: the third way,
    /// besides low integrity and AppContainers, in which Windows programs
    /// sandbox themselves.
    fn is_restricted(&self) -> bool {
        // SAFETY: the handle is a live token opened with TOKEN_QUERY.
        unsafe { IsTokenRestricted(self.0.as_raw_handle()) != 0 }
    }

    /// The SID of the token's AppContainer, in binary form, if it belongs
    /// to one.
    fn app_container_sid(&self) -> io::Result<Option<Vec<u8>>> {
        let buffer = self.information(TokenAppContainerSid)?;
        // SAFETY: on success the buffer starts with a
        // TOKEN_APPCONTAINER_INFORMATION whose SID pointer is null or points
        // into the same buffer.
        let sid = unsafe {
            (*buffer.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer
        };
        if sid.is_null() {
            return Ok(None);
        }
        copy_sid(sid).map(Some)
    }

    /// The integrity level, as the RID of the token's integrity SID.
    fn integrity_rid(&self) -> io::Result<u32> {
        let buffer = self.information(TokenIntegrityLevel)?;
        // SAFETY: on success the buffer starts with a TOKEN_MANDATORY_LABEL
        // whose SID pointer points into the same buffer.
        let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid };
        last_sub_authority(sid)
    }

    fn identity(&self) -> io::Result<Identity> {
        let sid = self.user_sid()?;
        let sid_string = sid_to_string(&sid)?;
        let rid = self.integrity_rid()?;
        let app_container = self.is_app_container()?;
        let restricted = self.is_restricted();
        let class = if app_container || restricted || rid < RID_MEDIUM {
            IntegrityClass::Sandboxed
        } else if is_service_account(&sid_string) || rid >= RID_SYSTEM {
            IntegrityClass::System
        } else if rid >= RID_HIGH {
            IntegrityClass::Elevated
        } else {
            IntegrityClass::Normal
        };
        Ok(Identity {
            sid,
            sid_string,
            session: self.session_id()?,
            class,
            app_container,
            restricted,
        })
    }
}

/// LocalSystem, LocalService and NetworkService.
fn is_service_account(sid_string: &str) -> bool {
    matches!(sid_string, "S-1-5-18" | "S-1-5-19" | "S-1-5-20")
}

/// Copies a SID out of system-owned memory.
fn copy_sid(sid: PSID) -> io::Result<Vec<u8>> {
    // SAFETY: callers pass a pointer the system returned as a SID inside a
    // live buffer; IsValidSid checks its structure before the length is
    // trusted, and the bytes read are exactly that length.
    unsafe {
        if sid.is_null() || IsValidSid(sid) == 0 {
            return Err(io::Error::other("the system returned an invalid SID"));
        }
        let len = GetLengthSid(sid) as usize;
        Ok(std::slice::from_raw_parts(sid.cast::<u8>(), len).to_vec())
    }
}

fn last_sub_authority(sid: PSID) -> io::Result<u32> {
    // SAFETY: as in `copy_sid`: the pointer is a SID in a live buffer and is
    // validated first; the sub-authority index is within the count the SID
    // itself reports.
    unsafe {
        if sid.is_null() || IsValidSid(sid) == 0 {
            return Err(io::Error::other("the system returned an invalid SID"));
        }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return Err(io::Error::other("integrity SID without a level"));
        }
        Ok(*GetSidSubAuthority(sid, u32::from(count) - 1))
    }
}

fn sid_to_string(sid: &[u8]) -> io::Result<String> {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: `sid` holds a complete SID copied by `copy_sid`; the API only
    // reads it. `text` is a valid place for the result.
    let ok = unsafe { ConvertSidToStringSidW(sid.as_ptr().cast_mut().cast(), &raw mut text) };
    if ok == 0 || text.is_null() {
        return Err(last_error());
    }
    // SAFETY: on success `text` is a NUL-terminated UTF-16 string allocated
    // with LocalAlloc; it is read up to the terminator and freed exactly
    // once.
    unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let string = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(string)
    }
}

/// Who a process is, as far as the transport cares.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    /// The user's SID in binary form.
    sid: Vec<u8>,
    sid_string: String,
    /// Terminal Services session id.
    session: u32,
    class: IntegrityClass,
    /// Whether the process runs in an AppContainer.
    app_container: bool,
    /// Whether its token carries restricting SIDs.
    restricted: bool,
}

fn own_identity() -> io::Result<Identity> {
    static OWN: OnceLock<Identity> = OnceLock::new();
    if let Some(identity) = OWN.get() {
        return Ok(identity.clone());
    }
    let identity = Token::of_current_process()?.identity()?;
    Ok(OWN.get_or_init(|| identity).clone())
}

/// The user this process runs as: the SID in binary form and as a string.
pub(crate) fn own_sid() -> io::Result<(Vec<u8>, String)> {
    let own = own_identity()?;
    Ok((own.sid, own.sid_string))
}

/// Refuses processes that must not use `endpoint`, as a client or as its
/// host.
fn usable_identity(endpoint: &Endpoint) -> Result<Identity, TransportError> {
    usable_identity_of(endpoint, own_identity()?)
}

fn usable_identity_of(endpoint: &Endpoint, own: Identity) -> Result<Identity, TransportError> {
    match own.class {
        IntegrityClass::System => Err(TransportError::Forbidden(
            "system processes and service accounts do not use the engine host",
        )),
        // Restricted tokens are how some programs build sandboxes that are
        // stricter than low integrity (a browser's renderer, for one). The
        // sandboxed endpoint's descriptor keeps most of them out anyway; they
        // are not let in where it would not.
        IntegrityClass::Sandboxed if own.restricted => Err(TransportError::Forbidden(
            "processes with a restricted token cannot reach the engine host",
        )),
        IntegrityClass::Elevated if endpoint.is_sandboxed() => Err(TransportError::Forbidden(
            "an elevated process does not use the endpoint for sandboxed processes",
        )),
        _ => Ok(own),
    }
}

/// Whether `own` reaches hosts at `endpoint` through the sandboxed endpoint:
/// when it asked for it, and always when it is sandboxed itself.
fn uses_sandboxed_endpoint(endpoint: &Endpoint, own: &Identity) -> bool {
    endpoint.is_sandboxed() || own.class == IntegrityClass::Sandboxed
}

fn pipe_suffix(endpoint: &Endpoint, own: &Identity) -> &'static str {
    if uses_sandboxed_endpoint(endpoint, own) {
        return "s";
    }
    match own.class {
        IntegrityClass::Elevated => "h",
        _ => "m",
    }
}

fn class_of_label(rid: u32) -> IntegrityClass {
    if rid < RID_MEDIUM {
        IntegrityClass::Sandboxed
    } else if rid < RID_HIGH {
        IntegrityClass::Normal
    } else if rid < RID_SYSTEM {
        IntegrityClass::Elevated
    } else {
        IntegrityClass::System
    }
}

fn pipe_name(endpoint: &Endpoint, own: &Identity) -> String {
    let mut name = format!(
        r"\\.\pipe\tsubame-host-{}-{}-{}",
        own.sid_string,
        own.session,
        pipe_suffix(endpoint, own)
    );
    if let Some(instance) = endpoint.instance() {
        name.push('-');
        name.push_str(instance);
    }
    name
}

pub(super) fn pipe_name_for_current_process(endpoint: &Endpoint) -> Result<String, TransportError> {
    Ok(pipe_name(endpoint, &usable_identity(endpoint)?))
}

/// The security descriptor of the pipe, in SDDL.
///
/// * `O:<user>`: owned by the user, whatever the default owner of the token
///   is (for an elevated administrator it would be the Administrators group).
/// * `D:P(A;;0x12019f;;;<user>)`: a protected DACL with a single entry: the
///   user may read and write. Nobody else is listed, so nobody else gets in:
///   not other users, not AppContainers (they would need an entry of their
///   own), not services.
/// * `S:(ML;;NWNR;;;ME|HI)`: a mandatory label at the host's own class.
///   No-write-up and no-read-up deny lower-integrity processes of the same
///   user both directions.
fn pipe_sddl(own: &Identity) -> String {
    let label = match own.class {
        IntegrityClass::Elevated => "HI",
        _ => "ME",
    };
    format!(
        "O:{sid}D:P(A;;{PIPE_ACCESS_FOR_USER};;;{sid})S:(ML;;NWNR;;;{label})",
        sid = own.sid_string
    )
}

/// The security descriptor of the sandboxed endpoint's pipe, in SDDL.
///
/// * `O:<user>`, and the user's entry, as for the ordinary pipe.
/// * `(A;;0x12008b;;;AC)`: AppContainers may read and write, but not add
///   instances (see [`PIPE_ACCESS_FOR_APP_CONTAINERS`]). An AppContainer
///   process is checked twice, as the user and as an AppContainer, and gets
///   what both checks allow.
/// * `S:(ML;;NWNR;;;LW)`: labelled low, so low-integrity processes of the
///   user get in; processes below low (untrusted integrity) do not.
fn sandboxed_pipe_sddl(own: &Identity) -> String {
    format!(
        "O:{sid}D:P(A;;{PIPE_ACCESS_FOR_USER};;;{sid})\
         (A;;{PIPE_ACCESS_FOR_APP_CONTAINERS};;;AC)S:(ML;;NWNR;;;LW)",
        sid = own.sid_string
    )
}

/// A small, stable number for an AppContainer SID (64-bit FNV-1a). It only
/// groups connections for limits, so collisions would merely make two
/// packages share one.
fn package_number(sid: &[u8]) -> u64 {
    sid.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Adds an entry for `ALL APPLICATION PACKAGES` with `access` to the DACL
/// of the kernel object `handle`, which must have been opened with
/// `READ_CONTROL` and `WRITE_DAC`.
fn grant_to_app_containers(handle: HANDLE, access: u32) -> io::Result<()> {
    let text = wide(ALL_APP_PACKAGES);
    let mut sid: PSID = ptr::null_mut();
    // SAFETY: `text` is NUL-terminated; `sid` is valid for writes.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut sid) } == 0 {
        return Err(last_error());
    }
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut descriptor: *mut c_void = ptr::null_mut();
    let mut merged: *mut ACL = ptr::null_mut();
    // SAFETY: `handle` is a live handle with READ_CONTROL and WRITE_DAC (the
    // caller's promise). `dacl` points into `descriptor`, which is freed
    // only after SetEntriesInAclW has made its own copy in `merged`. `sid`
    // was allocated above and outlives every use of `entry`. Each
    // allocation (`sid`, `descriptor`, `merged`) is freed exactly once.
    let status = unsafe {
        let mut status = GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut dacl,
            ptr::null_mut(),
            &raw mut descriptor,
        );
        if status == ERROR_SUCCESS {
            let entry = EXPLICIT_ACCESS_W {
                grfAccessPermissions: access,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W {
                    pMultipleTrustee: ptr::null_mut(),
                    MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                    ptstrName: sid.cast(),
                },
            };
            status = SetEntriesInAclW(1, &raw const entry, dacl, &raw mut merged);
            LocalFree(descriptor);
        }
        if status == ERROR_SUCCESS {
            status = SetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                merged,
                ptr::null(),
            );
        }
        if !merged.is_null() {
            LocalFree(merged.cast());
        }
        LocalFree(sid);
        status
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    Ok(())
}

/// Lets AppContainer processes open this process for
/// `PROCESS_QUERY_LIMITED_INFORMATION` and its token for `TOKEN_QUERY`, so
/// that a sandboxed client can check who serves the sandboxed endpoint (see
/// [`verify_server`]). They learn what any process of the user can already
/// learn about the host: its user, session, integrity level, groups and
/// privileges, its image name and times. Neither right lets them change
/// anything, act as the host or read its memory. Done once per process.
fn let_app_containers_identify_this_process() -> io::Result<()> {
    static DONE: Mutex<bool> = Mutex::new(false);
    let mut done = DONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *done {
        return Ok(());
    }
    // GetCurrentProcess returns a pseudo handle with every access right to
    // this process, WRITE_DAC included.
    // SAFETY: GetCurrentProcess has no preconditions.
    grant_to_app_containers(
        unsafe { GetCurrentProcess() },
        PROCESS_QUERY_LIMITED_INFORMATION,
    )?;
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo handle is always valid; `token` is a valid place
    // for the result. The user owns its token, which gives WRITE_DAC.
    let ok = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            READ_CONTROL | WRITE_DAC,
            &raw mut token,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    let token = owned(token);
    grant_to_app_containers(token.as_raw_handle(), TOKEN_QUERY)?;
    *done = true;
    Ok(())
}

/// A self-relative security descriptor copied into memory this crate owns.
#[derive(Debug)]
pub(crate) struct SecurityDescriptor(Vec<u64>);

impl SecurityDescriptor {
    pub(crate) fn from_sddl(sddl: &str) -> io::Result<Self> {
        let sddl = wide(sddl);
        let mut descriptor: *mut c_void = ptr::null_mut();
        let mut size = 0u32;
        // SAFETY: `sddl` is NUL-terminated; the two out-parameters are valid
        // for writes.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &raw mut descriptor,
                &raw mut size,
            )
        };
        if ok == 0 || descriptor.is_null() {
            return Err(last_error());
        }
        let mut copy = aligned_buffer(size as usize);
        // SAFETY: on success `descriptor` points to `size` readable bytes
        // allocated with LocalAlloc; they are copied into a buffer at least
        // that large and the original is freed exactly once.
        unsafe {
            ptr::copy_nonoverlapping(
                descriptor.cast::<u8>(),
                copy.as_mut_ptr().cast::<u8>(),
                size as usize,
            );
            LocalFree(descriptor);
        }
        Ok(SecurityDescriptor(copy))
    }

    /// The descriptor, for APIs that read one.
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr().cast_mut().cast()
    }

    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.as_ptr().cast_mut().cast(),
            bInheritHandle: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Listener
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub(super) struct Listener {
    name: Vec<u16>,
    descriptor: SecurityDescriptor,
    own: Identity,
    /// Whether this is the sandboxed endpoint, which admits other clients.
    sandboxed: bool,
    /// The instance waiting for the next client. There is always one, so the
    /// pipe name never becomes free while the host lives.
    pending: Mutex<Option<OwnedHandle>>,
    connect_event: OwnedHandle,
    close_event: Arc<OwnedHandle>,
}

fn create_instance(
    name: &[u16],
    descriptor: &SecurityDescriptor,
    first: bool,
) -> Result<OwnedHandle, u32> {
    let attributes = descriptor.attributes();
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: `name` is NUL-terminated; `attributes` points to a security
    // descriptor that outlives the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            &raw const attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: GetLastError has no preconditions.
        return Err(unsafe { GetLastError() });
    }
    Ok(owned(handle))
}

impl Listener {
    pub(super) fn bind(endpoint: &Endpoint) -> Result<Self, TransportError> {
        let own = usable_identity(endpoint)?;
        let sandboxed = endpoint.is_sandboxed();
        match own.class {
            IntegrityClass::Normal => {}
            IntegrityClass::Elevated if !sandboxed => {}
            _ => {
                return Err(TransportError::Forbidden(if sandboxed {
                    "only an ordinary (medium-integrity) host serves sandboxed processes"
                } else {
                    "a sandboxed process cannot be the engine host"
                }));
            }
        }
        let name = wide(&pipe_name(endpoint, &own));
        let descriptor = SecurityDescriptor::from_sddl(&if sandboxed {
            sandboxed_pipe_sddl(&own)
        } else {
            pipe_sddl(&own)
        })?;
        if sandboxed {
            let_app_containers_identify_this_process()?;
        }

        let mut attempts = 0;
        let first = loop {
            attempts += 1;
            match create_instance(&name, &descriptor, true) {
                Ok(handle) => break handle,
                // The name is taken: by a host of ours, or by somebody else.
                Err(ERROR_ACCESS_DENIED | ERROR_PIPE_BUSY) => {}
                Err(code) => return Err(io::Error::from_raw_os_error(code as i32).into()),
            }
            // Find out which, with the same checks a frontend applies.
            match Connection::connect(endpoint, Duration::from_millis(500)) {
                Ok(_) => return Err(TransportError::AlreadyRunning),
                Err(TransportError::Untrusted(why)) => return Err(TransportError::Untrusted(why)),
                // It went away in between: try once more.
                Err(TransportError::NotRunning) if attempts < 3 => continue,
                Err(_) => {
                    return Err(TransportError::Untrusted(
                        "a pipe with the host's name exists but could not be verified",
                    ));
                }
            }
        };

        Ok(Listener {
            name,
            descriptor,
            own,
            sandboxed,
            pending: Mutex::new(Some(first)),
            connect_event: new_event()?,
            close_event: Arc::new(new_event()?),
        })
    }

    pub(super) fn accept(&self) -> Result<Connection, TransportError> {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            // The listener holds an instance at all times, from `bind` on:
            // that is what keeps the name from becoming free for somebody
            // else to take. Every path below puts one back.
            let Some(instance) = pending.take() else {
                return Err(io::Error::other("the listener has lost its pipe instance").into());
            };
            let connected = match self.wait_for_client(&instance) {
                Ok(connected) => connected,
                Err(e) => {
                    *pending = Some(instance);
                    return Err(e);
                }
            };
            // The next instance is created before this one is handed out or
            // dropped. A further instance of an existing pipe can only be
            // created by a process the pipe's descriptor allows, so creating
            // it while holding one never lands on somebody else's pipe.
            match create_instance(&self.name, &self.descriptor, false) {
                Ok(next) => {
                    *pending = Some(next);
                    if connected {
                        let rule = ClientRule {
                            host: self.own.clone(),
                            sandboxed: self.sandboxed,
                        };
                        return Ok(Connection::new(instance, Some(rule))?);
                    }
                    // The client connected and left before we looked: this
                    // instance is spent.
                    drop(instance);
                }
                Err(code) => {
                    // Out of resources, most likely. Giving the instance
                    // away now would leave the listener without one, so the
                    // client is turned away and the instance kept.
                    // SAFETY: `instance` is a live server pipe handle.
                    unsafe { DisconnectNamedPipe(instance.as_raw_handle()) };
                    *pending = Some(instance);
                    return Err(io::Error::from_raw_os_error(code as i32).into());
                }
            }
        }
    }

    /// Waits until a client connects to `instance`. `Ok(false)` means the
    /// instance is unusable and should be replaced.
    fn wait_for_client(&self, instance: &OwnedHandle) -> Result<bool, TransportError> {
        let handle = instance.as_raw_handle();
        let mut overlapped = OVERLAPPED {
            hEvent: self.connect_event.as_raw_handle(),
            ..Default::default()
        };
        // SAFETY: `handle` is a pipe instance opened for overlapped I/O and
        // `overlapped` stays alive until the operation has completed: every
        // path below waits for completion before returning.
        let connected = unsafe { ConnectNamedPipe(handle, &raw mut overlapped) };
        if connected != 0 {
            return Ok(true);
        }
        // SAFETY: GetLastError has no preconditions.
        match unsafe { GetLastError() } {
            ERROR_PIPE_CONNECTED => return Ok(true),
            ERROR_NO_DATA => return Ok(false),
            ERROR_IO_PENDING => {}
            code => return Err(io::Error::from_raw_os_error(code as i32).into()),
        }
        let events = [
            self.connect_event.as_raw_handle(),
            self.close_event.as_raw_handle(),
        ];
        // SAFETY: `events` holds two valid event handles and outlives the
        // call.
        let wait = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, INFINITE) };
        let closing = wait != WAIT_OBJECT_0;
        if closing {
            // SAFETY: cancels the operation started above on this handle;
            // `overlapped` is still alive.
            unsafe { CancelIoEx(handle, &raw const overlapped) };
        }
        let mut transferred = 0u32;
        // SAFETY: waits for the operation started above to finish (bWait),
        // after which the system no longer references `overlapped`.
        let ok =
            unsafe { GetOverlappedResult(handle, &raw const overlapped, &raw mut transferred, 1) };
        if closing {
            return Err(TransportError::Closed);
        }
        if ok == 0 {
            // SAFETY: GetLastError has no preconditions.
            return match unsafe { GetLastError() } {
                ERROR_PIPE_CONNECTED => Ok(true),
                ERROR_NO_DATA | ERROR_BROKEN_PIPE => Ok(false),
                code => Err(io::Error::from_raw_os_error(code as i32).into()),
            };
        }
        Ok(true)
    }

    pub(super) fn closer(&self) -> ListenerCloser {
        ListenerCloser {
            close_event: Arc::clone(&self.close_event),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ListenerCloser {
    close_event: Arc<OwnedHandle>,
}

impl ListenerCloser {
    pub(super) fn close(&self) {
        // SAFETY: the handle is a live event owned by this object.
        unsafe { SetEvent(self.close_event.as_raw_handle()) };
    }
}

// ---------------------------------------------------------------------------
// A pipe for one worker process
// ---------------------------------------------------------------------------

/// Creates a pipe between this process and one worker it is about to
/// start, and returns its two ends: the host's, and the worker's, which is
/// inheritable. Both are opened for overlapped I/O.
///
/// It is a named pipe (anonymous ones cannot do overlapped I/O) under the
/// rules of the host's public pipe: the same security descriptor, no remote
/// clients. On top of that it has a single instance, which this function
/// connects to itself before returning: a pipe that is returned has no
/// other process at either end and takes no other client. The call fails if
/// somebody else created a pipe under the same name first
/// (`FILE_FLAG_FIRST_PIPE_INSTANCE`) or connected to this one first. The
/// worker does not open anything: it inherits its end.
pub(crate) fn private_pipe_pair() -> io::Result<(OwnedHandle, OwnedHandle)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let own = own_identity()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    // SAFETY: GetCurrentProcessId has no preconditions.
    let pid = unsafe { GetCurrentProcessId() };
    let name = wide(&format!(
        r"\\.\pipe\tsubame-worker-{}-{pid}-{}-{stamp:x}",
        own.sid_string,
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let descriptor = SecurityDescriptor::from_sddl(&pipe_sddl(&own))?;
    let attributes = descriptor.attributes();
    // SAFETY: `name` is NUL-terminated; `attributes` points to a security
    // descriptor that outlives the call.
    let server = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            &raw const attributes,
        )
    };
    if server == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    let server = owned(server);

    let inheritable = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: `name` is NUL-terminated; `inheritable` is a valid structure
    // that outlives the call. SECURITY_IDENTIFICATION, as for the public
    // pipe: the other end may learn who this is, not act as it.
    let client = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            &raw const inheritable,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            ptr::null_mut(),
        )
    };
    if client == INVALID_HANDLE_VALUE {
        return Err(last_error());
    }
    let client = owned(client);

    // The client is already there, which is what this call must report.
    let event = new_event()?;
    let mut overlapped = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..Default::default()
    };
    // SAFETY: `server` is a live pipe instance opened for overlapped I/O;
    // `overlapped` and its event outlive the call, which completes at once
    // because a client is connected.
    let connected = unsafe { ConnectNamedPipe(server.as_raw_handle(), &raw mut overlapped) };
    // SAFETY: GetLastError has no preconditions.
    if connected == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
        return Err(last_error());
    }
    Ok((server, client))
}

// ---------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------

/// Whom the host's end of a connection admits.
#[derive(Debug)]
struct ClientRule {
    /// The host: a client must be its user, in its session.
    host: Identity,
    /// `false`: the client must also be of the host's integrity class.
    /// `true` (the sandboxed endpoint): it must be sandboxed without a
    /// restricted token, or ordinary.
    sandboxed: bool,
}

#[derive(Debug)]
pub(super) struct Connection {
    handle: OwnedHandle,
    read_event: OwnedHandle,
    write_event: OwnedHandle,
    shutdown_event: OwnedHandle,
    read_lock: Mutex<()>,
    write_lock: Mutex<()>,
    closed: AtomicBool,
    /// `Some` on the host's side: whom the client must be.
    expected_client: Option<ClientRule>,
    /// Whether the peer has passed the checks. Always true on a frontend's
    /// connection, which is checked before it is returned.
    verified: AtomicBool,
    peer_pid: AtomicU32,
    /// The client's AppContainer package, once it has been identified.
    peer_package: OnceLock<u64>,
}

enum Operation<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

impl Connection {
    fn new(handle: OwnedHandle, expected_client: Option<ClientRule>) -> io::Result<Self> {
        Ok(Connection {
            handle,
            read_event: new_event()?,
            write_event: new_event()?,
            shutdown_event: new_event()?,
            read_lock: Mutex::new(()),
            write_lock: Mutex::new(()),
            closed: AtomicBool::new(false),
            verified: AtomicBool::new(expected_client.is_none()),
            expected_client,
            peer_pid: AtomicU32::new(0),
            peer_package: OnceLock::new(),
        })
    }

    /// One end of a pipe made for a worker process.
    pub(super) fn private(handle: OwnedHandle) -> io::Result<Self> {
        Connection::new(handle, None)
    }

    pub(super) fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<Self, TransportError> {
        let own = usable_identity(endpoint)?;
        let sandboxed = uses_sandboxed_endpoint(endpoint, &own);
        let name = wide(&pipe_name(endpoint, &own));
        let deadline = Instant::now() + timeout;
        let handle = loop {
            // SAFETY: `name` is NUL-terminated; null security attributes and
            // a null template are documented as valid. SECURITY_IDENTIFICATION
            // lets the server identify this process but not act as it.
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    CLIENT_ACCESS,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                break owned(handle);
            }
            // SAFETY: GetLastError has no preconditions.
            match unsafe { GetLastError() } {
                ERROR_FILE_NOT_FOUND => return Err(TransportError::NotRunning),
                // Every instance is busy for a moment; the host creates a new
                // one as soon as it has accepted the client before us.
                ERROR_PIPE_BUSY => {
                    if Instant::now() >= deadline {
                        return Err(TransportError::TimedOut);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                ERROR_ACCESS_DENIED => {
                    return Err(TransportError::Untrusted(
                        "a pipe with the host's name exists but does not admit this user",
                    ));
                }
                code => return Err(io::Error::from_raw_os_error(code as i32).into()),
            }
        };
        verify_server(&handle, &own, sandboxed)?;
        let connection = Connection::new(handle, None)?;
        let mut pid = 0u32;
        // SAFETY: the handle is a live pipe handle; `pid` is valid for
        // writes.
        if unsafe { GetNamedPipeServerProcessId(connection.handle.as_raw_handle(), &raw mut pid) }
            != 0
        {
            connection.peer_pid.store(pid, Ordering::Relaxed);
        }
        Ok(connection)
    }

    /// Runs one overlapped read or write to completion, to the deadline, or
    /// until shutdown. `Ok(0)` from a read means end of stream.
    fn transfer(
        &self,
        operation: Operation<'_>,
        event: &OwnedHandle,
        timeout: Option<Duration>,
    ) -> io::Result<usize> {
        let handle = self.handle.as_raw_handle();
        let is_read = matches!(operation, Operation::Read(_));
        let mut overlapped = OVERLAPPED {
            hEvent: event.as_raw_handle(),
            ..Default::default()
        };
        // SAFETY (both calls): `handle` is a pipe handle opened for
        // overlapped I/O. The buffer and `overlapped` are borrowed for the
        // whole function, and every path below waits for the operation to
        // complete (GetOverlappedResult with bWait) before returning, so the
        // system never touches them after they are gone. The lengths passed
        // do not exceed the buffers.
        let started = match operation {
            Operation::Read(buf) => unsafe {
                let len = buf.len().min(u32::MAX as usize) as u32;
                ReadFile(
                    handle,
                    buf.as_mut_ptr(),
                    len,
                    ptr::null_mut(),
                    &raw mut overlapped,
                )
            },
            Operation::Write(buf) => unsafe {
                let len = buf.len().min(u32::MAX as usize) as u32;
                WriteFile(
                    handle,
                    buf.as_ptr(),
                    len,
                    ptr::null_mut(),
                    &raw mut overlapped,
                )
            },
        };
        let mut interrupted_by = None;
        if started == 0 {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { GetLastError() };
            if code != ERROR_IO_PENDING {
                return end_of_stream_or_error(code, is_read);
            }
            let events = [event.as_raw_handle(), self.shutdown_event.as_raw_handle()];
            let millis = match timeout {
                Some(timeout) => clamp_timeout(timeout).as_millis() as u32,
                None => INFINITE,
            };
            // SAFETY: `events` holds two valid event handles and outlives
            // the call.
            let wait = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, millis) };
            if wait != WAIT_OBJECT_0 {
                interrupted_by = Some(wait);
                // SAFETY: cancels the operation started above; `overlapped`
                // is still alive.
                unsafe { CancelIoEx(handle, &raw const overlapped) };
            }
        }
        let mut transferred = 0u32;
        // SAFETY: see above; this is the wait for completion.
        let ok =
            unsafe { GetOverlappedResult(handle, &raw const overlapped, &raw mut transferred, 1) };
        if ok != 0 {
            // Completed, possibly just before the cancellation took effect:
            // the bytes were transferred and must be reported.
            return Ok(transferred as usize);
        }
        // SAFETY: GetLastError has no preconditions.
        let code = unsafe { GetLastError() };
        if code == ERROR_OPERATION_ABORTED {
            return match interrupted_by {
                // Index 1 of the wait: the shutdown event.
                Some(wait) if wait == WAIT_OBJECT_0 + 1 => {
                    if is_read {
                        Ok(0)
                    } else {
                        Err(io::ErrorKind::NotConnected.into())
                    }
                }
                _ => Err(io::ErrorKind::TimedOut.into()),
            };
        }
        end_of_stream_or_error(code, is_read)
    }

    pub(super) fn read(&self, buf: &mut [u8], timeout: Option<Duration>) -> io::Result<usize> {
        if self.closed.load(Ordering::SeqCst) || buf.is_empty() {
            return Ok(0);
        }
        let _guard = self
            .read_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let n = self.transfer(Operation::Read(buf), &self.read_event, timeout)?;
        if n > 0
            && !self.verified.load(Ordering::SeqCst)
            && let Some(expected) = &self.expected_client
        {
            // The client's token can be read now that it has sent something.
            // Nothing it sent is handed to the caller before it has passed.
            match verify_client(&self.handle, expected) {
                Ok(package) => {
                    if let Some(package) = package {
                        let _ = self.peer_package.set(package);
                    }
                }
                Err(why) => {
                    self.shutdown();
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
                }
            }
            let mut pid = 0u32;
            // SAFETY: the handle is a live pipe handle; `pid` is valid for
            // writes.
            if unsafe { GetNamedPipeClientProcessId(self.handle.as_raw_handle(), &raw mut pid) }
                != 0
            {
                self.peer_pid.store(pid, Ordering::Relaxed);
            }
            self.verified.store(true, Ordering::SeqCst);
        }
        Ok(n)
    }

    /// Reads what has already arrived, without waiting. See
    /// `Connection::try_read` in the parent module.
    pub(super) fn try_read(&self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(Some(0));
        }
        if buf.is_empty() {
            return Ok(None);
        }
        let mut available = 0u32;
        // SAFETY: the handle is a live pipe handle opened with read access.
        // A null buffer of size zero asks only for the number of bytes
        // waiting, which is written to `available`; the unused
        // out-parameters are null as documented. The call does not wait.
        let ok = unsafe {
            PeekNamedPipe(
                self.handle.as_raw_handle(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &raw mut available,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { GetLastError() };
            // A pipe whose other end is gone, with nothing left to read.
            return end_of_stream_or_error(code, true).map(Some);
        }
        if available == 0 {
            return Ok(None);
        }
        // The bytes are there, so the ordinary read completes at once; going
        // through it keeps the rule that nothing a client sent is handed out
        // before the client has been identified. The timeout only matters
        // if another thread took the bytes in between, which the contract
        // of `Connection` rules out (one reader).
        match self.read(buf, Some(Duration::from_millis(1))) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) fn write_all(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        if !self.verified.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "nothing is written to a client that has not been identified",
            ));
        }
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let deadline = Instant::now() + timeout;
        let mut written = 0;
        while written < bytes.len() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if written > 0 && remaining.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let n = self.transfer(
                Operation::Write(&bytes[written..]),
                &self.write_event,
                Some(remaining),
            )?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            written += n;
        }
        Ok(())
    }

    pub(super) fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        // SAFETY: the handle is a live event owned by this object. Once set
        // it stays set, so current and future waits return at once.
        unsafe { SetEvent(self.shutdown_event.as_raw_handle()) };
        if self.expected_client.is_some() {
            // The host's end: tell the client now rather than when the last
            // reference to this connection is dropped.
            // SAFETY: the handle is a live server pipe instance.
            unsafe { DisconnectNamedPipe(self.handle.as_raw_handle()) };
        }
    }

    pub(super) fn peer(&self) -> PeerInfo {
        PeerInfo {
            pid: match self.peer_pid.load(Ordering::Relaxed) {
                0 => None,
                pid => Some(pid),
            },
            package: self.peer_package.get().copied(),
            through_service: false,
        }
    }
}

fn end_of_stream_or_error(code: u32, is_read: bool) -> io::Result<usize> {
    match code {
        ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA | ERROR_HANDLE_EOF => {
            if is_read {
                Ok(0)
            } else {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

/// The host's check of a client, read from the client's own token: same
/// user, same session, and the same integrity class or, at the sandboxed
/// endpoint, a sandboxed process without a restricted token (or an ordinary
/// one). Returns the client's AppContainer package, if it has one.
fn verify_client(pipe: &OwnedHandle, rule: &ClientRule) -> Result<Option<u64>, &'static str> {
    // SAFETY: `pipe` is a live server pipe instance with a connected client.
    if unsafe { ImpersonateNamedPipeClient(pipe.as_raw_handle()) } == 0 {
        return Err("the client could not be identified");
    }
    let token = Token::of_impersonating_thread();
    // SAFETY: RevertToSelf has no preconditions.
    if unsafe { RevertToSelf() } == 0 {
        // This thread would keep acting with the client's identity. There is
        // no safe way to continue.
        std::process::abort();
    }
    let Ok(token) = token else {
        return Err("the client's token could not be read");
    };
    let Ok(client) = token.identity() else {
        return Err("the client's token could not be read");
    };
    let expected = &rule.host;
    if client.sid != expected.sid {
        return Err("the client runs as a different user");
    }
    if client.session != expected.session {
        return Err("the client belongs to a different session");
    }
    if !rule.sandboxed {
        if client.class != expected.class {
            return Err("the client has a different integrity class");
        }
        return Ok(None);
    }
    match client.class {
        IntegrityClass::Sandboxed if client.restricted => Err("the client has a restricted token"),
        IntegrityClass::Sandboxed | IntegrityClass::Normal => {
            if !client.app_container {
                return Ok(None);
            }
            match token.app_container_sid() {
                Ok(Some(sid)) => Ok(Some(package_number(&sid))),
                _ => Err("the client's AppContainer could not be read"),
            }
        }
        _ => Err("the client is neither sandboxed nor an ordinary process"),
    }
}

/// A frontend's check of the pipe it has just opened, before it sends
/// anything. `sandboxed` says that it is the sandboxed endpoint, whose pipe
/// is labelled low and served by an ordinary process; any other pipe is
/// labelled and served in this process's own class.
fn verify_server(
    pipe: &OwnedHandle,
    own: &Identity,
    sandboxed: bool,
) -> Result<(), TransportError> {
    let (label_class, server_class) = if sandboxed {
        (IntegrityClass::Sandboxed, IntegrityClass::Normal)
    } else {
        (own.class, own.class)
    };
    let handle = pipe.as_raw_handle();
    let mut session = 0u32;
    // SAFETY: `handle` is a live pipe handle; `session` is valid for writes.
    if unsafe { GetNamedPipeServerSessionId(handle, &raw mut session) } == 0 {
        return Err(TransportError::Untrusted(
            "the pipe's server session could not be read",
        ));
    }
    if session != own.session {
        return Err(TransportError::Untrusted(
            "the pipe is served from a different session",
        ));
    }

    let mut owner: PSID = ptr::null_mut();
    let mut sacl: *mut ACL = ptr::null_mut();
    let mut descriptor: *mut c_void = ptr::null_mut();
    // SAFETY: `handle` is a live handle opened with READ_CONTROL (part of
    // FILE_GENERIC_READ); the out-parameters are valid for writes; unused
    // ones are null as documented.
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut sacl,
            &raw mut descriptor,
        )
    };
    if status != ERROR_SUCCESS || descriptor.is_null() {
        return Err(TransportError::Untrusted(
            "the pipe's security descriptor could not be read",
        ));
    }
    // `owner` and `sacl` point into `descriptor`, which is freed below after
    // everything needed has been copied out.
    let owner_sid = copy_sid(owner);
    let label = label_rid(sacl);
    // SAFETY: `descriptor` was allocated by GetSecurityInfo with LocalAlloc
    // and is freed exactly once; nothing points into it afterwards.
    unsafe { LocalFree(descriptor) };

    let Ok(owner_sid) = owner_sid else {
        return Err(TransportError::Untrusted("the pipe has no valid owner"));
    };
    if owner_sid != own.sid {
        return Err(TransportError::Untrusted(
            "the pipe belongs to another user",
        ));
    }
    let Ok(label) = label else {
        return Err(TransportError::Untrusted(
            "the pipe's integrity label could not be read",
        ));
    };
    // A host always labels its pipe. One without a label was created by
    // something else.
    let Some(label) = label else {
        return Err(TransportError::Untrusted(
            "the pipe carries no integrity label",
        ));
    };
    // A process cannot label an object above its own integrity level, so a
    // label in this process's class means the pipe's creator ran at this
    // process's level or above. A label below it means a less trusted process
    // created the pipe (a squatter); a label above it means a host this
    // process must not use. The sandboxed endpoint is labelled low on
    // purpose, so its label proves little: there the check of the server
    // process below is what counts.
    if class_of_label(label) != label_class {
        return Err(TransportError::Untrusted(
            "the pipe's integrity label is not the one this endpoint has",
        ));
    }

    // The descriptor says what the pipe's creator could claim. The token of
    // the process that Windows names as this instance's server says what
    // that process is, which also covers what a label cannot express: a
    // process that runs at this integrity level with a restricted token. It
    // must be readable and must show the user, the session and the class
    // that a host at this endpoint has. A second line on top of the
    // descriptor, not a proof.
    let mut pid = 0u32;
    // SAFETY: `handle` is a live pipe handle; `pid` is valid for writes.
    if unsafe { GetNamedPipeServerProcessId(handle, &raw mut pid) } == 0 {
        return Err(TransportError::Untrusted(
            "the pipe's server process could not be identified",
        ));
    }
    let Ok(server) = Token::of_process(pid).and_then(|token| token.identity()) else {
        return Err(TransportError::Untrusted(
            "the pipe's server process could not be examined",
        ));
    };
    if server.sid != own.sid {
        return Err(TransportError::Untrusted(
            "the pipe is served by a process of another user",
        ));
    }
    if server.session != own.session {
        return Err(TransportError::Untrusted(
            "the pipe is served by a process of a different session",
        ));
    }
    if server.class != server_class {
        return Err(TransportError::Untrusted(
            "the pipe is served by a process of a different integrity class",
        ));
    }
    Ok(())
}

/// The integrity level in a SACL returned by `GetSecurityInfo`, if it holds
/// a label.
fn label_rid(sacl: *mut ACL) -> io::Result<Option<u32>> {
    if sacl.is_null() {
        return Ok(None);
    }
    // SAFETY: `sacl` points to an ACL inside a live security descriptor
    // returned by the system. GetAce validates the index and returns a
    // pointer to an ACE inside that ACL; every ACE starts with an
    // ACE_HEADER, and one of type SYSTEM_MANDATORY_LABEL_ACE_TYPE has the
    // layout of SYSTEM_MANDATORY_LABEL_ACE with a SID at `SidStart`.
    unsafe {
        let count = (*sacl).AceCount;
        for index in 0..u32::from(count) {
            let mut ace: *mut c_void = ptr::null_mut();
            if GetAce(sacl, index, &raw mut ace) == 0 || ace.is_null() {
                return Err(last_error());
            }
            if (*ace.cast::<ACE_HEADER>()).AceType != ACE_TYPE_MANDATORY_LABEL {
                continue;
            }
            let label = ace.cast::<SYSTEM_MANDATORY_LABEL_ACE>();
            let sid: PSID = (&raw mut (*label).SidStart).cast();
            return last_sub_authority(sid).map(Some);
        }
    }
    Ok(None)
}

// ---------------------------------------------------------------------------
// Starting the host
// ---------------------------------------------------------------------------

/// Appends `arg` to a command line, quoted the way the C runtime and
/// `CommandLineToArgvW` take apart again: quotes only where needed, `2n`
/// backslashes before a closing quote, `2n + 1` before a literal one.
fn append_argument(arg: &[u16], line: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let plain = !arg.is_empty()
        && !arg
            .iter()
            .any(|&unit| unit == b' ' as u16 || unit == b'\t' as u16 || unit == QUOTE);
    if plain {
        line.extend_from_slice(arg);
        return;
    }
    line.push(QUOTE);
    let mut backslashes = 0;
    for &unit in arg {
        if unit == BACKSLASH {
            backslashes += 1;
        } else {
            if unit == QUOTE {
                // The backslashes before it are already there once; once
                // more, plus one for the quote itself.
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    // Backslashes at the end would otherwise escape the closing quote.
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

pub(crate) fn command_line(program: &Path, args: &[OsString]) -> io::Result<Vec<u16>> {
    let mut line = Vec::new();
    for (index, arg) in std::iter::once(program.as_os_str())
        .chain(args.iter().map(OsString::as_os_str))
        .enumerate()
    {
        let units: Vec<u16> = arg.encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an argument contains a NUL character",
            ));
        }
        if index > 0 {
            line.push(b' ' as u16);
        }
        append_argument(&units, &mut line);
    }
    line.push(0);
    Ok(line)
}

/// What this process's job object does with the processes it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Breakaway {
    /// This process is in no job.
    NoJob,
    /// They leave the job on their own (`JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK`).
    Silent,
    /// They leave it if they are created with `CREATE_BREAKAWAY_FROM_JOB`
    /// (`JOB_OBJECT_LIMIT_BREAKAWAY_OK`).
    OnRequest,
    /// They stay in it, and end whenever the job is ended; also when the
    /// job cannot be asked.
    Refused,
}

impl Breakaway {
    /// What a job with these limit flags does.
    pub(super) fn of_flags(flags: u32) -> Breakaway {
        if flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK != 0 {
            Breakaway::Silent
        } else if flags & JOB_OBJECT_LIMIT_BREAKAWAY_OK != 0 {
            Breakaway::OnRequest
        } else {
            Breakaway::Refused
        }
    }
}

/// What this process's immediate job, if any, does with the processes it
/// starts. Only the immediate job counts: Windows lets a process break
/// away only if that one allows it, and then from every job above it up to
/// the first that does not (see Microsoft's "Nested Jobs").
pub(super) fn breakaway() -> Breakaway {
    let mut in_job = 0;
    // SAFETY: the pseudo handle of this process; a null job handle means
    // "any job"; the flag is a local.
    if unsafe { IsProcessInJob(GetCurrentProcess(), ptr::null_mut(), &raw mut in_job) } == 0 {
        return Breakaway::Refused;
    }
    if in_job == 0 {
        return Breakaway::NoJob;
    }
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: a null handle asks about this process's immediate job; the
    // buffer is a local of the size passed.
    let asked = unsafe {
        QueryInformationJobObject(
            ptr::null_mut(),
            JobObjectExtendedLimitInformation,
            (&raw mut info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ptr::null_mut(),
        )
    };
    if asked == 0 {
        return Breakaway::Refused;
    }
    Breakaway::of_flags(info.BasicLimitInformation.LimitFlags)
}

/// Starts `program` without letting it inherit anything from this process
/// but the environment, and out of this process's job object where the job
/// lets it go. Returns the new process's id. See `spawn_host` in the
/// parent module.
pub(super) fn spawn_detached(program: &Path, args: &[OsString]) -> io::Result<u32> {
    let mut line = command_line(program, args)?;
    let application: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let directory: Option<Vec<u16>> = program
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.as_os_str().encode_wide().chain([0]).collect());
    let startup = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // A job that is ended with the application must not take the program
    // (the host every application shares) with it. Asked for only where the
    // job allows it: elsewhere the flag makes the call fail.
    let mut flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    if breakaway() == Breakaway::OnRequest {
        flags |= CREATE_BREAKAWAY_FROM_JOB;
    }
    // SAFETY: every string is NUL-terminated (and, as `command_line` has
    // checked, has no NUL inside) and outlives the call; the command line
    // is a mutable buffer as the API requires; `startup` and `info` are
    // valid for the call. bInheritHandles is FALSE: the new process gets
    // none of this process's handles. The program is named by its full path
    // in lpApplicationName, so nothing is searched for.
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            flags,
            ptr::null(),
            directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
            &raw const startup,
            &raw mut info,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    // Nothing is done with the process afterwards: close both handles.
    drop(owned(info.hThread));
    drop(owned(info.hProcess));
    Ok(info.dwProcessId)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(arg: &str) -> String {
        let mut line = Vec::new();
        append_argument(&arg.encode_utf16().collect::<Vec<u16>>(), &mut line);
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn a_job_lets_its_children_go_only_as_its_flags_say() {
        assert_eq!(Breakaway::of_flags(0), Breakaway::Refused);
        assert_eq!(
            Breakaway::of_flags(
                windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            ),
            Breakaway::Refused
        );
        assert_eq!(
            Breakaway::of_flags(
                JOB_OBJECT_LIMIT_BREAKAWAY_OK
                    | windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            ),
            Breakaway::OnRequest
        );
        assert_eq!(
            Breakaway::of_flags(JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK),
            Breakaway::Silent
        );
        assert_eq!(
            Breakaway::of_flags(
                JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_BREAKAWAY_OK
            ),
            Breakaway::Silent
        );
    }

    #[test]
    fn arguments_are_quoted_for_the_c_runtime() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(r"C:\dir\file.dic"), r"C:\dir\file.dic");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("two words"), "\"two words\"");
        assert_eq!(quoted(r"C:\my dir\"), r#""C:\my dir\\""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r#"a\"b c"#), r#""a\\\"b c""#);

        let line = command_line(
            Path::new(r"C:\Program Files\tsubame\tsubame-host.exe"),
            &["--instance".into(), "dev".into()],
        )
        .unwrap();
        assert_eq!(
            String::from_utf16(&line[..line.len() - 1]).unwrap(),
            r#""C:\Program Files\tsubame\tsubame-host.exe" --instance dev"#
        );
        assert!(command_line(Path::new("x"), &["a\0b".into()]).is_err());
    }

    fn identity(class: IntegrityClass) -> Identity {
        Identity {
            sid: vec![1, 2, 3],
            sid_string: "S-1-5-21-1-2-3-1001".to_string(),
            session: 2,
            class,
            app_container: false,
            restricted: false,
        }
    }

    #[test]
    fn pipe_names_separate_users_sessions_classes_and_instances() {
        let normal = identity(IntegrityClass::Normal);
        let endpoint = Endpoint::new();
        assert_eq!(
            pipe_name(&endpoint, &normal),
            r"\\.\pipe\tsubame-host-S-1-5-21-1-2-3-1001-2-m"
        );
        assert_eq!(
            pipe_name(&endpoint, &identity(IntegrityClass::Elevated)),
            r"\\.\pipe\tsubame-host-S-1-5-21-1-2-3-1001-2-h"
        );
        let dev = endpoint.clone().with_instance("dev").unwrap();
        assert_eq!(
            pipe_name(&dev, &normal),
            r"\\.\pipe\tsubame-host-S-1-5-21-1-2-3-1001-2-m-dev"
        );

        // The sandboxed endpoint: asked for by an ordinary process (a host,
        // a test), or the only one a sandboxed process ever uses.
        let sandboxed = identity(IntegrityClass::Sandboxed);
        for (endpoint, own) in [
            (endpoint.clone().sandboxed(), &normal),
            (endpoint.clone(), &sandboxed),
            (endpoint.sandboxed(), &sandboxed),
        ] {
            assert_eq!(
                pipe_name(&endpoint, own),
                r"\\.\pipe\tsubame-host-S-1-5-21-1-2-3-1001-2-s"
            );
        }
        assert_eq!(
            pipe_name(&dev.sandboxed(), &normal),
            r"\\.\pipe\tsubame-host-S-1-5-21-1-2-3-1001-2-s-dev"
        );
    }

    #[test]
    fn the_descriptor_names_only_the_user_and_labels_the_pipe() {
        assert_eq!(
            pipe_sddl(&identity(IntegrityClass::Normal)),
            "O:S-1-5-21-1-2-3-1001D:P(A;;0x12019f;;;S-1-5-21-1-2-3-1001)S:(ML;;NWNR;;;ME)"
        );
        assert!(pipe_sddl(&identity(IntegrityClass::Elevated)).ends_with("S:(ML;;NWNR;;;HI)"));
        // The sandboxed endpoint adds AppContainers, without the right to
        // add instances, and is labelled low.
        assert_eq!(
            sandboxed_pipe_sddl(&identity(IntegrityClass::Normal)),
            "O:S-1-5-21-1-2-3-1001D:P(A;;0x12019f;;;S-1-5-21-1-2-3-1001)\
             (A;;0x12008b;;;AC)S:(ML;;NWNR;;;LW)"
        );
        assert_eq!(
            u32::from_str_radix(PIPE_ACCESS_FOR_APP_CONTAINERS.trim_start_matches("0x"), 16)
                .unwrap(),
            CLIENT_ACCESS
        );
        assert_eq!(CLIENT_ACCESS & 0x4, 0, "FILE_CREATE_PIPE_INSTANCE");
    }

    #[test]
    fn who_may_use_which_endpoint() {
        let forbidden =
            |endpoint: &Endpoint, own: Identity| usable_identity_of(endpoint, own).is_err();
        let ordinary = Endpoint::new();
        let sandboxed = Endpoint::new().sandboxed();
        assert!(!forbidden(&ordinary, identity(IntegrityClass::Normal)));
        assert!(!forbidden(&sandboxed, identity(IntegrityClass::Normal)));
        assert!(!forbidden(&ordinary, identity(IntegrityClass::Elevated)));
        assert!(forbidden(&sandboxed, identity(IntegrityClass::Elevated)));
        assert!(!forbidden(&ordinary, identity(IntegrityClass::Sandboxed)));
        assert!(forbidden(&ordinary, identity(IntegrityClass::System)));
        let restricted = Identity {
            restricted: true,
            ..identity(IntegrityClass::Sandboxed)
        };
        assert!(forbidden(&ordinary, restricted));
    }

    #[test]
    fn package_numbers_are_stable_and_distinct() {
        assert_eq!(package_number(&[]), 0xcbf2_9ce4_8422_2325);
        assert_eq!(package_number(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(package_number(&[1, 2, 3]), package_number(&[1, 2, 4]));
    }

    #[test]
    fn labels_map_to_classes() {
        assert_eq!(class_of_label(0x0000), IntegrityClass::Sandboxed);
        assert_eq!(class_of_label(0x1000), IntegrityClass::Sandboxed);
        assert_eq!(class_of_label(0x2000), IntegrityClass::Normal);
        assert_eq!(class_of_label(0x2100), IntegrityClass::Normal);
        assert_eq!(class_of_label(0x3000), IntegrityClass::Elevated);
        assert_eq!(class_of_label(0x4000), IntegrityClass::System);
        assert!(is_service_account("S-1-5-18"));
        assert!(!is_service_account("S-1-5-21-1-2-3-1001"));
    }

    #[test]
    fn this_process_has_a_usable_identity() {
        let own = own_identity().unwrap();
        assert!(own.sid_string.starts_with("S-1-"));
        assert_eq!(sid_to_string(&own.sid).unwrap(), own.sid_string);
        // Test runners are ordinary or elevated processes, never sandboxed.
        assert!(matches!(
            own.class,
            IntegrityClass::Normal | IntegrityClass::Elevated
        ));
        // The descriptor built for this process is accepted by the system.
        SecurityDescriptor::from_sddl(&pipe_sddl(&own)).unwrap();
    }
}
