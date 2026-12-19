//! The text service in a program that runs in strict mode (TSU-100): with
//! strict Control Flow Guard, which loads no program or DLL built without
//! it, and, where the machine has them, strict shadow stacks, under which
//! every shadow stack violation ends the process. Browsers and other
//! hardened programs start some of their processes like that, and the text
//! service's DLL is loaded into each process the user types in.
//!
//! `strict` starts this program again twice, each time with mitigation
//! policies, and reports what the two report:
//!
//! * `strict-load`, a process without a window, with those policies and,
//!   where there are shadow stacks, the one that refuses every DLL not
//!   marked compatible with them (/CETCOMPAT). It checks that the policies
//!   are in force, that two control DLLs are refused (one built without
//!   Control Flow Guard, one without /CETCOMPAT), and that the text
//!   service's DLL, as Windows registered it, is loaded.
//! * `strict-child`, with strict Control Flow Guard and strict shadow
//!   stacks, without that last policy. It checks that they are in force and
//!   that the DLL without Control Flow Guard is refused, then selects
//!   tsubame and types through it in a rich edit control and a plain edit
//!   control, the candidate window open. Learning and live conversion are
//!   switched off while it types and put back after, as `run` does. Before
//!   it types it also looks at the engine host its text service reached:
//!   confined as the host confines itself, with Control Flow Guard and,
//!   where there are shadow stacks, them.
//!
//! No program the user types in can refuse DLLs without /CETCOMPAT, on the
//! Windows the runners have (Server 2025, build 26100): when a process
//! first shows a window, Windows' text input framework
//! (textinputframework.dll) loads CoreUIComponents.dll, which is not
//! marked, and a process with that policy ends there with exit code 0x675
//! (ERROR_FAIL_FAST_EXCEPTION). Hence the two processes.

use core::ptr::{null, null_mut};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tsubame_ipc::confine::protection;
use tsubame_ipc::inline::{InlineClient, InlineOptions};
use tsubame_ipc::settings::LIVE;
use tsubame_ipc::transport::Endpoint;
use tsubame_tsf::com::{HWND, WPARAM, wide};
use tsubame_tsf::guids::{CLSID_TSUBAME_TEXT, DLL_NAME};
use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, WAIT_OBJECT_0};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, GetProcessMitigationPolicy, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY, PROCESS_QUERY_INFORMATION,
    ProcessControlFlowGuardPolicy, ProcessUserShadowStackPolicy, STARTUPINFOEXW, STARTUPINFOW,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

use super::{
    EM_SETEDITSTYLE, ES_MULTILINE, Framework, SES_USECTF, children_stay_in_job, counter,
    diagnostic, finish, integrity_level, live_settings, live_switch, new_probe, press, pump,
    select_tsubame, set_learning, set_live, take_foreground, type_text, user_data, wait_for,
};

// The process creation mitigation policies the child starts with
// (UpdateProcThreadAttribute, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY: two
// 64-bit words). The first word:
/// PROCESS_CREATION_MITIGATION_POLICY_CONTROL_FLOW_GUARD_ALWAYS_ON.
const CONTROL_FLOW_GUARD_ALWAYS_ON: u64 = 1 << 40;
// The second:
/// PROCESS_CREATION_MITIGATION_POLICY2_STRICT_CONTROL_FLOW_GUARD_ALWAYS_ON:
/// a program or DLL built without Control Flow Guard is not loaded.
const STRICT_CONTROL_FLOW_GUARD_ALWAYS_ON: u64 = 1 << 8;
/// PROCESS_CREATION_MITIGATION_POLICY2_CET_USER_SHADOW_STACKS_STRICT_MODE:
/// every shadow stack violation ends the process, in any module (in the
/// default, compatibility mode, only in modules marked /CETCOMPAT).
const CET_USER_SHADOW_STACKS_STRICT_MODE: u64 = 3 << 28;
/// PROCESS_CREATION_MITIGATION_POLICY2_BLOCK_NON_CET_BINARIES_ALWAYS_ON:
/// a DLL not marked /CETCOMPAT is not loaded. For `strict-load` only: a
/// process with it cannot show a window (see the top of this file).
const BLOCK_NON_CET_BINARIES_ALWAYS_ON: u64 = 1 << 36;
/// What a process that ends that way exits with (ERROR_FAIL_FAST_EXCEPTION).
const FAIL_FAST_EXIT: u32 = 0x675;

