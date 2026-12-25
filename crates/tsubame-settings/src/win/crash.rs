//! A note of how the program died, for `tsubame-settings-check`, which
//! names a file in `TSUBAME_SETTINGS_CRASH_NOTE` when it starts the
//! program. Without that variable nothing is set up and nothing is written,
//! and an elevated program ignores it (see [`install`]).
//!
//! A window procedure that faults (an access violation, a stack overflow)
//! ends the program with "an exception in a user callback" (0xC000041D),
//! which says nothing about where. The note has the exception, the module
//! and offset it happened at, and the stack: as modules and offsets, and
//! with function names and lines when the program's PDB is where the build
//! left it (as on the machine that built it). For a panic it has the
//! panic's message, which can quote the text the program was working on,
//! and the stack. The stacks hold addresses and names of functions, nothing
//! the user typed.

use core::ptr::null_mut;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use tsubame_ipc::transport::{IntegrityClass, integrity_class};
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    RtlCaptureStackBackTrace,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};

/// The variable that names the note's file.
pub const VARIABLE: &str = "TSUBAME_SETTINGS_CRASH_NOTE";

static NOTE: OnceLock<PathBuf> = OnceLock::new();
static NOTED: AtomicU32 = AtomicU32::new(0);

const ACCESS_VIOLATION: u32 = 0xC000_0005;
const STACK_OVERFLOW: u32 = 0xC000_00FD;

/// Exceptions that end a program unless something handles them. Others
/// (a debugger's, a C++ exception that a system DLL catches, a panic
/// that `catch_unwind` catches) are left alone.
const FATAL: [u32; 10] = [
    ACCESS_VIOLATION,
    STACK_OVERFLOW,
    0xC000_0006, // in-page error
    0xC000_001D, // illegal instruction
    0xC000_008C, // array bounds exceeded
    0xC000_0094, // integer division by zero
    0xC000_0095, // integer overflow
    0xC000_0096, // privileged instruction
    0xC000_0374, // heap corruption
    0xC000_041D, // an exception in a user callback
];

/// Whether a program at integrity class `class` honours the variable:
/// only an ordinary one. An elevated program inherits the user's
/// environment, which programs without its rights can set; it must not
/// write to a file that they name.
fn honoured(class: Option<IntegrityClass>) -> bool {
    class == Some(IntegrityClass::Normal)
}

/// Sets the note up if the variable names a file and this program runs as
/// an ordinary one (the checker runs it so).
pub fn install() {
    if !honoured(integrity_class().ok()) {
        return;
    }
    let Some(path) = std::env::var_os(VARIABLE) else {
        return;
    };
    if NOTE.set(PathBuf::from(path)).is_err() {
        return;
    }
    // SAFETY: a handler of the right type, which stays for the life of the
    // process.
    unsafe { AddVectoredExceptionHandler(1, Some(handler)) };
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(&format!(
            "panic: {info}\n{}\n",
            std::backtrace::Backtrace::force_capture()
        ));
        previous(info);
    }));
}

unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: Windows passes a valid record for the duration of the call.
    let record = unsafe { &*(*info).ExceptionRecord };
    let code = record.ExceptionCode as u32;
    if !FATAL.contains(&code) || NOTED.fetch_add(1, Ordering::Relaxed) >= 4 {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let mut text = format!(
        "exception {code:#010x} at {}\n",
        place(record.ExceptionAddress as usize)
    );
    if code == ACCESS_VIOLATION && record.NumberParameters >= 2 {
        let what = match record.ExceptionInformation[0] {
            0 => "reading",
            1 => "writing",
            8 => "executing",
            _ => "touching",
        };
        text += &format!("  while {what} {:#x}\n", record.ExceptionInformation[1]);
    }
    let mut frames = [null_mut(); 64];
    // SAFETY: room for as many frames as asked for.
    let count = unsafe {
        RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), null_mut())
    };
    for frame in &frames[..usize::from(count).min(frames.len())] {
        text += &format!("  {}\n", place(*frame as usize));
    }
    // After a stack overflow there is too little stack left to look up
    // names.
    if code != STACK_OVERFLOW {
        text += &format!("{}\n", std::backtrace::Backtrace::force_capture());
    }
    write(&text);
    EXCEPTION_CONTINUE_SEARCH
}

/// `module+offset` of an address.
fn place(address: usize) -> String {
    let mut module: HMODULE = null_mut();
    // SAFETY: a lookup of the module that holds an address; its handle is
    // not counted, and only used for its name below.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    } != 0;
    if !found {
        return format!("{address:#x}");
    }
    let mut name = [0u16; 260];
    // SAFETY: the buffer's length is given.
    let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) };
    let path = String::from_utf16_lossy(&name[..(length as usize).min(name.len())]);
    let file = path.rsplit('\\').next().unwrap_or(&path);
    format!("{file}+{:#x}", address.wrapping_sub(module as usize))
}

fn write(text: &str) {
    if let Some(path) = NOTE.get()
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::{IntegrityClass, honoured};

    #[test]
    fn only_an_ordinary_program_writes_a_note() {
        assert!(honoured(Some(IntegrityClass::Normal)));
        for class in [
            IntegrityClass::Elevated,
            IntegrityClass::System,
            IntegrityClass::Sandboxed,
        ] {
            assert!(!honoured(Some(class)), "{class:?}");
        }
        assert!(!honoured(None));
    }
}
