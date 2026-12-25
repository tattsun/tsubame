//! Workers on macOS and Linux.
//!
//! Starting one needs nothing but std: a socket pair, of which one end
//! becomes the child's standard input, and the file as its standard output.
//! The `unsafe` in this file is in the child's half: system calls that take
//! rights away, which std has no equivalent for. Each says why it is sound.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::MEMORY_LIMIT;
use super::{Inherited, LockdownError, restriction};
use crate::transport::Connection;

pub(super) struct Worker {
    child: Child,
}

impl Worker {
    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
        file: Option<File>,
    ) -> io::Result<(Worker, Connection)> {
        // Both ends are close-on-exec, like every descriptor std opens:
        // the child gets its end as descriptor 0 and no copy of ours.
        let (ours, theirs) = UnixStream::pair()?;
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::from(OwnedFd::from(theirs)))
            .stdout(file.map_or_else(Stdio::null, Stdio::from))
            // Whatever the model's runtime prints is not kept anywhere.
            .stderr(Stdio::null())
            .env_clear()
            .current_dir("/")
            // Not in the host's process group: a Ctrl-C aimed at a host
            // that runs in a terminal ends the host, and the worker then
            // ends because its pipe closes.
            .process_group(0);
        let child = command.spawn()?;
        // `command` still holds the child's end; when it goes, the only
        // copy left is the child's, and the pipe closes when the child
        // does.
        drop(command);
        let channel = Connection::from_private_stream(ours, Some(child.id()))?;
        Ok((Worker { child }, channel))
    }

    pub(super) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn kill(&mut self) {
        // An error means it has already been reaped.
        let _ = self.child.kill();
    }

    pub(super) fn has_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) fn reap(&mut self) {
        // After `kill` this returns at once.
        let _ = self.child.wait();
    }
}

/// Ends worker `pid` if its footprint goes past [`MEMORY_LIMIT`]: macOS
/// has no limit of its own that holds. A thread for each worker looks
/// every [`super::MEMORY_CHECK`] until the worker leaves the list of live
/// ones, which it holds while it looks, so that the id cannot be another
/// process's by then.
#[cfg(target_os = "macos")]
pub(super) fn watch_memory(pid: u32) {
    let watch = move || {
        loop {
            std::thread::sleep(super::MEMORY_CHECK);
            let live = super::live();
            if !live.contains(&pid) {
                return;
            }
            if footprint(pid).is_some_and(|bytes| bytes > MEMORY_LIMIT) {
                // SAFETY: kill takes two integers. `pid` is a child of this
                // process that has not been reaped (it is in the list, which
                // is held), so it names the worker and nothing else.
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
                return;
            }
        }
    };
    // Without the thread there is no limit; the worker runs.
    let _ = std::thread::Builder::new()
        .name("tsubame-worker-memory".to_string())
        .spawn(watch);
}

/// The footprint of process `pid`, in bytes: what the system counts against
/// a process's memory limit.
#[cfg(target_os = "macos")]
pub(super) fn footprint(pid: u32) -> Option<u64> {
    // SAFETY: a plain struct of integers, for the call to fill.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is the struct the flavour asks for and outlives the
    // call; the binding's pointer type is `rusage_info_t *`, which the call
    // writes through as a pointer to that struct.
    let rc = unsafe {
        libc::proc_pid_rusage(
            libc::pid_t::try_from(pid).ok()?,
            libc::RUSAGE_INFO_V2,
            (&raw mut info).cast(),
        )
    };
    (rc == 0).then_some(info.ri_phys_footprint)
}

pub(super) fn inherit() -> io::Result<Inherited> {
    close_other_descriptors();
    let channel = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    // Fails unless descriptor 0 is a connected socket: this process was
    // not started by `Worker::spawn`.
    channel.peer_addr()?;
    let file = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    Ok(Inherited {
        channel: Connection::from_private_stream(channel, None)?,
        file,
    })
}

/// Closes every descriptor above standard error. The host opens all of its
/// own close-on-exec, so there should be none; this is for whatever a
/// library or a future change leaks.
fn close_other_descriptors() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: close_range takes three integers and has no memory-safety
        // preconditions. Nothing in this process owns a descriptor above 2
        // yet: `inherit` is the first thing a worker's `main` does.
        let rc = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
        if rc == 0 {
            return;
        }
    }
    // SAFETY: sysconf has no preconditions.
    let limit = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let limit = if limit < 0 { 1024 } else { limit.min(65_536) } as libc::c_int;
    for fd in 3..limit {
        // SAFETY: closing a descriptor that is not open fails with EBADF
        // and does nothing; nothing in this process owns one above 2 yet.
        unsafe { libc::close(fd) };
    }
}

