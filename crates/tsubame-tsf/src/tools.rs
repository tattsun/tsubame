//! Starting the settings program (`tsubame-settings.exe`): from the mode
//! button's menu, with Ctrl+F7, and once for the welcome.
//!
//! The windows are a program of their own; nothing of them is in this DLL
//! beyond starting it. Starting it is done like starting the host
//! (`crate::host`): the request goes to the process's thread pool, so the
//! DLL owns no thread and the application's thread does not wait while a
//! process is created.
//!
//! # From where
//!
//! Only from applications at the ordinary (medium) integrity level:
//!
//! * an **elevated** application would start the program elevated too. It
//!   would talk to the elevated host, which keeps no user data, so the
//!   user's dictionary would not be there, and it would be an elevated
//!   program with file dialogs that nobody asked to elevate;
//! * a **sandboxed** application (an AppContainer, low integrity, a
//!   restricted token) would start it inside the sandbox, where it may not
//!   use a host at all, and many sandboxes do not let a process be created;
//! * **system** processes (the sign-in screen) get nothing.
//!
//! In those the menu's items are greyed, with a line that says why, and
//! Ctrl+F7 is left to the application. The program is in the Start menu
//! as well. The same goes for the items of private mode, with its key, and
//! of the history in the suggestions ([`has_private_mode`]).
//!
//! # The selection
//!
//! Word registration opens with the text selected in the application. It
//! reaches the program through an anonymous pipe as its standard input,
//! never on the command line: command lines can be read by other programs
//! of the user and are recorded by process auditing. The read end of the
//! pipe is the only handle the program inherits (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`).

use core::ffi::c_void;
use core::ptr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use tsubame_ipc::transport::{IntegrityClass, integrity_class};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
};
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    PTP_CALLBACK_INSTANCE, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    TrySubmitThreadpoolCallback, UpdateProcThreadAttribute,
};

use crate::com::wide;
use crate::trace;
use crate::{guard, host};

/// The longest selection handed over, in UTF-16 units. The settings
/// program takes at most 64 characters as a word (`MAX_SELECTION_CHARS`
/// in tsubame-settings); this leaves room for the spaces around them that
/// it trims. A longer selection is no word, and is not read.
pub const MAX_SELECTION_UNITS: usize = 256;

/// The most the program reads from the pipe; see `read_selection` in
/// tsubame-settings.
const MAX_SELECTION_BYTES: usize = 1024;

/// Where the settings program records that the welcome was shown; it sets
/// the value (`crates/tsubame-settings/src/win/mod.rs`), this DLL only
/// reads it.
const WELCOME_KEY: &str = "Software\\tsubame";
const WELCOME_VALUE: &str = "WelcomeShown";

/// A window of the settings program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// The settings.
    Settings,
    /// Word registration.
    Word,
    /// The dictionary tool.
    Dictionary,
    /// The welcome after installation, which offers the import of another
    /// input method's dictionary. It shows itself once, and only while the
    /// user dictionary is empty.
    Welcome,
}

impl Tool {
    fn args(self, with_selection: bool) -> &'static [&'static str] {
        match self {
            Tool::Settings => &[],
            Tool::Word if with_selection => &["word", "--selection-from-stdin"],
            Tool::Word => &["word"],
            Tool::Dictionary => &["dictionary"],
            Tool::Welcome => &["first-run"],
        }
    }
}

/// Why the settings program cannot be started from this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// The application runs elevated.
    Elevated,
    /// The application is sandboxed, or a system process.
    Sandboxed,
    /// The program is not where it is installed (a copy of the DLL outside
    /// an installation, or the ARM64 build, which has no settings program).
    Missing,
}

/// Whether the settings program may be started from this process. Worked
/// out once.
pub fn availability() -> Result<(), Unavailable> {
    static AVAILABILITY: OnceLock<Result<(), Unavailable>> = OnceLock::new();
    *AVAILABILITY.get_or_init(|| {
        match integrity_class() {
            Ok(IntegrityClass::Normal) => {}
            Ok(IntegrityClass::Elevated) => return Err(Unavailable::Elevated),
            Ok(IntegrityClass::Sandboxed | IntegrityClass::System) | Err(_) => {
                return Err(Unavailable::Sandboxed);
            }
        }
        match host::install() {
            Some(install) if install.settings.is_file() => Ok(()),
            _ => Err(Unavailable::Missing),
        }
    })
}

