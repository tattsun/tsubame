//! Workers on Windows.
//!
//! Here the host takes the rights away, before the worker runs its first
//! instruction; a process cannot shed its own token's rights afterwards.
//! [`Worker::spawn`] does, in this order:
//!
//! 1. **An AppContainer of its own, with no capabilities, less privileged
//!    than most.** The worker is created with
//!    `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, which makes Windows give
//!    it a *low-box* token: low integrity (nothing can be written that is not
//!    explicitly labelled low; other processes of the user cannot be read or
//!    written), almost no privileges, and a package SID. Every access check
//!    of such a token must pass twice, once as the user and once as the
//!    package; so only what is explicitly shared with AppContainers can be
//!    opened, and nothing that is the user's own (the profile, tsubame's
//!    data, the host's ordinary pipe and process, files that every *user*
//!    may read). It is also a *less privileged* AppContainer
//!    (`PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY`): what is
//!    shared with *all application packages* does not count for it, only
//!    what is shared with *all restricted application packages* or with its
//!    own SID, which nothing is. That keeps out of its reach, among others,
//!    the host's endpoint for sandboxed applications, which admits every
//!    ordinary AppContainer. Without capabilities, Windows does not even
//!    start its sockets library for such an AppContainer (`WSAStartup`
//!    fails), so it makes no sockets. That is how Windows behaves, not
//!    something it documents; behind it is network isolation, which is all
//!    that would stop the connections of an ordinary AppContainer.
//!
//!    Windows starts a process in an AppContainer only if the
//!    AppContainer's profile is registered for the user. So the host
//!    registers one for each start of a worker ([`Profile`]: named
//!    `tsubame.inference.<host's process id>.<count>`, the SID derived from
//!    the name), creates the worker suspended, and deletes the profile again
//!    before the worker runs its first instruction. The token keeps the SID;
//!    the folder and the registry key a profile comes with are gone, so the
//!    worker has no place of its own to write to. Nothing stays registered;
//!    a profile is left behind only if the host is killed between the two
//!    calls, and the uninstaller removes those.
//! 2. **Mitigation policies**, set at creation
//!    (`PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`): no calls into `win32k`
//!    (the kernel's window and graphics half, which a computing process does
//!    not need and which is a large attack surface); no dynamic code (no
//!    memory can be made executable after loading, so code that was not in
//!    a file on disk cannot run); no legacy extension points (AppInit DLLs
//!    and the like); no images that Microsoft did not sign (the worker
//!    loads only Windows' own DLLs), none from remote shares or labelled
//!    low, and images from the system directory preferred; a handle that is
//!    not valid raises an exception instead of an error; heap corruption
//!    ends the process.
//! 3. **No child processes**, twice: the child-process policy
//!    (`PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY`), and the job below.
//! 4. **Only two handles** are inherited, named in an explicit list
//!    (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`): the worker's end of the pipe as
//!    standard input and the file as standard output. The worker opens
//!    nothing by name; it needs no right to anything outside itself.
//! 5. **A job object**, joined before the first instruction runs (the
//!    process is created suspended): one process at most, with at most
//!    [`MEMORY_LIMIT`] of committed memory of its own; no access to the
//!    clipboard, to other programs' window handles, to the desktop or to
//!    global atoms; killed when the host exits or closes the job, and on an
//!    unhandled exception without an error dialog.
//! 6. Below-normal priority, a minimal environment ([`ENVIRONMENT`]), the
//!    system directory as working directory, no console, and no error
//!    dialogs: a program that cannot be loaded fails quietly.
//! 7. **Nobody else may open it** ([`WORKER_ACCESS`]): its process, its
//!    first thread, and (as its token's default) every thread and object it
//!    makes afterwards, are SYSTEM's alone. The host has what it needs in
//!    the handles it got from creating the process. The worker holds what
//!    is being typed, and its own integrity level, low, protects it from
//!    nothing that is low or higher: without this, an ordinary process of
//!    the user could read the memory of the elevated host's worker, take
//!    its handles and steer its threads.
//!
//! None of this needs a privilege, an administrator or the installer: it is
//! the same for a host started by the user (medium integrity) and for the
//! host of elevated applications (high integrity), whose worker is just as
//! low. If Windows refuses to register the profile or to make the
//! AppContainer, nothing is started and the error says so
//! ([`super::Unconfinable`]); there is no weaker fallback.
//!
//! What is left open is said in `docs/ipc-security.md`: what Windows shares
//! with every restricted AppContainer (the system's own files, among them)
//! can be read.
//!
//! Every `unsafe` block is a call into the Windows API; each says what
//! makes it sound.

