//! The engine host's own confinement on Windows.
//!
//! In this order, each step on its own (one that fails leaves the others):
//!
//! 1. **Privileges.** Every privilege of the process token is removed
//!    (`AdjustTokenPrivileges` with `SE_PRIVILEGE_REMOVED`) except
//!    `SeChangeNotifyPrivilege`. An ordinary user's token has five, most of
//!    them harmless; an elevated one has about two dozen, among them
//!    debugging any process, reading and writing any file past its access
//!    list, taking ownership, loading drivers and impersonating others. The
//!    host uses none of them: it impersonates its clients only at the
//!    identification level they open the pipe with, which needs no
//!    privilege, and it sets owners and labels only to itself and below.
//!    A removed privilege is gone from the token: no code in the process
//!    can enable it again. What stays is the token's groups: an elevated
//!    host is still in Administrators, and may still open what that group
//!    may (`docs/ipc-security.md`).
//! 2. **Standard handles that lead nowhere are forgotten**
//!    (`SetStdHandle(.., NULL)`), before the strict handle checks below make
//!    a write to one end the process. A program started without them can
//!    find handle values there that are not open in it; the standard
//!    library writes to a null one quietly.
//! 3. **Mitigation policies** (`SetProcessMitigationPolicy`), those of the
//!    worker's that a process can take at run time and that leave it able
//!    to start the worker: no legacy extension points; no images from
//!    remote shares or labelled low, and the system directory searched
//!    first; only images Microsoft signed (the host imports only Windows'
//!    own DLLs, and its program was mapped before); no dynamic code; strict
//!    handle checks, permanently. Not taken: the child-process policy (the
//!    host starts the worker) and the `win32k` lockdown (a process that has
//!    loaded `user32` cannot take it, and Windows' own DLLs load it).
//!
//! Then [`check`] reads each of them back, from inside, as the worker does
//! with its own: the result says what is in force, not what was asked.
//!
//! Every `unsafe` block is a call into the Windows API; each says what makes
//! it sound.

use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_NOT_ALL_ASSIGNED, GetHandleInformation, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LUID,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LookupPrivilegeNameW, SE_PRIVILEGE_REMOVED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TokenIntegrityLevel, TokenPrivileges, TokenStatistics,
};
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessMitigationPolicy, OpenProcess, OpenProcessToken,
    PROCESS_MITIGATION_POLICY, PROCESS_QUERY_INFORMATION, ProcessDynamicCodePolicy,
    ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy, ProcessSignaturePolicy,
    ProcessStrictHandleCheckPolicy, SetProcessMitigationPolicy,
};

use super::Protections;
use super::protection;
use crate::transport::windows::{last_error, owned};

/// `SeChangeNotifyPrivilege`, "bypass traverse checking": the privilege
/// the host keeps. Its LUID is fixed by Windows (`SE_CHANGE_NOTIFY_PRIVILEGE`,
/// 23, in the SDK's `wdm.h`), so it needs no lookup.
const CHANGE_NOTIFY: LUID = LUID {
    LowPart: 23,
    HighPart: 0,
};

/// The mitigation policies the host sets, in the order it sets them, each
/// with the flags it sets (each policy's structure is one 32-bit word of
/// flags; the names are the SDK's).
const POLICIES: [(PROCESS_MITIGATION_POLICY, u32); 5] = [
    // DisableExtensionPoints.
    (ProcessExtensionPointDisablePolicy, 0b1),
    // NoRemoteImages, NoLowMandatoryLabelImages, PreferSystem32Images.
    (ProcessImageLoadPolicy, 0b111),
    // MicrosoftSignedOnly.
    (ProcessSignaturePolicy, 0b1),
    // ProhibitDynamicCode, without AllowThreadOptOut or
    // AllowRemoteDowngrade.
    (ProcessDynamicCodePolicy, 0b1),
    // RaiseExceptionOnInvalidHandleReference,
    // HandleExceptionsPermanentlyEnabled. Last: from here on a mistake with
    // a handle ends the process.
    (ProcessStrictHandleCheckPolicy, 0b11),
];