// What GetProcessMitigationPolicy says, as the bits of the first (and only)
// word of each structure.
/// PROCESS_MITIGATION_CONTROL_FLOW_GUARD_POLICY: EnableControlFlowGuard.
const CFG_ENABLED: u32 = 1 << 0;
/// ... StrictMode.
const CFG_STRICT: u32 = 1 << 2;
/// PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY: EnableUserShadowStack.
const SHADOW_STACK_ENABLED: u32 = 1 << 0;
/// ... EnableUserShadowStackStrictMode.
const SHADOW_STACK_STRICT: u32 = 1 << 4;
/// ... BlockNonCetBinaries.
const SHADOW_STACK_BLOCKS_OTHERS: u32 = 1 << 5;

/// The control DLLs, in the directory given with `--controls`: built
/// without Control Flow Guard, and with it but without /CETCOMPAT
/// (windows.yml, "Build the hardening control DLLs").
const CONTROL_WITHOUT_GUARD: &str = "no-guard.dll";
const CONTROL_WITHOUT_CET: &str = "no-cet.dll";

/// Whether Windows can give this kind of process user-mode shadow stacks
/// (IsUserCetAvailableInEnvironment, Windows 10 2004 and later: looked up,
/// not imported, so that the probe still starts on an older Windows), and
/// what that answer was.
fn shadow_stacks_available() -> (bool, String) {
    type Available = unsafe extern "system" fn(u32) -> i32;
    // SAFETY: the names are NUL-terminated; the function has this
    // signature (USER_CET_ENVIRONMENT_WIN32_PROCESS is 0).
    unsafe {
        let kernel32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        let Some(function) =
            GetProcAddress(kernel32, c"IsUserCetAvailableInEnvironment".as_ptr().cast())
        else {
            return (
                false,
                "this Windows has no IsUserCetAvailableInEnvironment (older than 10 2004)".into(),
            );
        };
        let available: Available = core::mem::transmute(function);
        let yes = available(0) != 0;
        (
            yes,
            format!("IsUserCetAvailableInEnvironment(WIN32_PROCESS) = {yes}"),
        )
    }
}

/// Whether the processor says it has shadow stacks (CPUID leaf 7, ECX bit
/// 7, CET_SS); `None` where there is no such question.
fn processor_has_shadow_stacks() -> Option<bool> {
    #[cfg(target_arch = "x86")]
    use core::arch::x86::{__cpuid, __cpuid_count};
    #[cfg(target_arch = "x86_64")]
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    {
        if __cpuid(0).eax < 7 {
            return Some(false);
        }
        Some(__cpuid_count(7, 0).ecx & (1 << 7) != 0)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    None
}

/// The first word of a mitigation policy of this process, as Windows
/// reports it.
fn mitigation(policy: PROCESS_MITIGATION_POLICY) -> Option<u32> {
    let mut flags = 0u32;
    // SAFETY: both policies read here are a structure of one 32-bit word
    // of bit fields, which `flags` is.
    let ok = unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            policy,
            (&raw mut flags).cast(),
            size_of::<u32>(),
        )
    };
    (ok != 0).then_some(flags)
}