use std::ffi::{OsString, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SUPPORTED, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile,
};
use windows_sys::Win32::Security::{
    ACL, FreeSid, GetSecurityDescriptorDacl, GetTokenInformation, PSID, SECURITY_ATTRIBUTES,
    SECURITY_CAPABILITIES, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_DEFAULT_DACL,
    TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TokenCapabilities, TokenDefaultDacl,
    TokenIntegrityLevel, TokenIsAppContainer, TokenSecurityAttributes,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_UILIMIT_DESKTOP,
    JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
    DETACHED_PROCESS, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentProcess, GetCurrentProcessId, GetPriorityClass, GetProcessMitigationPolicy,
    InitializeProcThreadAttributeList, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY, ProcessChildProcessPolicy,
    ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy,
    ProcessSignaturePolicy, ProcessStrictHandleCheckPolicy, ProcessSystemCallDisablePolicy,
    ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Inherited, LockdownError, MEMORY_LIMIT, Unconfinable, restriction};
use crate::transport::Connection;
use crate::transport::windows::{
    SecurityDescriptor, command_line, last_error, owned, private_pipe_pair, wide,
};

/// Who may open the worker's process and threads, and whatever else it
/// makes: SYSTEM. Not the user, whose other processes (some less trusted
/// than the host) would get the same; the owner's implicit right to change
/// the list is taken away too (`OWNER RIGHTS` gets only to read it). The
/// worker itself needs no access to its own objects beyond the handles it
/// gets when making them, and opens nothing by name; and as a low-box
/// process it could not open them anyway, as long as its package is not
/// named here.
const WORKER_ACCESS: &str = "D:P(A;;GA;;;SY)(A;;RC;;;OW)";

/// The first integrity level that is not low.
const RID_MEDIUM: u32 = 0x2000;
/// The security attribute (claim) that marks the token of a less
/// privileged AppContainer.
const LESS_PRIVILEGED_CLAIM: &str = "WIN://NOALLAPPPKG";

/// The start of the name of every worker's AppContainer profile; the
/// host's process id and a count follow. The uninstaller removes the
/// profiles of this name that a killed host left behind.
pub(super) const PROFILE_PREFIX: &str = "tsubame.inference.";

