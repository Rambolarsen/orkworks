//! A separate process witnesses forced recovery in the disposable Windows package.
use super::{NativeLaunch, NativeProcess, POLL};
use std::fs;
use std::io::{self, Read, Write};
use std::os::windows::io::{BorrowedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::{IsProcessInJob, TerminateJobObject};
use windows_sys::Win32::System::Threading::{WaitForSingleObject, CREATE_NO_WINDOW};

pub(super) const ARGUMENT: &str = "--windows-brain-qualification-supervisor";
const ACK: &str = "supervisor-ready";
const RECEIPT: &str = "forced-recovery.json";

pub(super) fn retain_before_resume(
    native: &NativeProcess,
    launch: &NativeLaunch,
) -> io::Result<PathBuf> {
    let mut command = Command::new(&launch.program);
    crate::providers::set_inference_environment(&mut command);
    let mut supervisor = command
        .arg(ARGUMENT)
        .current_dir(&launch.cwd)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;
    let handoff = (|| {
        let handles = native.duplicate_supervisor_handles(&supervisor)?;
        let mut input = supervisor
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("supervisor inbox unavailable"))?;
        for handle in handles {
            input.write_all(&handle.to_le_bytes())?;
        }
        drop(input);
        let deadline = Instant::now() + Duration::from_secs(3);
        let ack = launch.cwd.join(ACK);
        while Instant::now() < deadline {
            if supervisor.try_wait()?.is_some() {
                return Err(io::Error::other(
                    "supervisor exited before custody confirmation",
                ));
            }
            if ack.try_exists()? {
                return Ok(launch.cwd.join(RECEIPT));
            }
            std::thread::sleep(POLL);
        }
        Err(io::Error::other(
            "supervisor custody confirmation timed out",
        ))
    })();
    if handoff.is_err() {
        let _ = supervisor.kill();
    }
    handoff
}

pub(super) fn observe() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let [mut sidecar, mut job, mut worker] = [[0_u8; size_of::<usize>()]; 3];
    for bytes in [&mut sidecar, &mut job, &mut worker] {
        input.read_exact(bytes)?;
    }
    let [sidecar, job, worker] =
        [sidecar, job, worker].map(|bytes| usize::from_le_bytes(bytes) as RawHandle);
    let mut member = 0;
    // SAFETY: these are values of handles duplicated into this process by its
    // parent. Win32 checks their types, and member is writable.
    if unsafe { IsProcessInJob(worker, job, &mut member) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if member == 0 || exited(sidecar, 0)? || exited(worker, 0)? {
        return Err(io::Error::other(
            "supervisor did not acquire live worker and sidecar custody",
        ));
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(ACK)?;
    if !exited(sidecar, 15_000)? {
        return Err(io::Error::other(
            "sidecar did not exit during the forced-stop witness",
        ));
    }

    // SAFETY: the exact Job passed the membership check and is owned by the
    // supervisor until its process exits.
    let owned_job = unsafe { BorrowedHandle::borrow_raw(job) };
    if exited(worker, 0)? || crate::process_job::active_processes_for_job(owned_job)? == 0 {
        return Err(io::Error::other(
            "worker did not survive for explicit supervised termination",
        ));
    }
    // SAFETY: the retained private Job holds only the fixture's process tree.
    if unsafe { TerminateJobObject(job, 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if exited(worker, 0)? && crate::process_job::active_processes_for_job(owned_job)? == 0 {
            let mut proof = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open("forced-recovery.tmp")?;
            proof
                .write_all(br#"{"sidecarExited":true,"workerExited":true,"activeJobMembers":0}"#)?;
            drop(proof);
            return fs::rename("forced-recovery.tmp", RECEIPT);
        }
        std::thread::sleep(POLL);
    }
    Err(io::Error::other("forced Brain cleanup did not settle"))
}

fn exited(process: RawHandle, timeout_ms: u32) -> io::Result<bool> {
    // SAFETY: handles stay live in this process until it exits.
    match unsafe { WaitForSingleObject(process, timeout_ms) } {
        WAIT_OBJECT_0 => Ok(true),
        WAIT_TIMEOUT => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}