/// Takes away what the host does not need, then checks what is in force.
pub(super) fn confine() -> Protections {
    // A failure shows in the check below; there is nothing else to do
    // about it.
    let _ = remove_privileges();
    forget_dead_standard_handles();
    for (policy, flags) in POLICIES {
        // SAFETY: `flags` is the policy's structure (one u32 word), alive
        // for the call, with its length.
        unsafe {
            SetProcessMitigationPolicy(
                policy,
                (&raw const flags).cast(),
                std::mem::size_of::<u32>(),
            );
        }
    }
    check(protection::WANTED)
}

/// What is in force for this process now, with `wanted` as what was asked.
fn check(wanted: u16) -> Protections {
    let mut held = 0;
    let mut privileges = u8::MAX;
    if let Ok(list) = own_token(TOKEN_QUERY).and_then(|token| privileges_of(raw(&token))) {
        privileges = u8::try_from(list.len()).unwrap_or(u8::MAX);
        if list.iter().all(is_change_notify) {
            held |= protection::PRIVILEGES;
        }
    }
    // SAFETY: the pseudo handle of this process, valid for any query.
    held |= policies_in_force(unsafe { GetCurrentProcess() });
    Protections {
        wanted,
        held,
        privileges,
    }
}

/// The bits of the mitigation policies in force for `process`, which must
/// have been opened with `PROCESS_QUERY_INFORMATION` (or be this process's
/// pseudo handle). A policy that cannot be read counts as not in force.
fn policies_in_force(process: HANDLE) -> u16 {
    let flags = |policy| mitigation_flags(process, policy).unwrap_or(0);
    let mut held = 0;
    // ProhibitDynamicCode, and neither of the ways around it.
    if flags(ProcessDynamicCodePolicy) & 0b111 == 0b001 {
        held |= protection::NO_DYNAMIC_CODE;
    }
    if flags(ProcessExtensionPointDisablePolicy) & 0b1 != 0 {
        held |= protection::NO_EXTENSION_POINTS;
    }
    let images = flags(ProcessImageLoadPolicy);
    if images & 0b001 != 0 {
        held |= protection::NO_REMOTE_IMAGES;
    }
    if images & 0b010 != 0 {
        held |= protection::NO_LOW_LABEL_IMAGES;
    }
    if images & 0b100 != 0 {
        held |= protection::SYSTEM32_FIRST;
    }
    if flags(ProcessStrictHandleCheckPolicy) & 0b11 == 0b11 {
        held |= protection::STRICT_HANDLES;
    }
    if flags(ProcessSignaturePolicy) & 0b1 != 0 {
        held |= protection::MICROSOFT_SIGNED_ONLY;
    }
    held
}

/// The flags of one mitigation policy of `process` (for the policies asked
/// about here, each structure is one 32-bit word of flags).
fn mitigation_flags(process: HANDLE, policy: PROCESS_MITIGATION_POLICY) -> Option<u32> {
    let mut flags = 0u32;
    // SAFETY: `process` is a live handle with query access (the callers'
    // promise); `flags` is writable for the length passed, the size of the
    // policy's structure.
    let ok = unsafe {
        GetProcessMitigationPolicy(
            process,
            policy,
            (&raw mut flags).cast(),
            std::mem::size_of::<u32>(),
        )
    };
    (ok != 0).then_some(flags)
}

/// The raw value of a handle this module owns, for a call.
fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle()
}

/// This process's token, opened for `access`.
fn own_token(access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: the pseudo handle of this process.
    token_of(unsafe { GetCurrentProcess() }, access)
}

/// The token of `process`, opened for `access`.
fn token_of(process: HANDLE, access: u32) -> io::Result<OwnedHandle> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `process` is a live process handle; `token` is a valid place
    // for the result, which `owned` closes.
    if unsafe { OpenProcessToken(process, access, &raw mut token) } == 0 {
        return Err(last_error());
    }
    Ok(owned(token))
}