/// The orchestrator: starts `strict-child` with the strict policies and
/// passes on its exit code. Without `controls` (a tester's machine has no
/// control DLLs) the child does not check that DLLs are refused, and says
/// so.
pub fn strict(controls: Option<&Path>, expect_medium: bool) -> i32 {
    let integrity = integrity_level();
    let mut failed = false;
    let mut check = |name: &str, ok: bool, detail: String| {
        if ok {
            println!("probe: ok      strict/{name}: {detail}");
        } else {
            println!("probe: FAILED  strict/{name}: {detail}");
            failed = true;
        }
    };
    check(
        "setup-integrity",
        !expect_medium || integrity == Some(0x2000),
        format!(
            "the orchestrator runs at integrity level {}",
            integrity.map_or("unknown".into(), |level| format!("{level:#x}"))
        ),
    );
    if let Some(controls) = controls {
        let there = [CONTROL_WITHOUT_GUARD, CONTROL_WITHOUT_CET]
            .iter()
            .all(|name| controls.join(name).is_file());
        check(
            "setup-controls",
            there,
            format!(
                "the control DLLs {CONTROL_WITHOUT_GUARD} and {CONTROL_WITHOUT_CET} are in {}",
                controls.display()
            ),
        );
    }
    let (cet, why) = shadow_stacks_available();
    let processor = processor_has_shadow_stacks();
    if cet {
        println!(
            "probe: note    strict/shadow-stacks: available ({why}; the processor's CPUID: \
             {processor:?}): the DLL is loaded in a process with strict shadow stacks that \
             refuse DLLs not marked /CETCOMPAT, and types in one with strict shadow stacks"
        );
    } else {
        println!(
            "probe: note    strict/shadow-stacks: SKIPPED, this machine cannot give a process \
             shadow stacks ({why}; the processor's CPUID says CET_SS: {processor:?}): the \
             processes run with strict Control Flow Guard only"
        );
    }
    if failed {
        return 1;
    }
    let Ok(exe) = std::env::current_exe() else {
        return 2;
    };
    let arguments = format!(
        "{} \"{}\"",
        if cet { "on" } else { "off" },
        // A backslash before the closing quote would quote it.
        controls.map_or("-".into(), |controls| controls
            .display()
            .to_string()
            .trim_end_matches('\\')
            .to_string())
    );
    let strict = [
        CONTROL_FLOW_GUARD_ALWAYS_ON,
        STRICT_CONTROL_FLOW_GUARD_ALWAYS_ON
            | if cet {
                CET_USER_SHADOW_STACKS_STRICT_MODE
            } else {
                0
            },
    ];
    let mut refusing = strict;
    if cet {
        refusing[1] |= BLOCK_NON_CET_BINARIES_ALWAYS_ON;
    }
    let loaded = child(
        "strict/load-child",
        &format!("\"{}\" strict-load {arguments}", exe.display()),
        &refusing,
    );
    let typed = child(
        "strict/child",
        &format!("\"{}\" strict-child {arguments}", exe.display()),
        &strict,
    );
    i32::from(loaded != 0 || typed != 0)
}

/// Runs `command` with `policies`, says so, and passes on its exit code; a
/// failure under `name` if the process ended without saying what failed.
fn child(name: &str, command: &str, policies: &[u64; 2]) -> i32 {
    println!(
        "probe: starting the probe again with the mitigation policies {:#018x} {:#018x}",
        policies[0], policies[1]
    );
    match run_with_policies(command, policies) {
        Ok(0) => 0,
        // Its own lines say what failed.
        Ok(1) => 1,
        Ok(code) => {
            println!(
                "probe: FAILED  {name}: the process in strict mode exited with {code:#x}{}",
                match code {
                    // Control Flow Guard and shadow stacks end a process
                    // with a fail-fast exit.
                    0xC000_0409 => " (STATUS_STACK_BUFFER_OVERRUN: a fail-fast exit)",
                    FAIL_FAST_EXIT => " (ERROR_FAIL_FAST_EXCEPTION: a fail-fast exit)",
                    _ => "",
                }
            );
            1
        }
        Err(reason) => {
            println!("probe: FAILED  {name}: {reason}");
            1
        }
    }
}