/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`.
const PROFILE_EXISTS: i32 = 0x8007_00B7_u32 as i32;

/// Process mitigation policies, as `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`
/// takes them (`PROCESS_CREATION_MITIGATION_POLICY_*_ALWAYS_ON` in the SDK's
/// `winbase.h`, which `windows-sys` does not carry): each policy is a
/// two-bit field, and 1 in it means "always on".
pub(super) mod mitigation {
    /// Heap corruption ends the process.
    pub const HEAP_TERMINATE: u64 = 1 << 12;
    /// Using a handle that is not valid raises an exception instead of
    /// returning an error.
    pub const STRICT_HANDLE_CHECKS: u64 = 1 << 24;
    /// No system calls into `win32k.sys`.
    pub const WIN32K_SYSTEM_CALL_DISABLE: u64 = 1 << 28;
    /// No AppInit DLLs, winsock layered providers, shims and the like.
    pub const EXTENSION_POINT_DISABLE: u64 = 1 << 32;
    /// No memory made executable after loading (Arbitrary Code Guard).
    pub const PROHIBIT_DYNAMIC_CODE: u64 = 1 << 36;
    /// Only images signed by Microsoft are loaded (the program itself, which
    /// its creator maps, aside).
    pub const MICROSOFT_SIGNED_ONLY: u64 = 1 << 44;
    /// No images from remote shares.
    pub const IMAGE_LOAD_NO_REMOTE: u64 = 1 << 52;
    /// No images labelled low integrity.
    pub const IMAGE_LOAD_NO_LOW_LABEL: u64 = 1 << 56;
    /// The system directory is searched first for DLLs.
    pub const IMAGE_LOAD_PREFER_SYSTEM32: u64 = 1 << 60;
}

/// The mitigation policies every worker gets.
const MITIGATIONS: u64 = mitigation::HEAP_TERMINATE
    | mitigation::STRICT_HANDLE_CHECKS
    | mitigation::MICROSOFT_SIGNED_ONLY
    | mitigation::WIN32K_SYSTEM_CALL_DISABLE
    | mitigation::EXTENSION_POINT_DISABLE
    | mitigation::PROHIBIT_DYNAMIC_CODE
    | mitigation::IMAGE_LOAD_NO_REMOTE
    | mitigation::IMAGE_LOAD_NO_LOW_LABEL
    | mitigation::IMAGE_LOAD_PREFER_SYSTEM32;

/// A SID that `CreateAppContainerProfile` allocated, freed with `FreeSid`
/// as its documentation asks.
struct Sid(PSID);

// SAFETY: a SID is plain memory that this object alone owns and frees, and
// the functions that read or free it may be called on any thread.
unsafe impl Send for Sid {}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: the pointer came from CreateAppContainerProfile and is
        // freed exactly once.
        unsafe { FreeSid(self.0) };
    }
}

/// An HRESULT as an error: the Windows error code in it, where it has one.
fn hresult_error(hr: i32) -> io::Error {
    let code = hr as u32;
    if code & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xFFFF) as i32)
    } else {
        io::Error::other(format!("HRESULT {code:#010x}"))
    }
}

/// The AppContainer profile of one worker, registered for the user, and the
/// SID Windows derived from its name. Deleted when dropped, if not before.
struct Profile {
    name: Vec<u16>,
    sid: Sid,
    registered: bool,
}

impl Profile {
    fn register() -> io::Result<Profile> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        // SAFETY: GetCurrentProcessId has no preconditions.
        let pid = unsafe { GetCurrentProcessId() };
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = wide(&format!("{PROFILE_PREFIX}{pid}.{count}"));
        let display = wide("tsubame inference process");
        let description = wide(
            "Registered for one start of tsubame's inference process and deleted before it runs.",
        );
        let mut retried = false;
        loop {
            let mut sid: PSID = ptr::null_mut();
            // SAFETY: the strings are NUL-terminated and outlive the call;
            // no capabilities are passed (a null array of length 0); `sid`
            // is a valid place for the result, which `Sid` frees with
            // FreeSid, as the function's documentation asks.
            let hr = unsafe {
                CreateAppContainerProfile(
                    name.as_ptr(),
                    display.as_ptr(),
                    description.as_ptr(),
                    ptr::null(),
                    0,
                    &raw mut sid,
                )
            };
            if hr >= 0 {
                return Ok(Profile {
                    name,
                    sid: Sid(sid),
                    registered: true,
                });
            }
            if hr == PROFILE_EXISTS && !retried {
                // Left behind by a host with the same process id that was
                // killed between registering a profile and deleting it.
                // SAFETY: `name` is NUL-terminated.
                unsafe { DeleteAppContainerProfile(name.as_ptr()) };
                retried = true;
                continue;
            }
            return Err(unconfinable(
                "Windows would not register an AppContainer profile",
                hresult_error(hr),
            ));
        }
    }

    /// Deletes the profile: its registration, its folder and its registry
    /// key. The SID stays valid in memory.
    fn delete(&mut self) -> io::Result<()> {
        if !self.registered {
            return Ok(());
        }
        self.registered = false;
        // SAFETY: `name` is NUL-terminated.
        let hr = unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
        if hr < 0 {
            return Err(hresult_error(hr));
        }
        Ok(())
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Nothing more can be done about a failure here than in `spawn`,
        // where it matters and is acted on.
        let _ = self.delete();
    }
}

/// A job that holds one process, which dies with the job and can touch
/// nothing of the desktop.
fn job() -> io::Result<OwnedHandle> {
    // SAFETY: null attributes and a null name are documented as valid.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(last_error());
    }
    let job = owned(job);
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            ActiveProcessLimit: 1,
            ..Default::default()
        },
        ProcessMemoryLimit: MEMORY_LIMIT as usize,
        ..Default::default()
    };
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    // SAFETY: `job` is a live job handle; each structure is valid, is of
    // the type its information class names, and has the length passed.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) != 0
            && SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicUIRestrictions,
                (&raw const ui).cast(),
                std::mem::size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
            ) != 0
    };
    if !ok {
        return Err(last_error());
    }
    Ok(job)
}

/// An inheritable handle to the same file as `file`, or to the null device.
fn inheritable_file(file: Option<&File>) -> io::Result<OwnedHandle> {
    let mut handle: HANDLE = ptr::null_mut();
    match file {
        Some(file) => {
            // SAFETY: the source is a live handle owned by `file`; both
            // process handles are the pseudo handle of this process;
            // `handle` is a valid place for the result.
            let ok = unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    file.as_raw_handle(),
                    GetCurrentProcess(),
                    &raw mut handle,
                    0,
                    1,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            if ok == 0 {
                return Err(last_error());
            }
        }
        None => {
            let inheritable = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: ptr::null_mut(),
                bInheritHandle: 1,
            };
            let name = wide("NUL");
            // SAFETY: `name` is NUL-terminated and `inheritable` a valid
            // structure; both outlive the call.
            handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    &raw const inheritable,
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(last_error());
            }
        }
    }
    Ok(owned(handle))
}

/// The attributes a worker is created with. The list points into the
/// values, which this object keeps, on the heap and unmoved, for as long as
/// the list exists.
struct Attributes {
    /// Backing store of the attribute list; the system defines its layout.
    buffer: Vec<u64>,
    _handles: Box<[HANDLE]>,
    _capabilities: Box<SECURITY_CAPABILITIES>,
    _mitigations: Box<u64>,
    _children: Box<u32>,
    _lpac: Box<u32>,
}

impl Attributes {
    /// `sid`: the AppContainer's SID; it must outlive this object.
    fn new(handles: &[HANDLE], sid: &Sid) -> Result<Attributes, AttributeError> {
        let handles: Box<[HANDLE]> = handles.into();
        let capabilities = Box::new(SECURITY_CAPABILITIES {
            AppContainerSid: sid.0,
            Capabilities: ptr::null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        });
        let mitigations = Box::new(MITIGATIONS);
        let children = Box::new(PROCESS_CREATION_CHILD_PROCESS_RESTRICTED);
        let lpac = Box::new(PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT);
        let count = 5;

        let mut size = 0usize;
        // SAFETY: a null list with a valid `size` is the documented way to
        // ask how much memory the attributes need; the call "fails" and
        // sets `size`.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &raw mut size) };
        if size == 0 {
            return Err(AttributeError::Other(last_error()));
        }
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let list = buffer.as_mut_ptr().cast::<c_void>();
        // SAFETY: `buffer` is writable for at least `size` bytes and
        // aligned for any structure.
        if unsafe { InitializeProcThreadAttributeList(list, count, 0, &raw mut size) } == 0 {
            return Err(AttributeError::Other(last_error()));
        }
        let mut attributes = Attributes {
            buffer,
            _handles: handles,
            _capabilities: capabilities,
            _mitigations: mitigations,
            _children: children,
            _lpac: lpac,
        };
        let list = attributes.as_ptr();
        // (attribute, value, length, whether it confines the worker)
        let wanted: [(u32, *const c_void, usize, bool); 5] = [
            (
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                attributes._handles.as_ptr().cast(),
                std::mem::size_of_val(&*attributes._handles),
                false,
            ),
            (
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&raw const *attributes._capabilities).cast(),
                std::mem::size_of::<SECURITY_CAPABILITIES>(),
                true,
            ),
            (
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                (&raw const *attributes._lpac).cast(),
                std::mem::size_of::<u32>(),
                true,
            ),
            (
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                (&raw const *attributes._mitigations).cast(),
                std::mem::size_of::<u64>(),
                true,
            ),
            (
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                (&raw const *attributes._children).cast(),
                std::mem::size_of::<u32>(),
                true,
            ),
        ];
        for (attribute, value, length, confines) in wanted {
            // SAFETY: `list` was initialised above with room for `count`
            // attributes, which is how many are added. Each value is of the
            // type and the length its attribute is documented to take, and
            // lives on the heap in `attributes`, which keeps it unmoved for
            // as long as the list exists.
            let ok = unsafe {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    attribute as usize,
                    value,
                    length,
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if ok == 0 {
                let error = last_error();
                // (`attributes` deletes the list when it is dropped.)
                return Err(if confines {
                    AttributeError::Confinement(error)
                } else {
                    AttributeError::Other(error)
                });
            }
        }
        Ok(attributes)
    }

    fn as_ptr(&mut self) -> *mut c_void {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new` before this object
        // existed, and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`.