/// Whether private mode, and the history in the suggestions, can be switched
/// from this process, and are shown in it: in ordinary programs. An elevated one talks to a host of its own,
/// which keeps nothing in any case, and a sandboxed one is not told
/// (`docs/ipc-security.md`).
pub fn has_private_mode() -> bool {
    matches!(availability(), Ok(()) | Err(Unavailable::Missing))
}

/// What the thread pool is handed.
struct Job {
    tool: Tool,
    selection: Option<String>,
}

/// Starts `tool`, with `selection` for word registration. Returns at once;
/// does nothing where the program may not be started.
pub fn open(tool: Tool, selection: Option<String>) {
    if availability().is_err() {
        return;
    }
    let job = Box::into_raw(Box::new(Job { tool, selection }));
    // SAFETY: the callback is a function of this DLL, which is never
    // unloaded once the text service has been used (see `dll::pin`). It
    // takes ownership of the job, which is handed over once.
    let queued = unsafe { TrySubmitThreadpoolCallback(Some(launch), job.cast(), ptr::null()) };
    if queued == 0 {
        // SAFETY: the job was not handed over; it is still ours.
        drop(unsafe { Box::from_raw(job) });
        trace::note("the settings program could not be queued", 0);
    }
}

/// Starts the welcome if it has not been shown for this user. Called on
/// activation; asks once per process.
pub fn offer_welcome() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if ASKED.swap(true, Ordering::Relaxed) || availability().is_err() || welcome_shown() {
        return;
    }
    open(Tool::Welcome, None);
}

/// Whether the settings program has recorded that the welcome was shown.
fn welcome_shown() -> bool {
    let key = wide(WELCOME_KEY);
    let name = wide(WELCOME_VALUE);
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated strings; a DWORD buffer with its size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    status == 0 && value != 0
}

/// Runs on a thread of the process's thread pool.
unsafe extern "system" fn launch(_instance: PTP_CALLBACK_INSTANCE, context: *mut c_void) {
    // SAFETY: `context` is the job boxed by `open`, handed over to this
    // call only.
    let job = unsafe { Box::from_raw(context.cast::<Job>()) };
    guard::run((), move || {
        let Some(install) = host::install() else {
            return;
        };
        match start(&install.settings, job.tool, job.selection.as_deref()) {
            Ok(()) => trace::note("the settings program was started", job.tool as i64),
            Err(error) => trace::note(
                "the settings program could not be started, error",
                i64::from(error.raw_os_error().unwrap_or(0)),
            ),
        }
    });
}