/// Starts `command` with the two words of process creation mitigation
/// policies `policies`, with this process's standard handles, and returns
/// its exit code.
fn run_with_policies(command: &str, policies: &[u64; 2]) -> Result<u32, String> {
    let mut command = wide(command);
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every pointer passed points to a live local of the right type
    // that outlives the call (the policies outlive the attribute list); the
    // attribute list lives in an 8-byte aligned buffer of the size the
    // system asked for, is initialized before use and deleted after it;
    // the process handles are closed exactly once.
    unsafe {
        let mut size = 0usize;
        InitializeProcThreadAttributeList(core::ptr::null_mut(), 1, 0, &mut size);
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let list: LPPROC_THREAD_ATTRIBUTE_LIST = buffer.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            return Err(format!(
                "the process attributes: {}",
                std::io::Error::last_os_error()
            ));
        }
        if UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY as usize,
            policies.as_ptr().cast(),
            size_of::<[u64; 2]>(),
            core::ptr::null_mut(),
            null(),
        ) == 0
        {
            let error = std::io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            return Err(format!("the mitigation policies: {error}"));
        }
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                ..Default::default()
            },
            lpAttributeList: list,
        };
        let created = CreateProcessW(
            null(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT,
            null(),
            null(),
            &startup.StartupInfo,
            &mut info,
        );
        let error = std::io::Error::last_os_error();
        DeleteProcThreadAttributeList(list);
        if created == 0 {
            return Err(format!(
                "the process could not be started in strict mode: {error}"
            ));
        }
        let finished = WaitForSingleObject(info.hProcess, 300_000) == WAIT_OBJECT_0;
        if !finished {
            TerminateProcess(info.hProcess, 1);
            WaitForSingleObject(info.hProcess, 10_000);
        }
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
        if finished {
            Ok(code)
        } else {
            Err("the process in strict mode did not finish in five minutes".into())
        }
    }
}

/// Loads `path` and unloads it again; the error if Windows refused it.
fn load(path: &Path) -> Result<(), std::io::Error> {
    // SAFETY: the path is NUL-terminated; a module that was loaded is
    // freed once. The control DLLs do nothing when loaded but what Rust's
    // runtime does.
    unsafe {
        let module = LoadLibraryW(wide(&path.to_string_lossy()).as_ptr());
        if module.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        FreeLibrary(module);
        Ok(())
    }
}