const PROCESS_CREATION_CHILD_PROCESS_RESTRICTED: u32 = 1;
/// `PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`.
const PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT: u32 = 1;

enum AttributeError {
    /// Windows does not take one of the attributes that confine the worker.
    Confinement(io::Error),
    Other(io::Error),
}

/// The variables of the host's environment that a worker gets: what the
/// system libraries need to find themselves, and `LOCALAPPDATA`, which
/// Windows needs to make a process in an AppContainer (without it,
/// `CreateProcess` fails with "the system could not find the environment
/// option"; `USERPROFILE` does not do instead). Windows points it into the
/// AppContainer's profile folder, which is gone by the time the worker
/// runs. It tells the worker where the user's profile is, and nothing else
/// of the user's.
pub(super) const ENVIRONMENT: [&str; 4] = ["SystemRoot", "SystemDrive", "windir", "LOCALAPPDATA"];

/// The environment block of a worker: the variables of [`ENVIRONMENT`] that
/// the host has.
fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for name in ENVIRONMENT {
        if let Some(value) = std::env::var_os(name) {
            block.extend(name.encode_utf16());
            block.push(b'=' as u16);
            block.extend(value.encode_wide().filter(|&unit| unit != 0));
            block.push(0);
        }
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// An error that says the AppContainer or the policies could not be had,
/// and why Windows said so.
fn unconfinable(reason: &'static str, cause: io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        Unconfinable {
            reason,
            cause: Some(cause),
        },
    )
}

