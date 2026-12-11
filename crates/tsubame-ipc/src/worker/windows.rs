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
//!    ordinary AppContainer. Without the network capabilities, Windows'
//!    AppContainer network isolation refuses every connection, loopback
//!    included, in both directions.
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
//!    process is created suspended): one process at most; no access to the
//!    clipboard, to other programs' window handles, to the desktop or to
//!    global atoms; killed when the host exits or closes the job, and on an
//!    unhandled exception without an error dialog.
//! 6. Below-normal priority, a minimal environment ([`ENVIRONMENT`]), the
//!    system directory as
//!    working directory, no console, and no error dialogs: a program that
//!    cannot be loaded fails quietly.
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
    ERROR_NOT_SUPPORTED, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, LocalFree, STILL_ACTIVE,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile,
};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, FreeSid, GetLengthSid,
    GetTokenInformation, PSID, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
    SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY,
    TOKEN_DUPLICATE, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenCapabilities, TokenIntegrityLevel, TokenIsAppContainer, TokenPrimary, TokenRestrictedSids,
    TokenSecurityAttributes,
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
    JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS, JOB_OBJECT_UILIMIT_EXITWINDOWS,
    JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES, JOB_OBJECT_UILIMIT_READCLIPBOARD,
    JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS, JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicLimitInformation,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    CreateProcessAsUserW, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess,
    GetPriorityClass, GetProcessMitigationPolicy, InitializeProcThreadAttributeList,
    OpenProcessToken, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY, ProcessChildProcessPolicy,
    ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy,
    ProcessSignaturePolicy, ProcessStrictHandleCheckPolicy, ProcessSystemCallDisablePolicy,
    ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Inherited, LockdownError, Unconfinable, restriction};
use crate::transport::Connection;
use crate::transport::windows::{command_line, last_error, owned, private_pipe_pair, wide};

/// `SE_GROUP_INTEGRITY`.
const GROUP_INTEGRITY: u32 = 0x20;
/// The low integrity level, and the first level that is not low.
const LOW_INTEGRITY: &str = "S-1-16-4096";
const RID_MEDIUM: u32 = 0x2000;
/// BUILTIN\Administrators.
const ADMINISTRATORS: &str = "S-1-5-32-544";
/// BUILTIN\Users, Everyone and RESTRICTED: the restricting SIDs of the
/// restricted token (an experiment only, below).
const RESTRICTING: [&str; 3] = ["S-1-5-32-545", "S-1-1-0", "S-1-5-12"];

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

/// TEMPORARY (TSU-31, CI rounds): how a worker is confined, so that the
/// tests can try variants on the Windows runner. Removed once the variants
/// are settled; production code only ever uses the default.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct Confinement {
    /// Start it with the restricted token (as before TSU-31), in the
    /// AppContainer.
    pub restricted_token: bool,
    /// A less privileged AppContainer (`ALL APPLICATION PACKAGES` does not
    /// count for it).
    pub lpac: bool,
    /// Keep the profile until the worker has ended, instead of deleting it
    /// before the worker runs.
    pub keep_profile: bool,
    /// Bits of [`mitigation`].
    pub mitigations: u64,
    /// The child-process policy.
    pub no_children: bool,
    /// The names of the variables of the host's environment the worker
    /// gets; `None`: all of them.
    pub environment: Option<Vec<&'static str>>,
}

impl Default for Confinement {
    fn default() -> Self {
        Confinement {
            restricted_token: false,
            lpac: true,
            keep_profile: false,
            mitigations: MITIGATIONS,
            no_children: true,
            environment: Some(ENVIRONMENT.to_vec()),
        }
    }
}

/// A SID in memory that the system allocated, and how to give it back.
struct Sid {
    sid: PSID,
    /// `true`: from `AllocateAndInitializeSid`, freed with `FreeSid`;
    /// otherwise from `ConvertStringSidToSidW`, freed with `LocalFree`.
    allocated: bool,
}

impl Sid {
    fn parse(text: &str) -> io::Result<Sid> {
        let text = wide(text);
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `sid` is a valid place for the
        // result, which is freed in `drop`.
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut sid) } == 0 {
            return Err(last_error());
        }
        Ok(Sid {
            sid,
            allocated: false,
        })
    }
}

// SAFETY: a SID is plain memory that this object alone owns and frees, and
// the functions that read or free it may be called on any thread.
unsafe impl Send for Sid {}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: the pointer came from the function that `allocated` names
        // and is freed exactly once, the way that function's documentation
        // asks.
        unsafe {
            if self.allocated {
                FreeSid(self.sid);
            } else {
                LocalFree(self.sid);
            }
        }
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
                    sid: Sid {
                        sid,
                        allocated: true,
                    },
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