/// The process without a window, which refuses DLLs not marked /CETCOMPAT
/// where there are shadow stacks: checks that the policies are in force,
/// that the control DLLs are refused, and that the text service's DLL is
/// loaded. `controls` is the directory of the control DLLs, if any.
pub fn strict_load(cet: bool, controls: Option<&Path>) -> i32 {
    let mut failed = false;
    let mut check = |name: &str, ok: bool, detail: String| {
        if ok {
            println!("probe: ok      strict/{name}: {detail}");
        } else {
            println!("probe: FAILED  strict/{name}: {detail}");
            failed = true;
        }
    };
    let guard = mitigation(ProcessControlFlowGuardPolicy);
    check(
        "load-control-flow-guard",
        guard.is_some_and(|flags| flags & CFG_ENABLED != 0 && flags & CFG_STRICT != 0),
        format!(
            "Control Flow Guard is on, in strict mode: the policy's flags {}",
            guard.map_or("unknown".into(), |flags| format!("{flags:#x}"))
        ),
    );
    let stacks = mitigation(ProcessUserShadowStackPolicy);
    let detail = format!(
        "the shadow stack policy's flags {} (asked for: {})",
        stacks.map_or("unknown".into(), |flags| format!("{flags:#x}")),
        if cet {
            "strict, refusing DLLs not marked /CETCOMPAT"
        } else {
            "nothing"
        }
    );
    if cet {
        let wanted = SHADOW_STACK_ENABLED | SHADOW_STACK_STRICT | SHADOW_STACK_BLOCKS_OTHERS;
        check(
            "load-shadow-stacks",
            stacks.is_some_and(|flags| flags & wanted == wanted),
            detail,
        );
    } else {
        println!("probe: note    strict/load-shadow-stacks: SKIPPED: {detail}");
    }

    // The checks can fail: a DLL without what the policies ask for is
    // refused. The one with Control Flow Guard and without /CETCOMPAT is
    // loaded where there are no shadow stacks, which shows that the first
    // one was refused for what it lacks.
    if let Some(controls) = controls {
        let without_guard = load(&controls.join(CONTROL_WITHOUT_GUARD));
        check(
            "load-refuses-without-guard",
            without_guard.is_err(),
            format!(
                "{CONTROL_WITHOUT_GUARD}, built without Control Flow Guard: {}",
                describe(&without_guard)
            ),
        );
        let without_cet = load(&controls.join(CONTROL_WITHOUT_CET));
        check(
            "load-refuses-without-cet",
            without_cet.is_err() == cet,
            format!(
                "{CONTROL_WITHOUT_CET}, built with Control Flow Guard and without /CETCOMPAT: \
                 {} (expected: {})",
                describe(&without_cet),
                if cet { "refused" } else { "loaded" }
            ),
        );
    } else {
        println!(
            "probe: note    strict/load-controls: no control DLLs given (--controls): whether \
             DLLs without the hardening are refused here is not checked"
        );
    }

    match registered_dll() {
        Some(dll) => {
            let loaded = load(&dll);
            check(
                "load-tsubame",
                loaded.is_ok(),
                format!(
                    "the text service's DLL, as Windows registered it ({}): {}",
                    dll.display(),
                    describe(&loaded)
                ),
            );
        }
        None => check(
            "load-tsubame",
            false,
            format!("the text service's class {CLSID_TSUBAME_TEXT} is not registered (64-bit)"),
        ),
    }
    i32::from(failed)
}

/// The DLL Windows loads for the text service's class in a 64-bit process:
/// the default value of its InprocServer32 key on this machine.
fn registered_dll() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let key = wide(&format!(
        "SOFTWARE\\Classes\\CLSID\\{CLSID_TSUBAME_TEXT}\\InprocServer32"
    ));
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `key` is NUL-terminated and outlives the call (a null value
    // name reads the key's default value); `buffer` has `size` bytes for
    // the string RRF_RT_REG_SZ restricts the result to.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            null(),
            RRF_RT_REG_SZ | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let length = buffer.iter().position(|&unit| unit == 0)?;
    Some(PathBuf::from(OsString::from_wide(&buffer[..length])))
}

