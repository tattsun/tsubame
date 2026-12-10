//! Workers on Windows.
//!
//! Here the host takes the rights away, before the worker runs its first
//! instruction; a process cannot shed its own token's rights afterwards.
//! [`Worker::spawn`] does, in this order:
//!
//! 1. **A restricted token** made from the host's own
//!    (`CreateRestrictedToken`): every privilege removed but the one to
//!    traverse directories; the Administrators group, if the host has it,
//!    turned into a deny-only group; and a list of *restricting* SIDs
//!    (Users, Everyone, RESTRICTED). An access check on such a token must
//!    pass twice, once as the user and once as that list alone. The user's
//!    own SID is not in the list, so nothing that is granted to the user in
//!    person can be opened: the profile directory, tsubame's user data, the
//!    host's pipes, the host process.
//! 2. **Low integrity** on that token: nothing can be written that is not
//!    explicitly labelled low, and other processes of the user cannot be
//!    read or written.
//! 3. **Only two handles** are inherited, named in an explicit list
//!    (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`): the worker's end of the pipe as
//!    standard input and the file as standard output.
//! 4. **A job object**, joined before the first instruction runs (the
//!    process is created suspended): one process at most, so no children;
//!    no access to the clipboard, to other programs' window handles, to the
//!    desktop or to global atoms; killed when the host exits or closes the
//!    job, and on an unhandled exception without an error dialog.
//! 5. Below-normal priority, a minimal environment, the system directory as
//!    working directory, no console, and no error dialogs: a program that
//!    cannot be loaded fails quietly.
//!
//! What is left open is said in `docs/ipc-security.md`: files that every
//! user may read can still be read, and sockets are not blocked by any of
//! the above (the installer adds a firewall rule for the program instead).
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

use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::{
    CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, GetLengthSid,
    GetTokenInformation, PSID, SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES, SecurityImpersonation,
    SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel, TokenPrimary, TokenRestrictedSids,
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
    CreateProcessAsUserW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetPriorityClass,
    InitializeProcThreadAttributeList, OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};

use super::{Inherited, LockdownError, restriction};
use crate::transport::Connection;
use crate::transport::windows::{command_line, last_error, owned, private_pipe_pair, wide};

/// `SE_GROUP_INTEGRITY`.
const GROUP_INTEGRITY: u32 = 0x20;
/// The low integrity level, and the first level that is not low.
const LOW_INTEGRITY: &str = "S-1-16-4096";
const RID_MEDIUM: u32 = 0x2000;
/// BUILTIN\Administrators.
const ADMINISTRATORS: &str = "S-1-5-32-544";
/// BUILTIN\Users, Everyone and RESTRICTED: what the worker's access checks
/// must pass as, besides passing as the user.
const RESTRICTING: [&str; 3] = ["S-1-5-32-545", "S-1-1-0", "S-1-5-12"];

/// A SID in memory that the system allocated.
struct Sid(PSID);

impl Sid {
    fn parse(text: &str) -> io::Result<Sid> {
        let text = wide(text);
        let mut sid: PSID = ptr::null_mut();
        // SAFETY: `text` is NUL-terminated; `sid` is a valid place for the
        // result, which is freed in `drop`.
        if unsafe { ConvertStringSidToSidW(text.as_ptr(), &raw mut sid) } == 0 {
            return Err(last_error());
        }
        Ok(Sid(sid))
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: the pointer came from ConvertStringSidToSidW, which
        // allocates with LocalAlloc, and is freed exactly once.
        unsafe { LocalFree(self.0) };
    }
}

/// The token a worker runs with: see the module documentation.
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
        Sid: administrators.0,
        Attributes: 0,
    }];
    let restricting: Vec<Sid> = RESTRICTING
        .iter()
        .map(|sid| Sid::parse(sid))
        .collect::<io::Result<_>>()?;
    let restrict: Vec<SID_AND_ATTRIBUTES> = restricting
        .iter()
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.0,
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

    // A handle to it with the rights the next two calls need.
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
            Sid: low.0,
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
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(low.0),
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

/// The list of handles a new process may inherit.
struct HandleList {
    /// Backing store of the attribute list; the system defines its layout.
    buffer: Vec<u64>,
    /// The handle values. The attribute list points into this.
    _handles: Box<[HANDLE]>,
}