/// The restricted token workers had before TSU-31 (experiments only).
fn restricted_token() -> io::Result<OwnedHandle> {
    let mut own: HANDLE = ptr::null_mut();
    // SAFETY: GetCurrentProcess returns a pseudo handle that is always
    // valid; `own` is a valid place for the result.
    let ok = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            &raw mut own,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    let own = owned(own);

    let administrators = Sid::parse(ADMINISTRATORS)?;
    let deny = [SID_AND_ATTRIBUTES {
        Sid: administrators.sid,
        Attributes: 0,
    }];
    let restricting: Vec<Sid> = RESTRICTING
        .iter()
        .map(|sid| Sid::parse(sid))
        .collect::<io::Result<_>>()?;
    let restrict: Vec<SID_AND_ATTRIBUTES> = restricting
        .iter()
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.sid,
            Attributes: 0,
        })
        .collect();
    let mut restricted: HANDLE = ptr::null_mut();
    // SAFETY: `own` is a live token opened with TOKEN_DUPLICATE; the two
    // arrays hold valid SIDs that outlive the call and their lengths are
    // the counts passed; `restricted` is a valid place for the result.
    let ok = unsafe {
        CreateRestrictedToken(
            own.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE,
            deny.len() as u32,
            deny.as_ptr(),
            0,
            ptr::null(),
            restrict.len() as u32,
            restrict.as_ptr(),
            &raw mut restricted,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    let restricted = owned(restricted);

    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `restricted` is a live token; a null attribute pointer is
    // documented as valid; `token` is a valid place for the result.
    let ok = unsafe {
        DuplicateTokenEx(
            restricted.as_raw_handle(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            ptr::null(),
            SecurityImpersonation,
            TokenPrimary,
            &raw mut token,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    let token = owned(token);

    let low = Sid::parse(LOW_INTEGRITY)?;
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: low.sid,
            Attributes: GROUP_INTEGRITY,
        },
    };
    // SAFETY: `token` is a live token opened with TOKEN_ADJUST_DEFAULT;
    // `label` is a valid structure whose SID outlives the call; the length
    // is the structure's plus the SID's, as the API asks.
    let ok = unsafe {
        SetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(low.sid),
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(token)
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
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            ActiveProcessLimit: 1,
            ..Default::default()
        },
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
    fn new(
        handles: &[HANDLE],
        sid: &Sid,
        confinement: &Confinement,
    ) -> Result<Attributes, AttributeError> {
        let handles: Box<[HANDLE]> = handles.into();
        let capabilities = Box::new(SECURITY_CAPABILITIES {
            AppContainerSid: sid.sid,
            Capabilities: ptr::null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        });
        let mitigations = Box::new(confinement.mitigations);
        let children = Box::new(PROCESS_CREATION_CHILD_PROCESS_RESTRICTED);
        let lpac = Box::new(PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT);
        let count = 2
            + u32::from(confinement.mitigations != 0)
            + u32::from(confinement.no_children)
            + u32::from(confinement.lpac);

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
        let mut wanted: Vec<(u32, *const c_void, usize, bool)> = vec![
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
        ];
        if confinement.lpac {
            wanted.push((
                PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
                (&raw const *attributes._lpac).cast(),
                std::mem::size_of::<u32>(),
                true,
            ));
        }
        if confinement.mitigations != 0 {
            wanted.push((
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                (&raw const *attributes._mitigations).cast(),
                std::mem::size_of::<u64>(),
                true,
            ));
        }
        if confinement.no_children {
            wanted.push((
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                (&raw const *attributes._children).cast(),
                std::mem::size_of::<u32>(),
                true,
            ));
        }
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

/// The environment block of a worker, with the variables named.
fn environment(names: &[&str]) -> Vec<u16> {
    let mut block = Vec::new();
    for &name in names {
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

pub(super) struct Worker {
    process: OwnedHandle,
    /// Closing it kills the process; kept for as long as the worker.
    _job: OwnedHandle,
    pid: u32,
    /// TEMPORARY (TSU-31 experiments): a profile kept until the worker is
    /// dropped.
    _profile: Option<Profile>,
}

impl Worker {
    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
        file: Option<File>,
        confinement: &Confinement,
    ) -> io::Result<(Worker, Connection)> {
        let mut profile = Profile::register()?;
        let (ours, theirs) = private_pipe_pair()?;
        let file = inheritable_file(file.as_ref())?;
        let token = if confinement.restricted_token {
            Some(restricted_token()?)
        } else {
            None
        };
        let job = job()?;
        let mut attributes = Attributes::new(
            &[theirs.as_raw_handle(), file.as_raw_handle()],
            &profile.sid,
            confinement,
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
        let environment = confinement.environment.as_deref().map(environment);
        let environment_ptr: *const c_void = environment
            .as_ref()
            .map_or(ptr::null(), |block| block.as_ptr().cast());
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
        // environment block, where one is passed (null: this process's), is
        // UTF-16 and doubly NUL-terminated, as the flag says. `startup` is an extended structure, as its `cb` and the flag
        // say, and its attribute list is alive, as is every value it points
        // to. Handles are inherited, but only the two in the list. The
        // program is named by its full path, so nothing is searched for.
        // A token, where one is passed, is a primary token made from this
        // process's own, which needs no privilege to assign.
        let ok = unsafe {
            match &token {
                None => CreateProcessW(
                    application.as_ptr(),
                    line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    flags,
                    environment_ptr,
                    directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                    (&raw const startup).cast(),
                    &raw mut info,
                ),
                Some(token) => CreateProcessAsUserW(
                    token.as_raw_handle(),
                    application.as_ptr(),
                    line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    1,
                    flags,
                    environment_ptr,
                    directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                    (&raw const startup).cast(),
                    &raw mut info,
                ),
            }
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
        let kept = if confinement.keep_profile {
            Some(profile)
        } else {
            if let Err(error) = profile.delete() {
                // SAFETY: `process` is a live process handle with the right
                // to terminate; the process has run nothing yet.
                unsafe { TerminateProcess(process.as_raw_handle(), 1) };
                return Err(unconfinable(
                    "the AppContainer profile could not be deleted before the worker ran",
                    error,
                ));
            }
            None
        };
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
                _profile: kept,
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

    /// TEMPORARY (TSU-31 experiments): the exit code, once it has ended.
    pub(super) fn exit_code(&mut self) -> Option<u32> {
        let mut code = 0u32;
        // SAFETY: a live process handle; `code` is a valid place for the
        // result.
        let ok = unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &raw mut code) };
        (ok != 0 && code != STILL_ACTIVE as u32).then_some(code)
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
    if !integrity_rid().is_some_and(|rid| rid < RID_MEDIUM) {
        return Err(LockdownError("the process is not at low integrity"));
    }
    // (policy, the flags that must be set, what is missing otherwise)
    let policies: [(PROCESS_MITIGATION_POLICY, u32, &str); 5] = [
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
            0b11,
            "images from remote or low-integrity files may be loaded",
        ),
    ];
    for (policy, required, missing) in policies {
        if !mitigation_flags(policy).is_some_and(|flags| flags & required == required) {
            return Err(LockdownError(missing));
        }
    }

    let mut in_job = 0;
    let mut limits = JOBOBJECT_BASIC_LIMIT_INFORMATION::default();
    // SAFETY: the pseudo handle of this process; a null job handle means
    // "any job" for the first call and "the job of this process" for the
    // second; `limits` is of the type the information class names and has
    // the length passed.
    let confined = unsafe {
        IsProcessInJob(GetCurrentProcess(), ptr::null_mut(), &raw mut in_job) != 0
            && in_job != 0
            && QueryInformationJobObject(
                ptr::null_mut(),
                JobObjectBasicLimitInformation,
                (&raw mut limits).cast(),
                std::mem::size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32,
                ptr::null_mut(),
            ) != 0
    };
    if !(confined
        && limits.LimitFlags & JOB_OBJECT_LIMIT_ACTIVE_PROCESS != 0
        && limits.ActiveProcessLimit == 1)
    {
        return Err(LockdownError("the process is not in a job of its own"));
    }
    let mut bits = restriction::FILES | restriction::SOCKETS | restriction::PROCESSES;
    // SAFETY: the pseudo handle of this process.
    if unsafe { GetPriorityClass(GetCurrentProcess()) } == BELOW_NORMAL_PRIORITY_CLASS {
        bits |= restriction::PRIORITY;
    }
    Ok(bits)
}

/// TEMPORARY (TSU-31 experiments): what this process's token and policies
/// are, as text, for the probe to report.
pub(super) fn describe() -> String {
    let app_container = token_information(TokenIsAppContainer).map(|b| b[0] as u32);
    let capabilities = token_information(TokenCapabilities).map(|b| b[0] as u32);
    let restricted = token_information(TokenRestrictedSids).map(|b| b[0] as u32);
    let policies = [
        ("win32k", ProcessSystemCallDisablePolicy),
        ("dynamic-code", ProcessDynamicCodePolicy),
        ("children", ProcessChildProcessPolicy),
        ("extension-points", ProcessExtensionPointDisablePolicy),
        ("image-load", ProcessImageLoadPolicy),
        ("strict-handles", ProcessStrictHandleCheckPolicy),
        ("signature", ProcessSignaturePolicy),
    ]
    .iter()
    .map(|(name, policy)| format!("{name}:{:?}", mitigation_flags(*policy)))
    .collect::<Vec<_>>()
    .join(",");
    format!(
        "appcontainer:{app_container:?},capabilities:{capabilities:?},restricting:{restricted:?},integrity:{:?},{policies},claims:{:?}",
        integrity_rid(),
        claim_names()
    )
}

/// TEMPORARY (TSU-31 experiments): the names of this token's security
/// attributes (a less privileged AppContainer is marked by one). The query
/// returns the kernel's form of them, whose names are counted strings.
fn claim_names() -> Option<Vec<String>> {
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