/// Makes [`WORKER_ACCESS`] the default access list of what the worker
/// `process` (suspended, and so with nothing made yet but its first thread)
/// makes from now on.
fn set_default_access(process: &OwnedHandle, access: &SecurityDescriptor) -> io::Result<()> {
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `access` is a valid self-relative descriptor that outlives
    // `dacl`, which points into it; the outputs are valid places of the
    // right types; the token handle is owned by `OwnedHandle` once opened;
    // the structure passed is of the size given.
    unsafe {
        if GetSecurityDescriptorDacl(
            access.as_ptr(),
            &raw mut present,
            &raw mut dacl,
            &raw mut defaulted,
        ) == 0
            || present == 0
            || dacl.is_null()
        {
            return Err(io::Error::other(
                "the access list for the worker is missing",
            ));
        }
        if OpenProcessToken(
            process.as_raw_handle(),
            TOKEN_ADJUST_DEFAULT,
            &raw mut token,
        ) == 0
        {
            return Err(last_error());
        }
        let token = owned(token);
        let default = TOKEN_DEFAULT_DACL { DefaultDacl: dacl };
        if SetTokenInformation(
            token.as_raw_handle(),
            TokenDefaultDacl,
            (&raw const default).cast(),
            std::mem::size_of::<TOKEN_DEFAULT_DACL>() as u32,
        ) == 0
        {
            return Err(last_error());
        }
    }
    Ok(())
}

pub(super) struct Worker {
    process: OwnedHandle,
    /// Closing it kills the process; kept for as long as the worker.
    _job: OwnedHandle,
    pid: u32,
}

