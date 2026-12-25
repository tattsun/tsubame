//! What the settings program the checker started was doing when it stopped
//! answering: the input method and the focus of its window's thread, every
//! thread's stack and wait chain, and a dump of its threads. The process
//! examined is the checker's own child; of other programs only the class and
//! title of the window in front are noted. Only Windows' own functions are
//! used (user32, the tool help snapshot, the wait chain traversal of
//! advapi32, dbghelp's stack walk and `MiniDumpWriteDump`): nothing is
//! downloaded and no other program is started.
//!
//! The wait chain says what a thread waits for when Windows knows it (a
//! message sent to another thread, a critical section, a mutex, an ALPC or
//! COM call, another thread or process) and who holds that. It does not know
//! Rust's own locks or a pipe's I/O; the stack shows those.
//!
//! The stacks name functions where dbghelp finds symbols: for tsubame's own
//! programs and DLLs where the build left their PDBs (as on the machine
//! that built them), for Windows' DLLs their exported names, which is
//! enough to tell a wait for a message from a wait for an object. No symbol
//! server is asked: the search path is set, not taken from the environment.

use core::ptr::{null, null_mut};
use std::fmt::Write as _;
use std::path::Path;

use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_WRITE, HANDLE, HWND, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::System::Diagnostics::Debug::{
    CloseThreadWaitChainSession, GetThreadWaitChain, MINIDUMP_TYPE, MiniDumpNormal,
    MiniDumpWithHandleData, MiniDumpWithThreadInfo, MiniDumpWriteDump, OpenThreadWaitChainSession,
    SYMOPT_DEFERRED_LOADS, SYMOPT_FAIL_CRITICAL_ERRORS, SYMOPT_LOAD_LINES, SYMOPT_NO_PROMPTS,
    SYMOPT_UNDNAME, SymCleanup, SymInitializeW, SymSetOptions, WAITCHAIN_NODE_INFO,
    WCT_MAX_NODE_COUNT, WCT_OUT_OF_PROC_COM_FLAG, WCT_OUT_OF_PROC_CS_FLAG, WCT_OUT_OF_PROC_FLAG,
    WctThreadType,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetThreadDescription, OpenProcess, OpenThread, PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION,
    PROCESS_VM_READ, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextW,
    GetWindowThreadProcessId, IsHungAppWindow,
};

/// tsubame's text service, as Windows loads it into a program.
const TEXT_SERVICE: &str = "tsubame_tsf.dll";
/// Frames written for each thread, at most.
#[cfg(target_arch = "x86_64")]
const FRAMES: usize = 48;

/// The thread that owns `window`, and its process.
pub fn thread_of(window: HWND) -> (u32, u32) {
    let mut pid = 0;
    // SAFETY: `pid` is valid for writing.
    let thread = unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (thread, pid)
}

/// The keyboard layout (input language) of `thread`: 0x04110411 while a
/// Japanese input method such as tsubame is selected, 0x04090409 for the
/// US keyboard.
pub fn layout_of(thread: u32) -> usize {
    // SAFETY: no pointers.
    unsafe { GetKeyboardLayout(thread) as usize }
}

/// Whether tsubame's text service is loaded in process `pid`. Windows
/// loads it when tsubame is selected for one of the process's threads; it
/// stays loaded after another input method is selected.
pub fn text_service_loaded(pid: u32) -> bool {
    modules(pid)
        .iter()
        .any(|module| module.name.eq_ignore_ascii_case(TEXT_SERVICE))
}