impl HandleList {
    fn new(handles: &[HANDLE]) -> io::Result<HandleList> {
        let handles: Box<[HANDLE]> = handles.into();
        let mut size = 0usize;
        // SAFETY: a null list with a valid `size` is the documented way to
        // ask how much memory one attribute needs; the call "fails" and
        // sets `size`.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &raw mut size) };
        if size == 0 {
            return Err(last_error());
        }
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let list = buffer.as_mut_ptr().cast::<c_void>();
        // SAFETY: `buffer` is writable for at least `size` bytes and
        // aligned for any structure.
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &raw mut size) } == 0 {
            return Err(last_error());
        }
        // SAFETY: `list` was initialised above with room for one
        // attribute. The value is an array of handles of the byte length
        // passed; it lives on the heap in `_handles`, which this object
        // keeps for as long as the list exists and never moves.
        let ok = unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                std::mem::size_of_val(&*handles),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if ok == 0 {
            let error = last_error();
            // SAFETY: the list was initialised and is not used again.
            unsafe { DeleteProcThreadAttributeList(list) };
            return Err(error);
        }
        Ok(HandleList {
            buffer,
            _handles: handles,
        })
    }

    fn as_ptr(&mut self) -> *mut c_void {
        self.buffer.as_mut_ptr().cast()
    }
}

impl Drop for HandleList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new` and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
    }
}

/// The environment of a worker: what the system libraries need to find
/// themselves, and nothing of the user's.
fn environment() -> Vec<u16> {
    let mut block = Vec::new();
    for name in ["SystemRoot", "SystemDrive", "windir"] {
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
        let (ours, theirs) = private_pipe_pair()?;
        let file = inheritable_file(file.as_ref())?;
        let token = restricted_token()?;
        let job = job()?;
        let mut handles = HandleList::new(&[theirs.as_raw_handle(), file.as_raw_handle()])?;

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
            lpAttributeList: handles.as_ptr(),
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
        // SAFETY: `token` is a primary token made from this process's own,
        // which needs no privilege to assign. Every string is
        // NUL-terminated and outlives the call; the command line is a
        // mutable buffer as the API requires; the environment block is
        // UTF-16 and doubly NUL-terminated, as the flag says. `startup` is
        // an extended structure, as its `cb` and the flag say, and its
        // attribute list is alive. Handles are inherited, but only the two
        // in the list. The program is named by its full path, so nothing is
        // searched for.
        let ok = unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                application.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_SUSPENDED
                    | CREATE_UNICODE_ENVIRONMENT
                    | DETACHED_PROCESS
                    | BELOW_NORMAL_PRIORITY_CLASS,
                environment.as_ptr().cast(),
                directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                (&raw const startup).cast(),
                &raw mut info,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        let process = owned(info.hProcess);
        let thread = owned(info.hThread);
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
/// matters here: the token's own access list names the user, and a
/// restricted token cannot open what is granted to the user in person,
/// itself included.
const CURRENT_PROCESS_TOKEN: HANDLE = -4isize as HANDLE;

/// The RID of the token's integrity level.
fn integrity_rid(token: HANDLE) -> Option<u32> {
    let mut buffer = [0u64; 16];
    let mut written = 0u32;
    // SAFETY: `buffer` is writable for the length passed and aligned for
    // any token structure; a handle that is not a token makes the call
    // fail.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &raw mut written,
        )
    };
    if ok == 0 {
        return None;
    }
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

/// Whether the token has a list of restricting SIDs.
fn has_restricting_sids(token: HANDLE) -> Option<bool> {
    let mut buffer = [0u64; 128];
    let mut written = 0u32;
    // SAFETY: as in `integrity_rid`.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenRestrictedSids,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            &raw mut written,
        )
    };
    if ok == 0 {
        return None;
    }
    // The answer is a TOKEN_GROUPS, which starts with the number of SIDs.
    Some(buffer[0] as u32 != 0)
}

/// On Windows the worker cannot take anything away from itself that
/// matters; it checks that its parent did, and refuses to run otherwise
/// (started by hand, or by something that is not the host).
pub(super) fn lockdown() -> Result<u16, LockdownError> {
    // The pseudo handle first; a real one where the system does not know
    // it (before Windows 8), which a restricted process may be refused.
    let opened;
    let token = if integrity_rid(CURRENT_PROCESS_TOKEN).is_some() {
        CURRENT_PROCESS_TOKEN
    } else {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: the pseudo handle of this process is always valid;
        // `token` is a valid place for the result.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) } == 0 {
            return Err(LockdownError("the process token cannot be read"));
        }
        opened = owned(token);
        opened.as_raw_handle()
    };
    match has_restricting_sids(token) {
        Some(true) => {}
        Some(false) => return Err(LockdownError("the process token is not restricted")),
        None => return Err(LockdownError("the token's restrictions cannot be read")),
    }
    if !integrity_rid(token).is_some_and(|rid| rid < RID_MEDIUM) {
        return Err(LockdownError("the process is not at low integrity"));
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
    let mut bits = restriction::FILES | restriction::PROCESSES;
    // SAFETY: the pseudo handle of this process.
    if unsafe { GetPriorityClass(GetCurrentProcess()) } == BELOW_NORMAL_PRIORITY_CLASS {
        bits |= restriction::PRIORITY;
    }
    Ok(bits)
}