/// Reads one class of information about `token` into a buffer of 32-bit
/// words, aligned for every token structure read here, of the size Windows
/// asks for.
fn token_words(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u32>> {
    let mut needed = 0u32;
    // SAFETY: asks for the size only: a null buffer of length 0.
    let ok = unsafe { GetTokenInformation(token, class, ptr::null_mut(), 0, &raw mut needed) };
    // SAFETY: GetLastError has no preconditions.
    if ok == 0 && unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return Err(last_error());
    }
    let mut words = vec![0u32; (needed as usize).div_ceil(4).max(1)];
    // SAFETY: `words` is writable for the length passed.
    let ok = unsafe {
        GetTokenInformation(
            token,
            class,
            words.as_mut_ptr().cast(),
            (words.len() * 4) as u32,
            &raw mut needed,
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    Ok(words)
}

/// The number of the logon session this process's token belongs to
/// ([`crate::logon`]).
pub(crate) fn logon_id() -> io::Result<u64> {
    let token = own_token(TOKEN_QUERY)?;
    let words = token_words(raw(&token), TokenStatistics)?;
    // A TOKEN_STATISTICS starts with two LUIDs, the token's own and the
    // logon session's (AuthenticationId), each LowPart, HighPart.
    match words[..] {
        [_, _, low, high, ..] => Ok(u64::from(high) << 32 | u64::from(low)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the token's statistics are shorter than their structure",
        )),
    }
}

/// The LUIDs of the privileges `token` has (enabled or not).
fn privileges_of(token: HANDLE) -> io::Result<Vec<LUID>> {
    let words = token_words(token, TokenPrivileges)?;
    // A TOKEN_PRIVILEGES: the count, then that many LUID_AND_ATTRIBUTES of
    // three words each (LowPart, HighPart, Attributes).
    let count = words[0] as usize;
    let entries = words.get(1..1 + 3 * count).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the token's list of privileges is shorter than its count",
        )
    })?;
    Ok(entries
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[low, high, _attributes]| LUID {
            LowPart: low,
            HighPart: high as i32,
        })
        .collect())
}

fn is_change_notify(luid: &LUID) -> bool {
    luid.LowPart == CHANGE_NOTIFY.LowPart && luid.HighPart == CHANGE_NOTIFY.HighPart
}

/// Removes every privilege but [`CHANGE_NOTIFY`] from this process's token.
fn remove_privileges() -> io::Result<()> {
    let token = own_token(TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES)?;
    let removed: Vec<LUID> = privileges_of(raw(&token))?
        .into_iter()
        .filter(|luid| !is_change_notify(luid))
        .collect();
    if removed.is_empty() {
        return Ok(());
    }
    // A TOKEN_PRIVILEGES, as `privileges_of` reads one.
    let mut words = Vec::with_capacity(1 + 3 * removed.len());
    words.push(removed.len() as u32);
    for luid in &removed {
        words.extend([luid.LowPart, luid.HighPart as u32, SE_PRIVILEGE_REMOVED]);
    }
    // SAFETY: `token` was opened with TOKEN_ADJUST_PRIVILEGES; `words` is a
    // TOKEN_PRIVILEGES of the length passed, aligned for it, alive for the
    // call; no previous state is asked for (null, 0, null).
    let ok = unsafe {
        AdjustTokenPrivileges(
            raw(&token),
            0,
            words.as_ptr().cast(),
            (words.len() * 4) as u32,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_error());
    }
    // Success can still mean that some were not changed.
    // SAFETY: GetLastError has no preconditions.
    if unsafe { GetLastError() } == ERROR_NOT_ALL_ASSIGNED {
        return Err(io::Error::from_raw_os_error(ERROR_NOT_ALL_ASSIGNED as i32));
    }
    Ok(())
}

/// Sets each standard handle that is not a handle of this process to null.
fn forget_dead_standard_handles() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetStdHandle only reads the process's parameters.
        let handle = unsafe { GetStdHandle(which) };
        if handle.is_null() {
            continue;
        }
        let mut flags = 0u32;
        // SAFETY: asks about a handle value without using the object;
        // strict handle checks are not on yet, so a value that is not open
        // gives an error. `flags` is valid for writes.
        let open = handle != INVALID_HANDLE_VALUE
            && unsafe { GetHandleInformation(handle, &raw mut flags) } != 0;
        if !open {
            // SAFETY: null is the documented "no handle".
            unsafe { SetStdHandle(which, ptr::null_mut()) };
        }
    }
}