/// Lowers the scheduling priority of this process and of every thread it
/// starts from now on.
fn lower_priority() -> bool {
    // SAFETY: setpriority takes three integers; `0` names the caller.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) == 0 }
}

/// At most [`MEMORY_LIMIT`] of data (heap and private writable mappings;
/// the model, mapped read-only, does not count), or less if the limit was
/// lower already.
#[cfg(target_os = "linux")]
fn limit_memory() -> bool {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `current` is a valid rlimit for the call to fill.
    if unsafe { libc::getrlimit(libc::RLIMIT_DATA, &raw mut current) } != 0 {
        return false;
    }
    let most = (MEMORY_LIMIT as libc::rlim_t).min(current.rlim_max);
    let limit = libc::rlimit {
        rlim_cur: most.min(current.rlim_cur),
        rlim_max: most,
    };
    // SAFETY: `limit` is a valid rlimit that outlives the call; lowering a
    // limit needs no privilege.
    unsafe { libc::setrlimit(libc::RLIMIT_DATA, &raw const limit) == 0 }
}

/// No core file: a dump of this process would hold text that was typed.
fn no_core_dump() -> bool {
    let none = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `none` is a valid rlimit that outlives the call.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) == 0 }
}

#[cfg(target_os = "macos")]
pub(super) fn lockdown() -> Result<u16, LockdownError> {
    use std::ffi::{c_char, c_int};

    unsafe extern "C" {
        /// `<sandbox.h>`: a NUL-terminated profile name.
        static kSBXProfilePureComputation: [c_char; 0];
        fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(error: *mut c_char);
        /// In libSystem (libsystem_sandbox), not in the SDK's headers:
        /// 1 if process `pid` is sandboxed (or, with an operation, if that
        /// operation is denied to it).
        fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
    }
    /// `SANDBOX_FILTER_NONE`: no argument follows.
    const SANDBOX_FILTER_NONE: c_int = 0;
    /// `SANDBOX_NAMED`: `profile` is the name of a built-in profile.
    const SANDBOX_NAMED: u64 = 1;

    let mut bits = 0;
    if lower_priority() {
        bits |= restriction::PRIORITY;
    }
    if no_core_dump() {
        bits |= restriction::NO_DUMP;
    }
    let mut error: *mut c_char = std::ptr::null_mut();
    // SAFETY: the profile is a constant string exported by the system
    // library; `error` is a valid place for the message pointer, which is
    // freed below with the function the API prescribes.
    let rc = unsafe {
        sandbox_init(
            (&raw const kSBXProfilePureComputation).cast(),
            SANDBOX_NAMED,
            &raw mut error,
        )
    };
    if !error.is_null() {
        // SAFETY: a non-null `error` was allocated by sandbox_init.
        unsafe { sandbox_free_error(error) };
    }
    if rc != 0 {
        return Err(LockdownError("the sandbox profile could not be applied"));
    }
    // Seen from inside, as the Windows worker checks its own token: the
    // kernel says this process is in a sandbox, and the root folder cannot
    // be examined.
    // SAFETY: with a null operation the call asks only whether the process
    // is sandboxed, and takes no further argument.
    let sandboxed = unsafe { sandbox_check(libc::getpid(), std::ptr::null(), SANDBOX_FILTER_NONE) };
    if sandboxed != 1 {
        return Err(LockdownError(
            "the kernel does not say that the sandbox is in force",
        ));
    }
    if std::fs::metadata("/").is_ok() {
        return Err(LockdownError(
            "the sandbox lets the root folder be examined",
        ));
    }
    // The pure-computation profile denies every file, network and process
    // operation; `tests/worker.rs` probes each, and Mach lookups.
    Ok(bits | restriction::FILES | restriction::SOCKETS | restriction::PROCESSES)
}