/// One line on the input method and the focus of the thread that owns
/// `window`: its keyboard layout, whether the text service is loaded, the
/// thread's active, focus and capture windows and its flags (in a menu, in
/// a move or size loop), whether Windows thinks the window hung, and which
/// window is in front.
pub fn input_and_focus(window: HWND) -> String {
    let (thread, pid) = thread_of(window);
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is valid for writing, with its size set.
    let known = unsafe { GetGUIThreadInfo(thread, &mut info) } != 0;
    // SAFETY: no pointers.
    let (hung, front) = unsafe { (IsHungAppWindow(window) != 0, GetForegroundWindow()) };
    let (_, front_pid) = thread_of(front);
    let mut line = format!(
        "keyboard layout {:08x}; {TEXT_SERVICE} loaded: {}; hung: {hung}",
        layout_of(thread),
        text_service_loaded(pid)
    );
    if known {
        let _ = write!(
            line,
            "; flags {:#x}; active {}; focus {}; capture {}; menu {}; move/size {}",
            info.flags,
            describe(info.hwndActive),
            describe(info.hwndFocus),
            describe(info.hwndCapture),
            describe(info.hwndMenuOwner),
            describe(info.hwndMoveSize)
        );
    } else {
        line.push_str("; no GUI thread information");
    }
    let _ = write!(
        line,
        "; in front {} of {}",
        describe(front),
        if front_pid == pid {
            "this program".to_string()
        } else {
            format!("process {front_pid}")
        }
    );
    line
}

/// A window as its class and title, or "none".
fn describe(window: HWND) -> String {
    if window.is_null() {
        return "none".into();
    }
    let mut class = [0u16; 128];
    let mut title = [0u16; 128];
    // SAFETY: the buffers are valid for writing their lengths. The title
    // of another process's window is read without sending it a message.
    let (class_len, title_len) = unsafe {
        (
            GetClassNameW(window, class.as_mut_ptr(), class.len() as i32),
            GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32),
        )
    };
    format!(
        "{:?} {:?} ({:#x})",
        String::from_utf16_lossy(&class[..class_len.max(0) as usize]),
        String::from_utf16_lossy(&title[..title_len.max(0) as usize]),
        window as usize
    )
}

// Where a module lies is only used to name addresses in stacks.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
struct Module {
    name: String,
    base: u64,
    size: u64,
}