impl Worker {
    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
        file: Option<File>,
    ) -> io::Result<(Worker, Connection)> {
        let mut profile = Profile::register()?;
        let (ours, theirs) = private_pipe_pair()?;
        let file = inheritable_file(file.as_ref())?;
        let job = job()?;
        let mut attributes = Attributes::new(
            &[theirs.as_raw_handle(), file.as_raw_handle()],
            &profile.sid,
        )
        .map_err(|error| match error {
            AttributeError::Confinement(cause) => unconfinable(
                "Windows does not take the attributes of an AppContainer process",
                cause,
            ),
            AttributeError::Other(error) => error,
        })?;

        let mut line = command_line(program, args)?;
        let application: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
        let environment = environment();
        // Somewhere every process may be, and not the host's directory.
        let directory: Option<Vec<u16>> = std::env::var_os("SystemRoot").map(|root| {
            Path::new(&root)
                .join("System32")
                .as_os_str()
                .encode_wide()
                .chain([0])
                .collect()
        });
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: theirs.as_raw_handle(),
                hStdOutput: file.as_raw_handle(),
                hStdError: ptr::null_mut(),
                ..Default::default()
            },
            lpAttributeList: attributes.as_ptr(),
        };
        let mut info = PROCESS_INFORMATION::default();
        let access = SecurityDescriptor::from_sddl(WORKER_ACCESS)?;
        let process_attributes = access.attributes();
        let thread_attributes = access.attributes();
        // A worker that cannot even be loaded (a DLL it needs is not on
        // this machine) is a failed start like any other, not a dialog on
        // the user's screen. The mode is inherited by the worker; the
        // host, which keeps it, has no window to show such a dialog for.
        let quiet = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX;
        // SAFETY: these set and return flags of this process; no memory is
        // involved.
        unsafe {
            let before = SetErrorMode(quiet);
            SetErrorMode(before | quiet);
        }
        let flags = EXTENDED_STARTUPINFO_PRESENT
            | CREATE_SUSPENDED
            | CREATE_UNICODE_ENVIRONMENT
            | DETACHED_PROCESS
            | BELOW_NORMAL_PRIORITY_CLASS;
        // SAFETY: every string is NUL-terminated and outlives the call; the
        // command line is a mutable buffer as the API requires; the
        // environment block is UTF-16 and doubly NUL-terminated, as the flag
        // says. `startup` is an extended structure, as its `cb` and the flag
        // say, and its attribute list is alive, as is every value it points
        // to. Handles are inherited, but only the two in the list. The
        // program is named by its full path, so nothing is searched for.
        // The security attributes point into `access`, which outlives the
        // call.
        let ok = unsafe {
            CreateProcessW(
                application.as_ptr(),
                line.as_mut_ptr(),
                &raw const process_attributes,
                &raw const thread_attributes,
                1,
                flags,
                environment.as_ptr().cast(),
                directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                (&raw const startup).cast(),
                &raw mut info,
            )
        };
        if ok == 0 {
            let error = last_error();
            // What Windows answers when it does not know the attributes or
            // cannot make the low-box token from them.
            let code = error.raw_os_error().unwrap_or(0) as u32;
            if [
                ERROR_NOT_SUPPORTED,
                ERROR_INVALID_PARAMETER,
                ERROR_CALL_NOT_IMPLEMENTED,
            ]
            .contains(&code)
            {
                return Err(unconfinable(
                    "Windows refused to start a process in an AppContainer",
                    error,
                ));
            }
            return Err(error);
        }
        let process = owned(info.hProcess);
        let thread = owned(info.hThread);
        // The profile was needed to make the worker's token, which exists
        // now. Deleted before the worker runs anything, it leaves the worker
        // no folder or registry key of its own to write to; a worker that
        // would have one is not started.
        if let Err(error) = profile.delete() {
            // SAFETY: `process` is a live process handle with the right to
            // terminate; the process has run nothing yet.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
            return Err(unconfinable(
                "the AppContainer profile could not be deleted before the worker ran",
                error,
            ));
        }
        // What it makes from now on (its other threads, above all) is
        // closed to others as its process is.
        if let Err(error) = set_default_access(&process, &access) {
            // SAFETY: as below.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
            return Err(unconfinable(
                "the worker's token could not be given an access list for what it makes",
                error,
            ));
        }
        // Into the job before it runs anything, or not at all.
        // SAFETY: both are live handles this function owns; the process was
        // created suspended and has run nothing yet.
        let started = unsafe {
            AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) != 0
                && ResumeThread(thread.as_raw_handle()) != u32::MAX
        };
        if !started {
            let error = last_error();
            // SAFETY: `process` is a live process handle with the right to
            // terminate (it was returned by process creation).
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
            return Err(error);
        }
        // The list is no longer referenced once the process exists.
        drop(attributes);
        // This process's copy of the worker's end goes now, so that the
        // pipe closes when the worker does.
        drop(theirs);
        let channel = Connection::from_private_pipe(ours)?;
        Ok((
            Worker {
                process,
                _job: job,
                pid: info.dwProcessId,
            },
            channel,
        ))
    }

    pub(super) fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn kill(&mut self) {
        // SAFETY: a live process handle with the right to terminate; ending
        // a process that has ended fails and does nothing.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }

    pub(super) fn has_exited(&mut self) -> bool {
        // SAFETY: a live process handle; a zero timeout does not wait.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }

    pub(super) fn reap(&mut self) {
        // SAFETY: as above. Bounded: termination is asynchronous but
        // prompt, and nothing depends on having seen it.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 2000) };
    }
}

pub(super) fn inherit() -> io::Result<Inherited> {
    // Copies that are not inheritable and that this process owns; the
    // standard handles themselves stay as they are.
    let channel = io::stdin().as_handle().try_clone_to_owned()?;
    let file = io::stdout().as_handle().try_clone_to_owned()?;
    Ok(Inherited {
        channel: Connection::from_private_pipe(channel)?,
        file: File::from(file),
    })
}

/// The pseudo handle of this process's own token: `GetCurrentProcessToken`
/// in the SDK headers, where it is an inline function and so not something
/// to link to. It is good for queries and needs no access check, which
/// matters here: a low-box token cannot open what is not shared with its
/// package, its own token included.
const CURRENT_PROCESS_TOKEN: HANDLE = -4isize as HANDLE;

/// Reads a piece of this process's token into an aligned buffer.
fn token_information(class: TOKEN_INFORMATION_CLASS) -> Option<[u64; 64]> {
    let mut buffer = [0u64; 64];
    let mut written = 0u32;
    // SAFETY: `buffer` is writable for the length passed and aligned for
    // any token structure; the pseudo handle is valid for queries.
    let ok = unsafe {
        GetTokenInformation(
            CURRENT_PROCESS_TOKEN,
            class,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &raw mut written,
        )
    };
    (ok != 0).then_some(buffer)
}

/// The RID of this process's integrity level.
fn integrity_rid() -> Option<u32> {
    let buffer = token_information(TokenIntegrityLevel)?;
    // SAFETY: on success the buffer starts with a TOKEN_MANDATORY_LABEL
    // whose SID pointer points into the same buffer. An integrity SID has
    // one sub-authority, which follows the 8-byte SID header.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if sid.is_null() || *sid.cast::<u8>().add(1) != 1 {
            return None;
        }
        Some(sid.cast::<u8>().add(8).cast::<u32>().read_unaligned())
    }
}