#[cfg(target_os = "linux")]
pub(super) fn lockdown() -> Result<u16, LockdownError> {
    // Landlock and (without TSYNC) seccomp bind the calling thread and the
    // threads it starts later, not threads that already run.
    if linux::thread_count() != Some(1) {
        return Err(LockdownError(
            "lockdown must run before the process starts a thread",
        ));
    }
    if !limit_memory() {
        return Err(LockdownError("the process's memory could not be limited"));
    }
    let mut bits = 0;
    if lower_priority() {
        bits |= restriction::PRIORITY;
    }
    if no_core_dump() && linux::not_dumpable() {
        bits |= restriction::NO_DUMP;
    }
    if !linux::no_new_privileges() {
        // Neither Landlock nor seccomp may be used without it.
        return Ok(bits);
    }
    let landlock = linux::landlock();
    let seccomp = linux::seccomp();
    if landlock.files || seccomp {
        // Landlock refuses to open anything; the seccomp filter refuses
        // `open` itself. Either is enough.
        bits |= restriction::FILES;
    }
    if seccomp {
        bits |= restriction::SOCKETS | restriction::PROCESSES;
    }
    Ok(bits)
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Read;

    /// Threads of this process, from `/proc/self/status`.
    pub(super) fn thread_count() -> Option<u32> {
        let mut text = String::new();
        std::fs::File::open("/proc/self/status")
            .ok()?
            .read_to_string(&mut text)
            .ok()?;
        text.lines()
            .find_map(|line| line.strip_prefix("Threads:"))
            .and_then(|count| count.trim().parse().ok())
    }

    /// No `ptrace` attach by other processes of the user, and no core dump
    /// whatever the limit says.
    pub(super) fn not_dumpable() -> bool {
        // SAFETY: prctl with integer arguments only.
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) == 0 }
    }

    pub(super) fn no_new_privileges() -> bool {
        // SAFETY: prctl with integer arguments only.
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 }
    }

    // --- Landlock ----------------------------------------------------------

    /// `struct landlock_ruleset_attr` of ABI 6; older kernels are given a
    /// shorter prefix of it.
    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
        handled_access_net: u64,
        scoped: u64,
    }

    /// `LANDLOCK_CREATE_RULESET_VERSION`.
    const CREATE_RULESET_VERSION: u32 = 1;
    /// `LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP`.
    const ACCESS_NET_TCP: u64 = 0b11;
    /// `LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET | LANDLOCK_SCOPE_SIGNAL`.
    const SCOPE_ALL: u64 = 0b11;

    /// Every file-system access right that Landlock ABI `abi` knows.
    fn fs_rights(abi: i64) -> u64 {
        // ABI 1 defines bits 0 to 12 (execute ... make_sym); 2 adds REFER,
        // 3 TRUNCATE, 5 IOCTL_DEV.
        let bits = match abi {
            1 => 13,
            2 => 14,
            3 | 4 => 15,
            _ => 16,
        };
        (1u64 << bits) - 1
    }

    pub(super) struct Landlocked {
        /// No file can be opened, created, removed or executed.
        pub files: bool,
    }

    /// Denies everything Landlock can deny on this kernel: all file-system
    /// access (no rule allows any), TCP (ABI 4), and signals and abstract
    /// Unix sockets beyond this process (ABI 6).
    pub(super) fn landlock() -> Landlocked {
        let none = Landlocked { files: false };
        // SAFETY: with a null attribute, size 0 and this flag the call
        // only returns the ABI version (or fails).
        let abi = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                CREATE_RULESET_VERSION,
            )
        };
        if abi < 1 {
            // No Landlock in this kernel, or switched off.
            return none;
        }
        let attr = RulesetAttr {
            handled_access_fs: fs_rights(abi),
            handled_access_net: if abi >= 4 { ACCESS_NET_TCP } else { 0 },
            scoped: if abi >= 6 { SCOPE_ALL } else { 0 },
        };
        let size = match abi {
            1..=3 => 8,
            4 | 5 => 16,
            _ => std::mem::size_of::<RulesetAttr>(),
        };
        // SAFETY: `attr` is valid for `size` bytes, which is at most its
        // size, and outlives the call.
        let ruleset = unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                &raw const attr,
                size,
                0u32,
            )
        };
        if ruleset < 0 {
            return none;
        }
        let ruleset = ruleset as libc::c_int;
        // SAFETY: `ruleset` is the descriptor just returned; it is closed
        // exactly once, right after.
        let restricted = unsafe {
            let rc = libc::syscall(libc::SYS_landlock_restrict_self, ruleset, 0u32);
            libc::close(ruleset);
            rc == 0
        };
        Landlocked { files: restricted }
    }

    // --- seccomp -----------------------------------------------------------

    const BPF_LD_W_ABS: u16 = 0x20;
    const BPF_JMP_JEQ_K: u16 = 0x15;
    const BPF_JMP_JSET_K: u16 = 0x45;
    const BPF_JMP_JGE_K: u16 = 0x35;
    const BPF_RET_K: u16 = 0x06;

    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_KILL_PROCESS: u32 = 0x8000_0000;
    const RET_ERRNO: u32 = 0x0005_0000;

    /// Offsets into `struct seccomp_data`.
    const DATA_NR: u32 = 0;
    const DATA_ARCH: u32 = 4;
    /// The low half of the first argument (both supported architectures
    /// are little-endian).
    const DATA_ARG0: u32 = 16;

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xc000_00b7;

    fn stmt(code: u16, k: u32) -> libc::sock_filter {
        libc::sock_filter {
            code,
            jt: 0,
            jf: 0,
            k,
        }
    }

    fn jump(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter { code, jt, jf, k }
    }

    /// System calls a worker never needs and that are refused with EPERM:
    /// everything that makes a socket or talks over one by address,
    /// everything that opens a file by name, starts a program, reaches into
    /// another process, or widens what the kernel exposes.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    fn denied() -> Vec<libc::c_long> {
        let mut calls = vec![
            // Sockets. `sendto`/`recvfrom` stay: they are how the pipe to
            // the host is read and written. Messages with ancillary data
            // (descriptor passing) do not.
            libc::SYS_socket,
            libc::SYS_socketpair,
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_sendmsg,
            libc::SYS_sendmmsg,
            libc::SYS_recvmsg,
            libc::SYS_recvmmsg,
            // Files by name.
            libc::SYS_openat,
            libc::SYS_openat2,
            libc::SYS_open_by_handle_at,
            libc::SYS_name_to_handle_at,
            libc::SYS_unlinkat,
            libc::SYS_renameat,
            libc::SYS_renameat2,
            libc::SYS_mkdirat,
            libc::SYS_mknodat,
            libc::SYS_linkat,
            libc::SYS_symlinkat,
            libc::SYS_fchmodat,
            libc::SYS_fchownat,
            libc::SYS_truncate,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
            libc::SYS_utimensat,
            libc::SYS_inotify_add_watch,
            libc::SYS_fanotify_init,
            libc::SYS_fanotify_mark,
            // The same by name, through calls newer than the list above
            // (numbered alike on both architectures, and not all in the
            // `libc` crate): `fchmodat2`, `setxattrat`, `removexattrat`.
            // Landlock does not cover permissions, owners, times or
            // attributes, so these are only refused here.
            452,
            463,
            466,
            // And through what the worker has open (the model file, which
            // on a development machine is the user's own): its mode, owner
            // and attributes.
            libc::SYS_fchmod,
            libc::SYS_fchown,
            libc::SYS_fsetxattr,
            libc::SYS_fremovexattr,
            // Mounts and the new mount interface (`open_tree` hands out a
            // descriptor for a path; `open_tree_attr` is 467).
            libc::SYS_open_tree,
            467,
            libc::SYS_move_mount,
            libc::SYS_fsopen,
            libc::SYS_fsconfig,
            libc::SYS_fsmount,
            libc::SYS_fspick,
            libc::SYS_mount_setattr,
            // Programs and other processes.
            libc::SYS_execve,
            libc::SYS_execveat,
            libc::SYS_ptrace,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_pidfd_open,
            libc::SYS_pidfd_send_signal,
            libc::SYS_pidfd_getfd,
            libc::SYS_process_madvise,
            libc::SYS_kcmp,
            libc::SYS_migrate_pages,
            libc::SYS_move_pages,
            // Another process's priority: the worker lowers its own before
            // the filter is installed, and needs neither afterwards.
            libc::SYS_setpriority,
            libc::SYS_ioprio_set,
            libc::SYS_tkill,
            libc::SYS_rt_sigqueueinfo,
            libc::SYS_rt_tgsigqueueinfo,
            libc::SYS_setns,
            libc::SYS_unshare,
            // Ways around a filter, and kernel surface nobody needs here.
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_userfaultfd,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_request_key,
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_chroot,
            libc::SYS_pivot_root,
            libc::SYS_seccomp,
        ];
        #[cfg(target_arch = "x86_64")]
        calls.extend([
            libc::SYS_open,
            libc::SYS_creat,
            libc::SYS_unlink,
            libc::SYS_rename,
            libc::SYS_mkdir,
            libc::SYS_rmdir,
            libc::SYS_mknod,
            libc::SYS_link,
            libc::SYS_symlink,
            libc::SYS_chmod,
            libc::SYS_chown,
            libc::SYS_lchown,
            libc::SYS_utime,
            libc::SYS_utimes,
            libc::SYS_futimesat,
            libc::SYS_uselib,
            libc::SYS_fork,
            libc::SYS_vfork,
        ]);
        calls
    }

    /// System calls whose first argument is a process (or thread) id, and
    /// that are allowed only for 0, which means the caller, or for this
    /// process: its resource limits (the C library reads its own through
    /// `prlimit64`) and scheduling. On another process of the user, the
    /// host above all, they would lower its limits (say, how many files it
    /// may have open) or its priority. The model's runtime sets the
    /// affinity and the policy of its own threads only when asked to
    /// (neither is), and by thread id, which this refuses; it carries on
    /// with a warning nobody sees.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    const OWN_PROCESS_ONLY: [libc::c_long; 5] = [
        libc::SYS_prlimit64,
        libc::SYS_sched_setscheduler,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setattr,
        libc::SYS_sched_setaffinity,
    ];

    /// Installs the filter for this thread and every thread it starts.
    ///
    /// It is a deny list, not an allow list: the model's runtime and the C
    /// and C++ libraries under it use system calls that differ between
    /// versions and machines, and a worker that dies on one of them takes
    /// the feature with it. The list refuses a compromised worker sockets,
    /// files, programs and other processes; a system call that is not on it
    /// is allowed.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    pub(super) fn seccomp() -> bool {
        let eperm = RET_ERRNO | libc::EPERM as u32;
        let enosys = RET_ERRNO | libc::ENOSYS as u32;
        // SAFETY: getpid has no preconditions.
        let own_pid = unsafe { libc::getpid() } as u32;
        let denied = denied();

        let mut program = vec![
            // A system call made through another architecture's entry
            // point (32-bit compatibility) would have other numbers: none
            // is expected, so the process ends.
            stmt(BPF_LD_W_ABS, DATA_ARCH),
            jump(BPF_JMP_JEQ_K, AUDIT_ARCH, 1, 0),
            stmt(BPF_RET_K, RET_KILL_PROCESS),
            stmt(BPF_LD_W_ABS, DATA_NR),
        ];
        // The x32 ABI shares the architecture value and marks its calls
        // with this bit.
        #[cfg(target_arch = "x86_64")]
        program.extend([
            jump(BPF_JMP_JGE_K, 0x4000_0000, 0, 1),
            stmt(BPF_RET_K, eperm),
        ]);
        for call in denied {
            program.extend([
                jump(BPF_JMP_JEQ_K, call as u32, 0, 1),
                stmt(BPF_RET_K, eperm),
            ]);
        }
        // clone3 hides its flags behind a pointer the filter cannot
        // follow. ENOSYS makes the C library fall back to clone.
        program.extend([
            jump(BPF_JMP_JEQ_K, libc::SYS_clone3 as u32, 0, 1),
            stmt(BPF_RET_K, enosys),
        ]);
        // clone: threads only.
        program.extend([
            jump(BPF_JMP_JEQ_K, libc::SYS_clone as u32, 0, 4),
            stmt(BPF_LD_W_ABS, DATA_ARG0),
            jump(BPF_JMP_JSET_K, libc::CLONE_THREAD as u32, 1, 0),
            stmt(BPF_RET_K, eperm),
            stmt(BPF_RET_K, RET_ALLOW),
        ]);
        for call in OWN_PROCESS_ONLY {
            program.extend([
                jump(BPF_JMP_JEQ_K, call as u32, 0, 5),
                stmt(BPF_LD_W_ABS, DATA_ARG0),
                jump(BPF_JMP_JEQ_K, 0, 2, 0),
                jump(BPF_JMP_JEQ_K, own_pid, 1, 0),
                stmt(BPF_RET_K, eperm),
                stmt(BPF_RET_K, RET_ALLOW),
            ]);
        }
        // kill and tgkill: only this process (abort() signals itself).
        for call in [libc::SYS_kill, libc::SYS_tgkill] {
            program.extend([
                jump(BPF_JMP_JEQ_K, call as u32, 0, 4),
                stmt(BPF_LD_W_ABS, DATA_ARG0),
                jump(BPF_JMP_JEQ_K, own_pid, 1, 0),
                stmt(BPF_RET_K, eperm),
                stmt(BPF_RET_K, RET_ALLOW),
            ]);
        }
        program.push(stmt(BPF_RET_K, RET_ALLOW));

        let filter = libc::sock_fprog {
            len: program.len() as libc::c_ushort,
            filter: program.as_mut_ptr(),
        };
        // SAFETY: `filter` points to `len` valid instructions that outlive
        // the call; the kernel copies them. SECCOMP_SET_MODE_FILTER (1)
        // with SECCOMP_FILTER_FLAG_TSYNC (1) applies the filter to every
        // thread of the process.
        let rc = unsafe { libc::syscall(libc::SYS_seccomp, 1u32, 1u32, &raw const filter) };
        rc == 0
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    pub(super) fn seccomp() -> bool {
        false
    }
}
