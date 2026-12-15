//! A program started with `spawn_host` from a process in a job object: out
//! of the job where the job lets it go, in it where it does not, and
//! `children_stay_in_job` says which.
//!
//! The test puts its own process into the jobs. That concerns nothing else
//! because this binary has this one test: Cargo runs every file under
//! `tests/` as a process of its own.
#![cfg(windows)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr;

use tsubame_ipc::transport::{children_stay_in_job, spawn_host};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    TerminateProcess,
};

/// A job with these limit flags and nothing else.
fn job(flags: u32) -> OwnedHandle {
    // SAFETY: an unnamed job with the default security; the handle is
    // owned from here on.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    assert!(!job.is_null(), "{}", std::io::Error::last_os_error());
    // SAFETY: the handle was just checked.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = flags;
    // SAFETY: a live job handle; the buffer is of the type the class names
    // and of the length passed.
    let set = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    assert_ne!(set, 0, "{}", std::io::Error::last_os_error());
    job
}

/// Puts this test's process into `job`.
fn enter(job: &OwnedHandle) {
    // SAFETY: a live job handle and the pseudo handle of this process.
    let entered = unsafe { AssignProcessToJobObject(job.as_raw_handle(), GetCurrentProcess()) };
    assert_ne!(entered, 0, "{}", std::io::Error::last_os_error());
}

/// Starts a program that waits half a minute, as the host is started, and
/// says whether it runs in each of `jobs`. The program is ended again.
fn started_in<const N: usize>(jobs: [&OwnedHandle; N]) -> [bool; N] {
    let ping = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join("System32")
        .join("PING.EXE");
    let child = spawn_host(&ping, &["-n".into(), "30".into(), "127.0.0.1".into()])
        .expect("the program is started");
    // SAFETY: the id of the process just started, which runs for half a
    // minute; the handle is owned from here on.
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            0,
            child.id(),
        )
    };
    assert!(!process.is_null(), "{}", std::io::Error::last_os_error());
    // SAFETY: just checked.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let inside = jobs.map(|job| {
        let mut inside = 0;
        // SAFETY: live handles; the flag is a local.
        let asked =
            unsafe { IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &mut inside) };
        assert_ne!(asked, 0, "{}", std::io::Error::last_os_error());
        inside != 0
    });
    // SAFETY: a live handle with the right to end the process.
    unsafe { TerminateProcess(process.as_raw_handle(), 0) };
    inside
}

#[test]
fn a_started_program_leaves_a_job_that_lets_it_go_and_stays_in_one_that_keeps_it() {
    // Wherever this test runs (the CI runner's job, Cargo's), a job of its
    // own that lets the programs it starts go: they leave it.
    let lets_go = job(JOB_OBJECT_LIMIT_BREAKAWAY_OK);
    enter(&lets_go);
    assert!(!children_stay_in_job());
    assert_eq!(started_in([&lets_go]), [false]);

    // Inside it, one that keeps them, as the job Windows runs its
    // accessibility helper in: they stay in both.
    let keeps = job(0);
    enter(&keeps);
    assert!(children_stay_in_job());
    assert_eq!(started_in([&keeps, &lets_go]), [true, true]);
}