/// The flags of one of this process's mitigation policies (each of the
/// structures `GetProcessMitigationPolicy` fills in for the policies asked
/// about here is one 32-bit word of flags).
fn mitigation_flags(policy: PROCESS_MITIGATION_POLICY) -> Option<u32> {
    let mut flags = 0u32;
    // SAFETY: the pseudo handle of this process; `flags` is writable for
    // the length passed, which is the size of the policy's structure.
    let ok = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            policy,
            (&raw mut flags).cast(),
            std::mem::size_of::<u32>(),
        )
    };
    (ok != 0).then_some(flags)
}

/// On Windows the worker cannot take anything away from itself that
/// matters; it checks that its parent did, and refuses to run otherwise
/// (started by hand, or by something that is not the host).
pub(super) fn lockdown() -> Result<u16, LockdownError> {
    match token_information(TokenIsAppContainer) {
        Some(buffer) if buffer[0] as u32 != 0 => {}
        Some(_) => return Err(LockdownError("the process is not in an AppContainer")),
        None => return Err(LockdownError("the process token cannot be read")),
    }
    // A TOKEN_GROUPS, which starts with the number of capabilities.
    match token_information(TokenCapabilities) {
        Some(buffer) if buffer[0] as u32 == 0 => {}
        Some(_) => return Err(LockdownError("the AppContainer has capabilities")),
        None => return Err(LockdownError("the token's capabilities cannot be read")),
    }
    if !claims().is_some_and(|claims| claims.iter().any(|claim| claim == LESS_PRIVILEGED_CLAIM)) {
        return Err(LockdownError(
            "the AppContainer is not a less privileged one",
        ));
    }
    if !integrity_rid().is_some_and(|rid| rid < RID_MEDIUM) {
        return Err(LockdownError("the process is not at low integrity"));
    }
    // (policy, the flags that must be set, what is missing otherwise)
    let policies: [(PROCESS_MITIGATION_POLICY, u32, &str); 7] = [
        (
            ProcessSystemCallDisablePolicy,
            1,
            "the process may call into win32k",
        ),
        (
            ProcessDynamicCodePolicy,
            1,
            "the process may make code at run time",
        ),
        (
            ProcessChildProcessPolicy,
            1,
            "the process may start other processes",
        ),
        (
            ProcessExtensionPointDisablePolicy,
            1,
            "legacy extension points are not disabled",
        ),
        (
            ProcessImageLoadPolicy,
            0b111,
            "images from remote or low-integrity files may be loaded",
        ),
        (
            ProcessSignaturePolicy,
            1,
            "images that Microsoft did not sign may be loaded",
        ),
        // Raise an exception on a handle that is not valid, permanently.
        (
            ProcessStrictHandleCheckPolicy,
            0b11,
            "handles are not checked strictly",
        ),
    ];
    for (policy, required, missing) in policies {
        if !mitigation_flags(policy).is_some_and(|flags| flags & required == required) {
            return Err(LockdownError(missing));
        }
    }

    let mut in_job = 0;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: the pseudo handle of this process; a null job handle means
    // "any job" for the first call and "the job of this process" for the
    // second; `limits` is of the type the information class names and has
    // the length passed.
    let confined = unsafe {
        IsProcessInJob(GetCurrentProcess(), ptr::null_mut(), &raw mut in_job) != 0
            && in_job != 0
            && QueryInformationJobObject(
                ptr::null_mut(),
                JobObjectExtendedLimitInformation,
                (&raw mut limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ptr::null_mut(),
            ) != 0
    };
    let basic = &limits.BasicLimitInformation;
    if !(confined
        && basic.LimitFlags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS != 0
        && basic.ActiveProcessLimit == 1)
    {
        return Err(LockdownError("the process is not in a job of its own"));
    }
    if !(basic.LimitFlags & JOB_OBJECT_LIMIT_PROCESS_MEMORY != 0
        && limits.ProcessMemoryLimit as u64 <= MEMORY_LIMIT)
    {
        return Err(LockdownError("the process's memory is not limited"));
    }
    let mut bits = restriction::FILES | restriction::SOCKETS | restriction::PROCESSES;
    // SAFETY: the pseudo handle of this process.
    if unsafe { GetPriorityClass(GetCurrentProcess()) } == BELOW_NORMAL_PRIORITY_CLASS {
        bits |= restriction::PRIORITY;
    }
    Ok(bits)
}

/// The names of this process's token's security attributes (claims); a less
/// privileged AppContainer is marked by one. The query returns the kernel's
/// form of them (`TOKEN_SECURITY_ATTRIBUTES_INFORMATION`, which
/// `windows-sys` does not carry), whose names are counted strings.
fn claims() -> Option<Vec<String>> {
    #[repr(C)]
    struct CountedString {
        length: u16,
        maximum_length: u16,
        buffer: *const u16,
    }
    #[repr(C)]
    struct Attribute {
        name: CountedString,
        value_type: u16,
        reserved: u16,
        flags: u32,
        value_count: u32,
        values: *const c_void,
    }
    #[repr(C)]
    struct Information {
        version: u16,
        reserved: u16,
        attribute_count: u32,
        attributes: *const Attribute,
    }
    let mut buffer = vec![0u64; 1024];
    let mut written = 0u32;
    // SAFETY: `buffer` is writable for the length passed and aligned for
    // any token structure; the pseudo handle is valid for queries.
    let ok = unsafe {
        GetTokenInformation(
            CURRENT_PROCESS_TOKEN,
            TokenSecurityAttributes,
            buffer.as_mut_ptr().cast(),
            (buffer.len() * 8) as u32,
            &raw mut written,
        )
    };
    if ok == 0 || (written as usize) < std::mem::size_of::<Information>() {
        return None;
    }
    // SAFETY: on success the buffer starts with the structure, whose array
    // of attributes and their names point into the buffer; lengths are in
    // bytes.
    unsafe {
        let info = &*buffer.as_ptr().cast::<Information>();
        let mut names = Vec::new();
        for index in 0..info.attribute_count as usize {
            let name = &(*info.attributes.add(index)).name;
            if name.buffer.is_null() {
                continue;
            }
            names.push(String::from_utf16_lossy(std::slice::from_raw_parts(
                name.buffer,
                usize::from(name.length) / 2,
            )));
        }
        Some(names)
    }
}