/// The process in strict mode: checks that it is, and types through the
/// text service. `controls` is the directory of the control DLLs, if any.
pub fn strict_child(cet: bool, controls: Option<&Path>) -> i32 {
    let mut probe = new_probe(None, None);

    let guard = mitigation(ProcessControlFlowGuardPolicy);
    probe.check(
        "strict/control-flow-guard",
        guard.is_some_and(|flags| flags & CFG_ENABLED != 0 && flags & CFG_STRICT != 0),
        format!(
            "Control Flow Guard is on, in strict mode: the policy's flags {}",
            guard.map_or("unknown".into(), |flags| format!("{flags:#x}"))
        ),
    );
    let stacks = mitigation(ProcessUserShadowStackPolicy);
    let detail = format!(
        "the shadow stack policy's flags {} (asked for: {})",
        stacks.map_or("unknown".into(), |flags| format!("{flags:#x}")),
        if cet { "strict" } else { "nothing" }
    );
    if cet {
        let wanted = SHADOW_STACK_ENABLED | SHADOW_STACK_STRICT;
        probe.check(
            "strict/shadow-stacks",
            stacks.is_some_and(|flags| flags & wanted == wanted),
            detail,
        );
    } else {
        probe.note("strict/shadow-stacks", format!("SKIPPED: {detail}"));
    }

    // The check can fail: a DLL built without Control Flow Guard is refused
    // here too. (Whether one without /CETCOMPAT is refused is checked by
    // `strict-load`: this process does not refuse such DLLs.)
    if let Some(controls) = controls {
        let without_guard = load(&controls.join(CONTROL_WITHOUT_GUARD));
        probe.check(
            "strict/refuses-without-guard",
            without_guard.is_err(),
            format!(
                "{CONTROL_WITHOUT_GUARD}, built without Control Flow Guard: {}",
                describe(&without_guard)
            ),
        );
    } else {
        probe.note(
            "strict/controls",
            "no control DLLs given (--controls): whether DLLs without the hardening are \
             refused here is not checked"
                .into(),
        );
    }

    let rich = probe.control("RICHEDIT50W", ES_MULTILINE, 0);
    // SAFETY: a message to our own control.
    unsafe {
        SendMessageW(rich, EM_SETEDITSTYLE, SES_USECTF as WPARAM, SES_USECTF);
    }
    let plain = probe.control("EDIT", 0, 1);
    pump(Duration::from_millis(200));
    let foreground = take_foreground(probe.frame);
    probe.check(
        "strict/foreground",
        foreground,
        format!("the window is the foreground window: {foreground}"),
    );
    probe.focus(rich);
    let selected = select_tsubame();
    probe.check(
        "strict/select",
        selected.is_ok(),
        selected
            .err()
            .unwrap_or_else(|| "tsubame is the active keyboard".into()),
    );
    probe.focus(plain);
    probe.focus(rich);
    let loaded = wait_for(Duration::from_secs(10), || counter("activations") > 0);
    // SAFETY: the name is NUL-terminated.
    let module = !unsafe { GetModuleHandleW(wide(DLL_NAME).as_ptr()) }.is_null();
    probe.check(
        "strict/loaded",
        loaded && module,
        format!(
            "the text service's DLL is loaded in the process in strict mode: {module}, and \
             activated: {loaded}"
        ),
    );
    if !foreground || !loaded {
        return finish(probe);
    }
    if !engine(&mut probe, rich) {
        return finish(probe);
    }
    host_hardening(&mut probe, cet);
    match Framework::open() {
        Ok(framework) => probe.framework = Some(framework),
        Err(reason) => probe.check("strict/framework", false, reason),
    }
    // As `run`: what the probe types is not learned, and the checks below
    // are written for live conversion off.
    if let Some(status) = user_data().filter(|status| status.available) {
        let off = set_learning(false);
        probe.learning_was = Some(status.learning);
        probe.check(
            "strict/learning-off",
            off,
            format!("learning switched off while the probe types: {off}"),
        );
    }
    let live_was = live_settings();
    let off = live_was.is_some() && set_live(&vec![(LIVE, Some("off".to_string()))]);
    probe.focus(plain);
    probe.focus(rich);
    let now = live_switch();
    probe.check(
        "strict/live-off",
        off && now.as_ref().is_some_and(|(value, _)| value == "off"),
        format!("live conversion switched off while the probe types: {now:?}"),
    );

    probe.typing("strict-richedit", rich);
    // Pages the list too (`candidates` ends with `candidate_pages`).
    probe.candidates("strict-richedit", rich);
    probe.typing("strict-edit", plain);
    probe.candidates("strict-edit", plain);

    // Still the same process, in the same mode, with the text service in it.
    let guard_after = mitigation(ProcessControlFlowGuardPolicy);
    probe.check(
        "strict/still-strict",
        guard_after == guard && mitigation(ProcessUserShadowStackPolicy) == stacks,
        format!(
            "the policies after typing are those before: {}",
            guard_after == guard
        ),
    );
    probe.restore_live(live_was);
    finish(probe)
}