/// The command line: the program, quoted, and fixed words. Nothing that
/// came from the user is on it.
fn command_line(program: &Path, args: &[&str]) -> io::Result<Vec<u16>> {
    let path: Vec<u16> = program.as_os_str().encode_wide().collect();
    // A Windows path cannot hold a quotation mark; a NUL would end it.
    if path
        .iter()
        .any(|&unit| unit == u16::from(b'"') || unit == 0)
    {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut line = vec![u16::from(b'"')];
    line.extend(path);
    line.push(u16::from(b'"'));
    for arg in args {
        line.push(u16::from(b' '));
        line.extend(arg.encode_utf16());
    }
    line.push(0);
    Ok(line)
}

/// Closes a handle when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle was opened here and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// An attribute list that names the handles the new process inherits.
struct InheritList {
    /// Pointer-aligned storage for the opaque list.
    storage: Vec<usize>,
    /// The handles; the list points into this array, so it lives as long.
    handles: Box<[HANDLE; 1]>,
}

impl InheritList {
    fn new(handle: HANDLE) -> io::Result<InheritList> {
        let mut size = 0usize;
        // SAFETY: asks for the size only; fails with "insufficient buffer",
        // which is expected.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), 1, 0, &mut size) };
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: the storage is at least `size` bytes and pointer-aligned.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 1, 0, &mut size)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // From here on `drop` deletes the list.
        let mut list = InheritList {
            storage,
            handles: Box::new([handle]),
        };
        // SAFETY: the list was initialized above; the handle array lives as
        // long as the list (both are fields of `list`, and `drop` deletes
        // the list).
        let ok = unsafe {
            UpdateProcThreadAttribute(
                list.raw(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                list.handles.as_ptr().cast(),
                size_of::<[HANDLE; 1]>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(list)
    }

    fn raw(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for InheritList {
    fn drop(&mut self) {
        // SAFETY: the list was initialized in `new` and is deleted once.
        unsafe { DeleteProcThreadAttributeList(self.raw()) };
    }
}

/// Creates the process. With a selection, it gets a pipe as its standard
/// input with the selection in it, in UTF-8.
fn start(program: &Path, tool: Tool, selection: Option<&str>) -> io::Result<()> {
    let selection = selection
        .map(str::as_bytes)
        .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_SELECTION_BYTES);
    let mut line = command_line(program, tool.args(selection.is_some()))?;
    let application: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let directory: Option<Vec<u16>> = program
        .parent()
        .map(|dir| dir.as_os_str().encode_wide().chain([0]).collect());

    // The pipe: neither end is inheritable when it is made; the read end
    // becomes so, and the list below lets the program inherit it alone.
    let mut pipe = None;
    if selection.is_some() {
        let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: the out-pointers are valid; default security, which is
        // not inheritable.
        if unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 4096) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (read, write) = (Handle(read), Handle(write));
        // SAFETY: a handle just created here.
        if unsafe { SetHandleInformation(read.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let list = InheritList::new(read.0)?;
        pipe = Some((read, write, list));
    }

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOW>() as u32;
    let mut flags: PROCESS_CREATION_FLAGS = 0;
    if let Some((read, _, list)) = &mut pipe {
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = read.0;
        startup.lpAttributeList = list.raw();
        flags |= EXTENDED_STARTUPINFO_PRESENT;
    }
    let inherit = i32::from(pipe.is_some());

    let create = |flags: PROCESS_CREATION_FLAGS, line: &mut Vec<u16>| {
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: every string is NUL-terminated and outlives the call;
        // the command line is a mutable buffer as the API requires;
        // `startup` (with the attribute list it points to, when there is
        // one) and `info` are valid for the call. The program is named by
        // its full path, so nothing is searched for. Handles are inherited
        // only with the pipe, and then only those in the list.
        let ok = unsafe {
            CreateProcessW(
                application.as_ptr(),
                line.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                inherit,
                flags,
                ptr::null(),
                directory.as_ref().map_or(ptr::null(), |dir| dir.as_ptr()),
                &raw const startup.StartupInfo,
                &raw mut info,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        drop((Handle(info.hThread), Handle(info.hProcess)));
        Ok(())
    };
    // Out of the application's job if it has one and allows that, so that
    // the window stays when the application is closed; inside it if not.
    match create(flags | CREATE_BREAKAWAY_FROM_JOB, &mut line) {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            create(flags, &mut line)?;
        }
        other => other?,
    }

    if let (Some((read, write, list)), Some(bytes)) = (pipe, selection) {
        // The program has its copy of the read end; this one is closed so
        // that the program sees the end of the data once the write end is
        // closed too.
        drop((read, list));
        let mut written = 0u32;
        // SAFETY: the buffer is valid for its length (at most 1 KiB, which
        // the pipe's buffer holds, so the write does not wait for the
        // reader); `written` is valid for writes.
        unsafe {
            WriteFile(
                write.0,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                ptr::null_mut(),
            );
        }
        drop(write);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_has_the_program_quoted_and_fixed_words() {
        let line = command_line(
            Path::new(r"C:\Program Files\tsubame\tsubame-settings.exe"),
            Tool::Word.args(true),
        )
        .unwrap();
        assert_eq!(
            String::from_utf16(&line[..line.len() - 1]).unwrap(),
            r#""C:\Program Files\tsubame\tsubame-settings.exe" word --selection-from-stdin"#
        );
        assert!(command_line(Path::new("a\"b"), &[]).is_err());
        assert_eq!(Tool::Settings.args(true), [] as [&str; 0]);
        assert_eq!(Tool::Welcome.args(false), ["first-run"]);
    }
}