/// The modules loaded in process `pid`.
fn modules(pid: u32) -> Vec<Module> {
    let mut found = Vec::new();
    // SAFETY: a snapshot of a process of this user; the entry is valid for
    // writing, with its size set; the handle is closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..core::mem::zeroed()
        };
        let mut more = Module32FirstW(snapshot, &mut entry) != 0;
        while more {
            let len = entry.szModule.iter().position(|&c| c == 0).unwrap_or(0);
            found.push(Module {
                name: String::from_utf16_lossy(&entry.szModule[..len]),
                base: entry.modBaseAddr as u64,
                size: u64::from(entry.modBaseSize),
            });
            more = Module32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// The threads of process `pid`.
fn threads(pid: u32) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: a snapshot of every thread; the entry is valid for writing,
    // with its size set; the handle is closed.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..core::mem::zeroed()
        };
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            if entry.th32OwnerProcessID == pid {
                found.push(entry.th32ThreadID);
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// Writes `<name>-stacks.txt`, every thread's stack with `first` (the
/// window's thread) first, and `<name>.dmp`, a dump of its threads, into
/// `out`, for process `pid`. Returns one line: the files written and the
/// top frames of `first`, the thread that stopped answering.
pub fn capture(pid: u32, first: u32, out: &Path, name: &str) -> String {
    capture_with(pid, first, out, name, true)
}

/// As [`capture`], without the dump.
pub fn capture_stacks(pid: u32, first: u32, out: &Path, name: &str) -> String {
    capture_with(pid, first, out, name, false)
}

fn capture_with(pid: u32, first: u32, out: &Path, name: &str, with_dump: bool) -> String {
    let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_DUP_HANDLE;
    // SAFETY: opens a process of this user (the checker's child).
    let process = unsafe { OpenProcess(access, 0, pid) };
    if process.is_null() {
        return format!(
            "could not open process {pid}: {}",
            std::io::Error::last_os_error()
        );
    }
    let stacks_path = out.join(format!("{name}-stacks.txt"));
    let (text, top) = stacks(process, pid, first);
    let stacks_written = std::fs::write(&stacks_path, text).is_ok();
    let dump_path = out.join(format!("{name}.dmp"));
    let dumped = if with_dump {
        dump(process, pid, &dump_path).map(Some)
    } else {
        Ok(None)
    };
    // SAFETY: the handle was opened above.
    unsafe { CloseHandle(process) };
    format!(
        "{}{}; the window thread: {}",
        if stacks_written {
            format!("stacks in {}", file_name(&stacks_path))
        } else {
            "no stacks written".into()
        },
        match dumped {
            Ok(Some(())) => format!(", a dump in {}", file_name(&dump_path)),
            Ok(None) => String::new(),
            Err(error) => format!(", no dump ({error})"),
        },
        top
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Every thread's stack as text, and the first few frames of `first` on
/// one line.
fn stacks(process: HANDLE, pid: u32, first: u32) -> (String, String) {
    let loaded = modules(pid);
    let mut ids = threads(pid);
    ids.sort_by_key(|&id| id != first);
    let mut text = String::new();
    let mut top = String::from("not found");
    // SAFETY: symbols for a process this checker opened; no symbol server
    // (the search path is the current directory, and dbghelp also looks at
    // the PDB paths recorded in the modules).
    unsafe {
        SymSetOptions(
            SYMOPT_UNDNAME
                | SYMOPT_DEFERRED_LOADS
                | SYMOPT_LOAD_LINES
                | SYMOPT_FAIL_CRITICAL_ERRORS
                | SYMOPT_NO_PROMPTS,
        );
        let search: Vec<u16> = ".\0".encode_utf16().collect();
        SymInitializeW(process, search.as_ptr(), 1);
    }
    for id in ids {
        let frames = walk(process, id, &loaded);
        let description = thread_description(id);
        let chain = wait_chain(id);
        let _ = writeln!(
            text,
            "thread {id}{}{}:\n  waits: {chain}",
            if id == first {
                " (the window's thread)"
            } else {
                ""
            },
            description.map(|d| format!(" {d:?}")).unwrap_or_default()
        );
        match &frames {
            Ok(frames) => {
                for (number, frame) in frames.iter().enumerate() {
                    let _ = writeln!(text, "  {number:2} {frame}");
                }
                if id == first {
                    top = format!(
                        "waits: {chain}; {}",
                        frames
                            .iter()
                            .take(8)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" < ")
                    );
                }
            }
            Err(error) => {
                let _ = writeln!(text, "  no stack: {error}");
            }
        }
        text.push('\n');
    }
    // SAFETY: as SymInitializeW above.
    unsafe { SymCleanup(process) };
    (text, top)
}

/// What thread `id` waits for, as Windows' wait chain traversal sees it:
/// each object and thread of the chain, and whether it is a cycle.
fn wait_chain(id: u32) -> String {
    // SAFETY: a synchronous session, closed below; the nodes are valid for
    // writing `count` of them.
    unsafe {
        let session = OpenThreadWaitChainSession(0, None);
        if session.is_null() {
            return format!("no session ({})", std::io::Error::last_os_error());
        }
        let mut nodes = [WAITCHAIN_NODE_INFO::default(); WCT_MAX_NODE_COUNT as usize];
        let mut count = WCT_MAX_NODE_COUNT;
        let mut cycle = 0;
        let ok = GetThreadWaitChain(
            session,
            0,
            WCT_OUT_OF_PROC_FLAG | WCT_OUT_OF_PROC_COM_FLAG | WCT_OUT_OF_PROC_CS_FLAG,
            id,
            &mut count,
            nodes.as_mut_ptr(),
            &mut cycle,
        ) != 0;
        let error = std::io::Error::last_os_error();
        CloseThreadWaitChainSession(session);
        if !ok {
            return format!("unknown ({error})");
        }
        let chain = nodes[..(count as usize).min(nodes.len())]
            .iter()
            .map(describe_node)
            .collect::<Vec<_>>()
            .join(" -> ");
        if cycle != 0 {
            format!("{chain} (a cycle: a deadlock)")
        } else {
            chain
        }
    }
}

fn describe_node(node: &WAITCHAIN_NODE_INFO) -> String {
    let status = match node.ObjectStatus {
        1 => "no access",
        2 => "running",
        3 => "blocked",
        4 | 5 => "process only",
        6 => "owned",
        7 => "not owned",
        8 => "abandoned",
        10 => "error",
        _ => "unknown",
    };
    if node.ObjectType == WctThreadType {
        // SAFETY: a thread's node holds the thread variant.
        let thread = unsafe { node.Anonymous.ThreadObject };
        return format!(
            "thread {} of process {} ({status}, wait time {})",
            thread.ThreadId, thread.ProcessId, thread.WaitTime
        );
    }
    let kind = match node.ObjectType {
        1 => "critical section",
        2 => "a message sent to another thread",
        3 => "mutex",
        4 => "ALPC",
        5 => "COM call",
        6 => "thread",
        7 => "process",
        9 => "COM activation",
        11 => "socket I/O",
        12 => "SMB I/O",
        _ => "unknown object",
    };
    // SAFETY: every other node holds the lock variant.
    let lock = unsafe { node.Anonymous.LockObject };
    let len = lock.ObjectName.iter().position(|&c| c == 0).unwrap_or(0);
    let name = String::from_utf16_lossy(&lock.ObjectName[..len]);
    if name.is_empty() {
        format!("{kind} ({status})")
    } else {
        format!("{kind} {name:?} ({status})")
    }
}

fn thread_description(id: u32) -> Option<String> {
    // SAFETY: a thread of this user's process; the description Windows
    // allocates is copied, then freed with LocalFree as the function asks.
    unsafe {
        let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id);
        if thread.is_null() {
            return None;
        }
        let mut text: *mut u16 = null_mut();
        let ok = GetThreadDescription(thread, &mut text) >= 0 && !text.is_null();
        CloseHandle(thread);
        if !ok {
            return None;
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let description = String::from_utf16_lossy(core::slice::from_raw_parts(text, len));
        windows_sys::Win32::Foundation::LocalFree(text.cast());
        (!description.is_empty()).then_some(description)
    }
}

/// Stacks are read by the x64 checker, the one CI runs; the others say so.
#[cfg(not(target_arch = "x86_64"))]
fn walk(_: HANDLE, _: u32, _: &[Module]) -> Result<Vec<String>, String> {
    Err("stacks are read by the x64 checker only".into())
}

#[cfg(target_arch = "x86_64")]
use x64::walk;

#[cfg(target_arch = "x86_64")]
mod x64 {
    use core::ffi::c_void;
    use std::fmt::Write as _;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddrModeFlat, CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, IMAGEHLP_LINEW64,
        STACKFRAME64, SYMBOL_INFOW, StackWalk64, SymFromAddrW, SymFunctionTableAccess64,
        SymGetLineFromAddrW64, SymGetModuleBase64,
    };
    use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_AMD64;
    use windows_sys::Win32::System::Threading::{
        OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
        THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
    };

    use super::{FRAMES, Module};

    /// `GetThreadContext` wants the structure on a 16-byte boundary on x64.
    #[repr(C, align(16))]
    struct Context(CONTEXT);

    /// The frames of thread `id`, suspended while they are read.
    pub(super) fn walk(process: HANDLE, id: u32, loaded: &[Module]) -> Result<Vec<String>, String> {
        // SAFETY: a thread of the opened process, suspended for the walk and
        // resumed after it; the context and the frame are valid for the calls.
        unsafe {
            let thread = OpenThread(
                THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION,
                0,
                id,
            );
            if thread.is_null() {
                return Err(format!("not opened: {}", std::io::Error::last_os_error()));
            }
            if SuspendThread(thread) == u32::MAX {
                let error = std::io::Error::last_os_error();
                CloseHandle(thread);
                return Err(format!("not suspended: {error}"));
            }
            let mut context = Context(core::mem::zeroed());
            context.0.ContextFlags = CONTEXT_FULL_AMD64;
            let result = if GetThreadContext(thread, &mut context.0) == 0 {
                Err(format!("no context: {}", std::io::Error::last_os_error()))
            } else {
                let mut frame: STACKFRAME64 = core::mem::zeroed();
                frame.AddrPC.Offset = context.0.Rip;
                frame.AddrPC.Mode = AddrModeFlat;
                frame.AddrFrame.Offset = context.0.Rbp;
                frame.AddrFrame.Mode = AddrModeFlat;
                frame.AddrStack.Offset = context.0.Rsp;
                frame.AddrStack.Mode = AddrModeFlat;
                let mut frames = Vec::new();
                while frames.len() < FRAMES
                    && StackWalk64(
                        u32::from(IMAGE_FILE_MACHINE_AMD64),
                        process,
                        thread,
                        &mut frame,
                        (&raw mut context.0).cast::<c_void>(),
                        None,
                        Some(SymFunctionTableAccess64),
                        Some(SymGetModuleBase64),
                        None,
                    ) != 0
                    && frame.AddrPC.Offset != 0
                {
                    frames.push(symbol(process, frame.AddrPC.Offset, loaded));
                }
                Ok(frames)
            };
            ResumeThread(thread);
            CloseHandle(thread);
            result
        }
    }

    /// An address as module!function+offset (file:line) where dbghelp knows
    /// them, or module+offset.
    fn symbol(process: HANDLE, address: u64, loaded: &[Module]) -> String {
        let module = loaded
            .iter()
            .find(|m| address >= m.base && address < m.base + m.size);
        let mut text = match module {
            Some(m) => format!("{}+{:#x}", m.name, address - m.base),
            None => format!("{address:#x}"),
        };
        const MAX_NAME: usize = 256;
        // SYMBOL_INFOW ends in the name; room for MAX_NAME characters after it.
        #[repr(C)]
        struct Symbol {
            info: SYMBOL_INFOW,
            rest: [u16; MAX_NAME],
        }
        // SAFETY: the structures are valid for writing, with their sizes set;
        // dbghelp writes at most MaxNameLen characters of the name.
        unsafe {
            let mut found: Symbol = core::mem::zeroed();
            found.info.SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
            found.info.MaxNameLen = MAX_NAME as u32;
            let mut displacement = 0u64;
            if SymFromAddrW(process, address, &mut displacement, &mut found.info) != 0 {
                let len = (found.info.NameLen as usize).min(MAX_NAME);
                let name = core::slice::from_raw_parts(found.info.Name.as_ptr(), len);
                let module_name = module.map_or("?", |m| m.name.as_str());
                text = format!(
                    "{module_name}!{}+{displacement:#x}",
                    String::from_utf16_lossy(name)
                );
            }
            let mut line = IMAGEHLP_LINEW64 {
                SizeOfStruct: size_of::<IMAGEHLP_LINEW64>() as u32,
                ..Default::default()
            };
            let mut from_line = 0u32;
            if SymGetLineFromAddrW64(process, address, &mut from_line, &mut line) != 0
                && !line.FileName.is_null()
            {
                let len = (0..).take_while(|&i| *line.FileName.add(i) != 0).count();
                let file =
                    String::from_utf16_lossy(core::slice::from_raw_parts(line.FileName, len));
                let short = file.rsplit(['\\', '/']).take(2).collect::<Vec<_>>();
                let _ = write!(
                    text,
                    " ({}:{})",
                    short.into_iter().rev().collect::<Vec<_>>().join("/"),
                    line.LineNumber
                );
            }
        }
        text
    }
}

/// A dump of the process's threads, for a debugger: each thread's
/// registers and stack memory (enough to walk its stack), the list of the
/// modules loaded, the handles (what a thread waits on) and the threads'
/// times (how long each has waited). Nothing else of the program's memory:
/// not its heap, not what the stacks point to, and not the process's
/// parameters (`MiniDumpWithProcessThreadData`), which hold its
/// environment block: on CI the dump goes into the run's artifacts, which
/// anyone can download. The program's environment is also kept to a few
/// named variables (`check/environment.rs`).
fn dump(process: HANDLE, pid: u32, path: &Path) -> Result<(), String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let kind: MINIDUMP_TYPE = MiniDumpNormal | MiniDumpWithHandleData | MiniDumpWithThreadInfo;
    // SAFETY: the path is NUL-terminated; the file handle is closed; the
    // process was opened with the access MiniDumpWriteDump needs.
    unsafe {
        let file = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        if file == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let ok = MiniDumpWriteDump(process, pid, file, kind, null(), null(), null()) != 0;
        let error = std::io::Error::last_os_error();
        CloseHandle(file);
        if ok { Ok(()) } else { Err(error.to_string()) }
    }
}