/// What another process has given up, as seen from outside: for tests,
/// which compare it with what the process says of itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    /// The bits of [`protection`] in force, as [`Protections::held`].
    pub held: u16,
    /// The names of the privileges its token has (`SeChangeNotifyPrivilege`
    /// and the like), enabled or not.
    pub privileges: Vec<String>,
    /// The RID of its integrity level (0x2000 medium, 0x3000 high), if it
    /// could be read.
    pub integrity: Option<u32>,
    /// Whether it is in a job object, if that could be asked.
    pub in_job: Option<bool>,
}

/// Looks at the process `pid` from outside: its token's privileges and
/// integrity level, its mitigation policies, its job. Needs
/// `PROCESS_QUERY_INFORMATION` on the process and `TOKEN_QUERY` on its
/// token: a process of the same user at the same level or above has both.
pub fn inspect(pid: u32) -> io::Result<Inspection> {
    // SAFETY: OpenProcess has no preconditions; the handle, if any, is
    // owned and closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(last_error());
    }
    let process = owned(process);
    let token = token_of(raw(&process), TOKEN_QUERY)?;
    let luids = privileges_of(raw(&token))?;
    let mut held = policies_in_force(raw(&process));
    if luids.iter().all(is_change_notify) {
        held |= protection::PRIVILEGES;
    }
    let privileges = luids.iter().map(privilege_name).collect();
    let integrity = integrity_rid(raw(&token));
    let mut in_job = 0;
    // SAFETY: the process handle is live and has query access; a null
    // job handle asks about any job; `in_job` is valid for writes.
    let asked = unsafe { IsProcessInJob(raw(&process), ptr::null_mut(), &raw mut in_job) };
    let in_job = (asked != 0).then_some(in_job != 0);
    Ok(Inspection {
        held,
        privileges,
        integrity,
        in_job,
    })
}

/// The name of a privilege, or its LUID if Windows does not name it.
fn privilege_name(luid: &LUID) -> String {
    let mut name = [0u16; 64];
    let mut length = name.len() as u32;
    // SAFETY: a null system name is this machine; `name` is writable for
    // `length` characters, which the call sets to the length of the name.
    let ok = unsafe { LookupPrivilegeNameW(ptr::null(), luid, name.as_mut_ptr(), &raw mut length) };
    if ok == 0 {
        return format!("privilege {}:{}", luid.HighPart, luid.LowPart);
    }
    String::from_utf16_lossy(&name[..(length as usize).min(name.len())])
}

/// The RID of the integrity level of `token`.
fn integrity_rid(token: HANDLE) -> Option<u32> {
    let words = token_words(token, TokenIntegrityLevel).ok()?;
    // SAFETY: the buffer starts with a TOKEN_MANDATORY_LABEL whose SID
    // pointer points into the same buffer. An integrity SID has one
    // sub-authority, which follows the 8-byte SID header.
    unsafe {
        let sid = (*words.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        if sid.is_null() || *sid.cast::<u8>().add(1) != 1 {
            return None;
        }
        Some(sid.cast::<u8>().add(8).cast::<u32>().read_unaligned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_notify_is_told_apart_from_the_others() {
        assert!(is_change_notify(&CHANGE_NOTIFY));
        assert!(!is_change_notify(&LUID {
            LowPart: 20,
            HighPart: 0
        }));
        assert!(!is_change_notify(&LUID {
            LowPart: 23,
            HighPart: 1
        }));
    }

    /// The test process is not confined (that would last for all the tests
    /// in it), but it can look at itself: from inside and from outside, the
    /// same policies, and its own privileges by name.
    #[test]
    fn a_process_looks_the_same_from_inside_and_from_outside() {
        let inside = check(0);
        let outside = inspect(std::process::id()).unwrap();
        assert_eq!(inside.held, outside.held);
        assert_eq!(usize::from(inside.privileges), outside.privileges.len());
        // Everyone has it, and the CI runner's shell is elevated: high.
        assert!(
            outside
                .privileges
                .iter()
                .any(|name| name == "SeChangeNotifyPrivilege"),
            "{outside:?}"
        );
        assert!(
            outside.integrity.is_some_and(|rid| rid >= 0x2000),
            "{outside:?}"
        );
    }
}