/// The engine host this process's text service reached, as it runs
/// confined (`tsubame_ipc::confine`: Microsoft-signed images only, no
/// dynamic code and the rest): seen from outside, it has Control Flow Guard
/// and, where the machine has shadow stacks, them too. A process cannot
/// take either at run time; Windows gives both to a program built as
/// `.cargo/config.toml` builds it, so this is that build at work in the
/// host, alongside what the host takes away from itself.
fn host_hardening(probe: &mut super::Probe, cet: bool) {
    let options = InlineOptions {
        call_timeout: Duration::from_secs(2),
        connect_timeout: Duration::from_secs(2),
    };
    let asked = InlineClient::connect(&Endpoint::new(), options).and_then(|mut client| {
        let pid = client.host_pid();
        client.status().map(|status| (pid, status.protections))
    });
    let (pid, protections) = match asked {
        Ok((Some(pid), protections)) => (pid, protections),
        Ok((None, _)) => {
            probe.check(
                "strict/host-hardened",
                false,
                "the host's process is not known".into(),
            );
            return;
        }
        Err(error) => {
            probe.check(
                "strict/host-hardened",
                false,
                format!("the host could not be asked: {error}"),
            );
            return;
        }
    };
    let confined = protections.is_some_and(|protections| {
        protections.wanted == protection::ALL
            && protections.held & protections.wanted == protections.wanted
    });
    let (guard, stacks) = match policies_of(pid) {
        Ok(flags) => flags,
        Err(error) => {
            probe.check(
                "strict/host-hardened",
                false,
                format!("host {pid} could not be looked at from outside: {error}"),
            );
            return;
        }
    };
    let flags = |flags: Option<u32>| flags.map_or("unknown".into(), |flags| format!("{flags:#x}"));
    probe.check(
        "strict/host-hardened",
        confined
            && guard.is_some_and(|flags| flags & CFG_ENABLED != 0)
            && (!cet || stacks.is_some_and(|flags| flags & SHADOW_STACK_ENABLED != 0)),
        format!(
            "host {pid}: Control Flow Guard's flags {}, the shadow stack policy's {} (shadow \
             stacks expected: {cet}); it says it holds all it takes away from itself: {confined} \
             ({})",
            flags(guard),
            flags(stacks),
            protections.map_or("nothing said".into(), |protections| protection::describe(
                protections.held
            ))
        ),
    );
}

/// The flags of the Control Flow Guard and shadow stack policies of process
/// `pid`, as Windows reports them to another process.
fn policies_of(pid: u32) -> Result<(Option<u32>, Option<u32>), String> {
    // SAFETY: the handle is checked, used for queries into a local word of
    // the policies' size (one 32-bit word each), and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let read = |policy: PROCESS_MITIGATION_POLICY| {
            let mut flags = 0u32;
            (GetProcessMitigationPolicy(process, policy, (&raw mut flags).cast(), size_of::<u32>())
                != 0)
                .then_some(flags)
        };
        let flags = (
            read(ProcessControlFlowGuardPolicy),
            read(ProcessUserShadowStackPolicy),
        );
        CloseHandle(process);
        Ok(flags)
    }
}

/// Waits for the text service to reach its engine host, starting it with a
/// first key where the runner's job would end a host started earlier (as
/// `run` does).
fn engine(probe: &mut super::Probe, rich: HWND) -> bool {
    let started = Instant::now();
    let keeps = children_stay_in_job();
    let first_key = keeps && !probe.wait_for_engine(Duration::from_secs(2));
    if first_key {
        probe.japanese();
        type_text("a");
    }
    let ready = probe.wait_for_engine(Duration::from_secs(90));
    probe.check(
        "strict/engine",
        ready,
        format!(
            "engine ready={ready} after {} ms; link `{}`; host starts by this process: {}; \
             started at the first key: {first_key}",
            started.elapsed().as_millis(),
            diagnostic("link").unwrap_or_default(),
            counter("host_starts")
        ),
    );
    if ready && first_key {
        press(VK_ESCAPE);
        press(VK_ESCAPE);
        probe.clear(rich);
    }
    ready
}

fn describe(result: &Result<(), std::io::Error>) -> String {
    match result {
        Ok(()) => "loaded".into(),
        Err(error) => format!("refused ({error})"),
    }
}
