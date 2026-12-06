//! Test-only Windows ConPTY bounded single-reply writer and `portable-pty`
//! console-host identity qualification fixtures (issue #2599, ADR 0128).
//!
//! Production Windows sessions stay on the legacy xterm reply path until a
//! separately reviewed dispatch-time mode check and writer design are approved.

use super::terminal_color::{TerminalColorBinding, TerminalColorMode, TerminalColorReplyPalette};
use super::terminal_color_queries::ColorQuery;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    DuplicateHandle, GetLastError, DUPLICATE_SAME_ACCESS, ERROR_BAD_LENGTH, ERROR_BROKEN_PIPE,
    ERROR_INVALID_HANDLE, ERROR_NOT_FOUND, ERROR_NO_DATA, ERROR_NO_MORE_FILES,
    ERROR_OPERATION_ABORTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::WriteFile;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW,
    MODULEENTRY32W, PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Pipes::{
    CreatePipe, SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleMode(hconsolehandle: HANDLE, lpmode: *mut u32) -> i32;
}

const CANCEL_POLL_SLICE: Duration = Duration::from_millis(5);
const CANCEL_SETTLE_BUDGET: Duration = Duration::from_millis(250);
const DROP_JOIN_BUDGET: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SafetyCheck {
    Eligible,
    UnsafeMode,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AbortReason {
    Deadline,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawWriteOutcome {
    Written(usize),
    Win32Error(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReplyAttempt {
    Accepted,
    DroppedSafetyCheck(SafetyCheck),
    DroppedCancelled,
    DroppedAfterAmbiguousWrite,
    AmbiguousShortWrite {
        written: usize,
    },
    PeerClosed {
        win32_error: u32,
    },
    WriteFailed {
        win32_error: u32,
    },
    Aborted {
        reason: AbortReason,
        cancel_invoked: bool,
        settled: Option<RawWriteOutcome>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileFingerprint {
    path: PathBuf,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PortablePtyQualification {
    loaded_conpty_dll: Option<FileFingerprint>,
    kernel32: FileFingerprint,
    console_host_child: Option<FileFingerprint>,
    ordinary_io_output: String,
    post_close_write_os_error: Option<i32>,
}

struct FixedColorReply([u8; 25]);

impl FixedColorReply {
    fn for_query(binding: TerminalColorBinding, query: ColorQuery) -> Option<Self> {
        let [foreground, background] = binding.reply_palette?.colors(binding.mode);
        let (digit, channels) = match query {
            ColorQuery::Foreground => (b'0', foreground),
            ColorQuery::Background => (b'1', background),
        };
        let mut reply = *b"\x1b]10;rgb:0000/0000/0000\x1b\\";
        reply[3] = digit;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for (channel, offset) in channels.into_iter().zip([9, 14, 19]) {
            let hi = HEX[usize::from(channel >> 4)];
            let lo = HEX[usize::from(channel & 0x0f)];
            reply[offset..offset + 4].copy_from_slice(&[hi, lo, hi, lo]);
        }
        Some(Self(reply))
    }
}

struct WorkerState {
    pending: Option<[u8; 25]>,
    result: Option<RawWriteOutcome>,
    shutdown: bool,
    worker_exited: bool,
}

struct WorkerShared {
    state: Mutex<WorkerState>,
    cvar: Condvar,
    write_attempts: AtomicUsize,
}

struct BoundedWindowsColorWriter {
    shared: Arc<WorkerShared>,
    worker_thread_handle: OwnedHandle,
    worker: Option<JoinHandle<()>>,
    poisoned: bool,
}

impl BoundedWindowsColorWriter {
    fn new(pipe: OwnedHandle) -> std::io::Result<Self> {
        let shared = Arc::new(WorkerShared {
            state: Mutex::new(WorkerState {
                pending: None,
                result: None,
                shutdown: false,
                worker_exited: false,
            }),
            cvar: Condvar::new(),
            write_attempts: AtomicUsize::new(0),
        });
        let worker_shared = Arc::clone(&shared);
        let (handle_tx, handle_rx) = mpsc::sync_channel::<std::io::Result<OwnedHandle>>(1);

        let worker = thread::Builder::new()
            .name("win-color-reply-test".to_string())
            .spawn(move || {
                let real_thread = duplicate_current_thread_handle();
                match real_thread {
                    Ok(handle) => {
                        let _ = handle_tx.send(Ok(handle));
                    }
                    Err(err) => {
                        let _ = handle_tx.send(Err(err));
                        return;
                    }
                }
                Self::worker_loop(pipe, worker_shared);
            })?;

        let worker_thread_handle = match handle_rx.recv() {
            Ok(Ok(handle)) => handle,
            Ok(Err(err)) => {
                let _ = worker.join();
                return Err(err);
            }
            Err(_) => {
                let _ = worker.join();
                return Err(std::io::Error::other(
                    "bounded color writer worker exited before publishing thread handle",
                ));
            }
        };

        Ok(Self {
            shared,
            worker_thread_handle,
            worker: Some(worker),
            poisoned: false,
        })
    }

    fn worker_loop(pipe: OwnedHandle, shared: Arc<WorkerShared>) {
        loop {
            let payload = {
                let mut guard = shared.state.lock().expect("worker mutex poisoned");
                while guard.pending.is_none() && !guard.shutdown {
                    guard = shared.cvar.wait(guard).expect("worker mutex poisoned");
                }
                if guard.shutdown {
                    break;
                }
                guard.pending.take()
            };

            let Some(bytes) = payload else {
                continue;
            };

            shared.write_attempts.fetch_add(1, Ordering::AcqRel);
            let outcome = write_file_once(pipe.as_raw_handle(), &bytes);

            let mut guard = shared.state.lock().expect("worker mutex poisoned");
            guard.result = Some(outcome);
            shared.cvar.notify_all();
        }
        let mut guard = shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.worker_exited = true;
        shared.cvar.notify_all();
    }

    fn write_attempts(&self) -> usize {
        self.shared.write_attempts.load(Ordering::Acquire)
    }

    fn write_attempts_counter(&self) -> Arc<WorkerShared> {
        Arc::clone(&self.shared)
    }

    fn try_reply(
        &mut self,
        reply: &FixedColorReply,
        deadline: Duration,
        cancelled: &AtomicBool,
        safety_check: impl FnOnce() -> SafetyCheck,
    ) -> ReplyAttempt {
        if self.poisoned {
            return ReplyAttempt::DroppedAfterAmbiguousWrite;
        }
        if cancelled.load(Ordering::Acquire) {
            return ReplyAttempt::DroppedCancelled;
        }
        match safety_check() {
            SafetyCheck::Eligible => {}
            other => return ReplyAttempt::DroppedSafetyCheck(other),
        }
        if cancelled.load(Ordering::Acquire) {
            return ReplyAttempt::DroppedCancelled;
        }

        {
            let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
            guard.result = None;
            guard.pending = Some(reply.0);
            self.shared.cvar.notify_all();
        }

        let end = Instant::now() + deadline;
        let mut abort_reason: Option<AbortReason> = None;
        let mut outcome: Option<RawWriteOutcome> = None;

        {
            let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
            loop {
                if let Some(finished) = guard.result.take() {
                    outcome = Some(finished);
                    break;
                }
                if cancelled.load(Ordering::Acquire) {
                    abort_reason = Some(AbortReason::Cancelled);
                    break;
                }
                let now = Instant::now();
                if now >= end {
                    abort_reason = Some(AbortReason::Deadline);
                    break;
                }
                let wait_for = (end - now).min(CANCEL_POLL_SLICE);
                let (next_guard, _) = self
                    .shared
                    .cvar
                    .wait_timeout(guard, wait_for)
                    .expect("worker mutex poisoned");
                guard = next_guard;
            }
        }

        if let Some(finished) = outcome {
            return match finished {
                RawWriteOutcome::Written(n) if n == reply.0.len() => ReplyAttempt::Accepted,
                RawWriteOutcome::Written(written) => {
                    self.poisoned = true;
                    ReplyAttempt::AmbiguousShortWrite { written }
                }
                RawWriteOutcome::Win32Error(code)
                    if code == ERROR_BROKEN_PIPE || code == ERROR_NO_DATA =>
                {
                    self.poisoned = true;
                    ReplyAttempt::PeerClosed { win32_error: code }
                }
                RawWriteOutcome::Win32Error(code) => {
                    self.poisoned = true;
                    ReplyAttempt::WriteFailed { win32_error: code }
                }
            };
        }

        // Any deadline or cancellation abort leaves write state potentially ambiguous.
        // Poison immediately so a reply is never retried (ADR 0128).
        self.poisoned = true;
        let reason = abort_reason.unwrap_or(AbortReason::Deadline);
        let (cancel_invoked, settled) = self.cancel_inflight_and_settle(CANCEL_SETTLE_BUDGET);
        ReplyAttempt::Aborted {
            reason,
            cancel_invoked,
            settled,
        }
    }

    fn cancel_inflight_and_settle(
        &self,
        settle_budget: Duration,
    ) -> (bool, Option<RawWriteOutcome>) {
        {
            let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
            if guard.pending.take().is_some() {
                return (false, None);
            }
            if let Some(finished) = guard.result.take() {
                return (false, Some(finished));
            }
        }

        let settle_end = Instant::now() + settle_budget;
        let mut cancel_invoked = false;

        loop {
            {
                let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
                if let Some(finished) = guard.result.take() {
                    return (cancel_invoked, Some(finished));
                }
            }

            if !cancel_invoked {
                match cancel_synchronous_io(self.worker_thread_handle.as_raw_handle()) {
                    Ok(()) => {
                        cancel_invoked = true;
                    }
                    Err(code) if code == ERROR_NOT_FOUND => {
                        // Worker may still be entering or leaving kernel wait; loop within budget.
                    }
                    Err(_) => {
                        // Do not spin forever if the handle is invalid or permission denied.
                        break;
                    }
                }
            }

            let now = Instant::now();
            if now >= settle_end {
                break;
            }
            let wait_for = (settle_end - now).min(Duration::from_millis(2));
            let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
            if let Some(finished) = guard.result.take() {
                return (cancel_invoked, Some(finished));
            }
            let (mut next_guard, _) = self
                .shared
                .cvar
                .wait_timeout(guard, wait_for)
                .expect("worker mutex poisoned");
            if let Some(finished) = next_guard.result.take() {
                return (cancel_invoked, Some(finished));
            }
        }

        let mut guard = self.shared.state.lock().expect("worker mutex poisoned");
        (cancel_invoked, guard.result.take())
    }
}

impl Drop for BoundedWindowsColorWriter {
    fn drop(&mut self) {
        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.shutdown = true;
            self.shared.cvar.notify_all();
        }

        // Retry CancelSynchronousIo within a bounded teardown budget so a worker
        // that was descheduled after taking `pending` and enters `WriteFile` after
        // the first cancel attempt is still woken cleanly without an unbounded join.
        let drop_end = Instant::now() + DROP_JOIN_BUDGET;
        let mut exited = false;
        loop {
            {
                let guard = self
                    .shared
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if guard.worker_exited {
                    exited = true;
                    break;
                }
            }
            let _ = cancel_synchronous_io(self.worker_thread_handle.as_raw_handle());
            let now = Instant::now();
            if now >= drop_end {
                break;
            }
            let wait_for = (drop_end - now).min(Duration::from_millis(2));
            let guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.worker_exited {
                exited = true;
                break;
            }
            let (next_guard, _) = self
                .shared
                .cvar
                .wait_timeout(guard, wait_for)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if next_guard.worker_exited {
                exited = true;
                break;
            }
        }

        if exited {
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

fn duplicate_current_thread_handle() -> std::io::Result<OwnedHandle> {
    let mut duplicated: HANDLE = std::ptr::null_mut();
    // SAFETY: `GetCurrentProcess` and `GetCurrentThread` return valid pseudo-handles
    // for the calling process/thread, and `duplicated` is a valid out-pointer.
    let ok = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentThread(),
            GetCurrentProcess(),
            &mut duplicated,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `DuplicateHandle` succeeded and transferred sole ownership of `duplicated`.
    Ok(unsafe { OwnedHandle::from_raw_handle(duplicated as RawHandle) })
}

fn write_file_once(handle: RawHandle, bytes: &[u8]) -> RawWriteOutcome {
    let mut written: u32 = 0;
    let len = u32::try_from(bytes.len()).expect("fixed color reply fits in u32");
    // SAFETY: `handle` is an open Win32 handle owned by the caller for the duration
    // of this call, `bytes` points to `len` readable bytes, and `written` is valid.
    let ok = unsafe {
        WriteFile(
            handle as HANDLE,
            bytes.as_ptr(),
            len,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        RawWriteOutcome::Written(written as usize)
    } else {
        // SAFETY: `GetLastError` is always safe to call after a failed Win32 API call.
        RawWriteOutcome::Win32Error(unsafe { GetLastError() })
    }
}

fn cancel_synchronous_io(thread_handle: RawHandle) -> Result<(), u32> {
    // SAFETY: `thread_handle` is a valid duplicated Win32 thread handle owned by
    // `BoundedWindowsColorWriter` with `DUPLICATE_SAME_ACCESS`.
    let ok = unsafe { CancelSynchronousIo(thread_handle as HANDLE) };
    if ok != 0 {
        Ok(())
    } else {
        // SAFETY: `GetLastError` is always safe to call after a failed Win32 API call.
        Err(unsafe { GetLastError() })
    }
}

fn check_host_pipe_console_mode(handle: RawHandle) -> Result<u32, u32> {
    let mut mode: u32 = 0;
    // SAFETY: `handle` is a live OS handle and `mode` is a valid writable `u32`.
    let ok = unsafe { GetConsoleMode(handle as HANDLE, &mut mode) };
    if ok != 0 {
        Ok(mode)
    } else {
        // SAFETY: `GetLastError` is always safe to call after a failed Win32 API call.
        Err(unsafe { GetLastError() })
    }
}

fn create_sync_pipe(buffer_size: u32) -> std::io::Result<(File, OwnedHandle)> {
    let mut read_handle: HANDLE = std::ptr::null_mut();
    let mut write_handle: HANDLE = std::ptr::null_mut();
    // SAFETY: `read_handle` and `write_handle` are valid out-pointers and
    // `lpPipeAttributes` may be null for default non-inheritable anonymous pipes.
    let ok = unsafe {
        CreatePipe(
            &mut read_handle,
            &mut write_handle,
            std::ptr::null(),
            buffer_size,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `CreatePipe` succeeded and returned two newly created, owned handles.
    let reader = unsafe { File::from_raw_handle(read_handle as RawHandle) };
    // SAFETY: `write_handle` is distinct from `read_handle` and owned by the caller.
    let writer = unsafe { OwnedHandle::from_raw_handle(write_handle as RawHandle) };
    Ok((reader, writer))
}

fn saturate_sync_pipe(handle: RawHandle) -> std::io::Result<usize> {
    let mut nowait = PIPE_NOWAIT;
    // SAFETY: `handle` is an open anonymous pipe write handle and `nowait` is a valid mode pointer.
    let ok = unsafe {
        SetNamedPipeHandleState(
            handle as HANDLE,
            &mut nowait,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }

    let mut total = 0usize;
    let mut write_err = None;
    for chunk in [&[b'x'; 64][..], &[b'x'; 1][..]] {
        loop {
            match write_file_once(handle, chunk) {
                RawWriteOutcome::Written(0) => break,
                RawWriteOutcome::Written(n) => {
                    total += n;
                    if total >= 1024 * 1024 {
                        write_err = Some(std::io::Error::other(
                            "anonymous pipe did not saturate within 1 MiB",
                        ));
                        break;
                    }
                }
                RawWriteOutcome::Win32Error(code) if code == ERROR_NO_DATA => break,
                RawWriteOutcome::Win32Error(code) => {
                    write_err = Some(std::io::Error::from_raw_os_error(code as i32));
                    break;
                }
            }
        }
        if write_err.is_some() {
            break;
        }
    }

    let mut wait = PIPE_WAIT;
    // SAFETY: Restoring `PIPE_WAIT` returns the anonymous pipe to blocking synchronous I/O.
    let restore_ok = unsafe {
        SetNamedPipeHandleState(
            handle as HANDLE,
            &mut wait,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if restore_ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    if let Some(err) = write_err {
        return Err(err);
    }
    Ok(total)
}

fn wide_nul_to_os_string(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

fn fingerprint_file(path: PathBuf) -> std::io::Result<FileFingerprint> {
    let mut file = File::open(&path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(FileFingerprint {
        path,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn snapshot_loaded_modules() -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut snapshot = INVALID_HANDLE_VALUE;
    let mut last_err = None;
    for _ in 0..10 {
        // SAFETY: Passing `0` for `th32ProcessID` snapshots modules of the current process.
        snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, 0) };
        if snapshot != INVALID_HANDLE_VALUE {
            break;
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_BAD_LENGTH as i32) {
            return Err(err);
        }
        last_err = Some(err);
        thread::sleep(Duration::from_millis(1));
    }
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(last_err.unwrap_or_else(std::io::Error::last_os_error));
    }
    // SAFETY: `snapshot` is a valid non-invalid snapshot handle to close on drop.
    let snapshot_guard = unsafe { OwnedHandle::from_raw_handle(snapshot as RawHandle) };

    // SAFETY: `MODULEENTRY32W` is a plain C struct; zero-initialization plus setting
    // `dwSize` is required by `Module32FirstW`.
    let mut entry: MODULEENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(std::mem::size_of::<MODULEENTRY32W>())
        .expect("MODULEENTRY32W size fits in u32");

    let mut modules = Vec::new();
    // SAFETY: `snapshot_guard` is a valid snapshot handle and `entry.dwSize` is initialized.
    let mut ok = unsafe { Module32FirstW(snapshot_guard.as_raw_handle() as HANDLE, &mut entry) };
    while ok != 0 {
        let name = wide_nul_to_os_string(&entry.szModule)
            .to_string_lossy()
            .to_ascii_lowercase();
        let path = PathBuf::from(wide_nul_to_os_string(&entry.szExePath));
        modules.push((name, path));
        // SAFETY: `snapshot_guard` and `entry` remain valid for `Module32NextW`.
        ok = unsafe { Module32NextW(snapshot_guard.as_raw_handle() as HANDLE, &mut entry) };
    }
    // SAFETY: `GetLastError` inspects why `Module32FirstW`/`Module32NextW` terminated.
    let err = unsafe { GetLastError() };
    if err != ERROR_NO_MORE_FILES {
        return Err(std::io::Error::from_raw_os_error(err as i32));
    }
    Ok(modules)
}

fn snapshot_direct_console_host_children() -> std::io::Result<Vec<u32>> {
    // SAFETY: `GetCurrentProcessId` takes no parameters and never fails.
    let current_pid = unsafe { GetCurrentProcessId() };
    // SAFETY: `TH32CS_SNAPPROCESS` with process id 0 snapshots all processes.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `snapshot` is a valid snapshot handle to close on drop.
    let snapshot_guard = unsafe { OwnedHandle::from_raw_handle(snapshot as RawHandle) };

    // SAFETY: `PROCESSENTRY32W` is a plain C struct; zero-init + `dwSize` is required.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = u32::try_from(std::mem::size_of::<PROCESSENTRY32W>())
        .expect("PROCESSENTRY32W size fits in u32");

    let mut pids = Vec::new();
    // SAFETY: `snapshot_guard` is valid and `entry.dwSize` is initialized.
    let mut ok = unsafe { Process32FirstW(snapshot_guard.as_raw_handle() as HANDLE, &mut entry) };
    while ok != 0 {
        if entry.th32ParentProcessID == current_pid {
            let exe = wide_nul_to_os_string(&entry.szExeFile)
                .to_string_lossy()
                .to_ascii_lowercase();
            if exe == "conhost.exe" || exe == "openconsole.exe" {
                pids.push(entry.th32ProcessID);
            }
        }
        // SAFETY: `snapshot_guard` and `entry` remain valid for `Process32NextW`.
        ok = unsafe { Process32NextW(snapshot_guard.as_raw_handle() as HANDLE, &mut entry) };
    }
    // SAFETY: `GetLastError` inspects why process enumeration stopped.
    let err = unsafe { GetLastError() };
    if err != ERROR_NO_MORE_FILES {
        return Err(std::io::Error::from_raw_os_error(err as i32));
    }
    Ok(pids)
}

fn query_process_image_path(pid: u32) -> std::io::Result<PathBuf> {
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` requests read-only image query rights.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `handle` is a valid newly opened process handle to close on drop.
    let process = unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) };
    let mut buf = vec![0u16; 32768];
    let mut len = u32::try_from(buf.len()).expect("buffer len fits in u32");
    // SAFETY: `process` is open and `buf` has capacity `len` UTF-16 code units.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle() as HANDLE,
            0,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    buf.truncate(len as usize);
    Ok(PathBuf::from(OsString::from_wide(&buf)))
}

fn wait_for_output_substring(
    captured: &(Mutex<String>, Condvar),
    needle: &str,
    timeout: Duration,
) -> bool {
    let deadline = Instant::now() + timeout;
    let mut guard = captured.0.lock().expect("capture mutex poisoned");
    loop {
        if guard.contains(needle) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let (next_guard, _) = captured
            .1
            .wait_timeout(guard, deadline - now)
            .expect("capture mutex poisoned");
        guard = next_guard;
    }
}

fn probe_portable_pty_conpty_qualification() -> std::io::Result<PortablePtyQualification> {
    let hosts_before = snapshot_direct_console_host_children()?;
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 30,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| std::io::Error::other(format!("openpty failed: {err}")))?;

    let modules = snapshot_loaded_modules()?;
    let kernel32_path = modules
        .iter()
        .find(|(name, _)| name == "kernel32.dll")
        .map(|(_, path)| path.clone())
        .ok_or_else(|| std::io::Error::other("kernel32.dll not found in loaded modules"))?;
    let loaded_conpty_dll = match modules
        .iter()
        .find(|(name, _)| name == "conpty.dll")
        .map(|(_, path)| path.clone())
    {
        Some(path) => Some(fingerprint_file(path)?),
        None => None,
    };
    let kernel32 = fingerprint_file(kernel32_path)?;

    let hosts_after = snapshot_direct_console_host_children()?;
    let new_hosts: Vec<u32> = hosts_after
        .into_iter()
        .filter(|pid| !hosts_before.contains(pid))
        .collect();
    let mut resolved_paths: Vec<PathBuf> = Vec::new();
    for pid in new_hosts {
        // Ignore a short-lived sibling-test console host that exited between
        // snapshotting and image lookup when running tests in parallel.
        if let Ok(path) = query_process_image_path(pid) {
            if !resolved_paths.iter().any(|existing| {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            }) {
                resolved_paths.push(path);
            }
        }
    }
    if resolved_paths.len() > 1 {
        return Err(std::io::Error::other(format!(
            "ambiguous console-host executable images created by openpty: {resolved_paths:?}"
        )));
    }
    let console_host_child = match resolved_paths.into_iter().next() {
        Some(path) => Some(fingerprint_file(path)?),
        None => None,
    };

    // Spawn a disposable built-in cmd.exe command to verify ordinary output,
    // ordinary input round-trip, and clean end-of-process teardown.
    let mut cmd = CommandBuilder::new("cmd.exe");
    cmd.args([
        "/d",
        "/c",
        "echo OW_CONPTY_READY& set /p OW_LINE=& call echo OW_GOT=%OW_LINE%",
    ]);
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|err| std::io::Error::other(format!("spawn_command failed: {err}")))?;
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|err| std::io::Error::other(format!("try_clone_reader failed: {err}")))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|err| std::io::Error::other(format!("take_writer failed: {err}")))?;

    let captured = Arc::new((Mutex::new(String::new()), Condvar::new()));
    let reader_captured = Arc::clone(&captured);
    let reader_thread = thread::Builder::new()
        .name("win-conpty-drain-test".to_string())
        .spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&chunk[..n]);
                        let mut guard = reader_captured.0.lock().expect("capture mutex poisoned");
                        guard.push_str(&text);
                        reader_captured.1.notify_all();
                    }
                    Err(_) => break,
                }
            }
        })?;

    if !wait_for_output_substring(&captured, "OW_CONPTY_READY", Duration::from_secs(5)) {
        let _ = child.kill();
        drop(writer);
        drop(pair.master);
        let _ = reader_thread.join();
        let seen = captured.0.lock().expect("capture mutex poisoned").clone();
        return Err(std::io::Error::other(format!(
            "timed out waiting for OW_CONPTY_READY; captured={seen:?}"
        )));
    }

    if let Err(err) = writer
        .write_all(b"ow-input-ok\r\n")
        .and_then(|()| writer.flush())
    {
        let _ = child.kill();
        drop(writer);
        drop(pair.master);
        let _ = reader_thread.join();
        return Err(err);
    }

    if !wait_for_output_substring(&captured, "OW_GOT=ow-input-ok", Duration::from_secs(5)) {
        let _ = child.kill();
        drop(writer);
        drop(pair.master);
        let _ = reader_thread.join();
        let seen = captured.0.lock().expect("capture mutex poisoned").clone();
        return Err(std::io::Error::other(format!(
            "timed out waiting for OW_GOT=ow-input-ok; captured={seen:?}"
        )));
    }

    let status = match child.wait() {
        Ok(status) => status,
        Err(err) => {
            let _ = child.kill();
            drop(writer);
            drop(pair.master);
            let _ = reader_thread.join();
            return Err(err);
        }
    };
    if !status.success() {
        drop(writer);
        drop(pair.master);
        let _ = reader_thread.join();
        return Err(std::io::Error::other(format!(
            "cmd.exe exited with non-zero status: {status:?}"
        )));
    }

    // Drop the ConPTY master (closing the pseudo console) and verify that a late
    // write on the detached writer fails closed immediately without hanging.
    drop(pair.master);
    let _ = reader_thread.join();
    let post_close_write_os_error = match writer.write(b"\x1b]11;rgb:0000/0000/0000\x1b\\") {
        Ok(_) => None,
        Err(err) => err.raw_os_error(),
    };
    drop(writer);

    let ordinary_io_output = captured.0.lock().expect("capture mutex poisoned").clone();
    Ok(PortablePtyQualification {
        loaded_conpty_dll,
        kernel32,
        console_host_child,
        ordinary_io_output,
        post_close_write_os_error,
    })
}

fn file_name_lower(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_reply(mode: TerminalColorMode, query: ColorQuery) -> FixedColorReply {
        FixedColorReply::for_query(
            TerminalColorBinding {
                mode,
                reply_palette: Some(TerminalColorReplyPalette::PhosphorV1),
            },
            query,
        )
        .unwrap()
    }

    #[test]
    fn windows_color_writer_unavailable_or_unsafe_check_sends_zero_bytes() {
        let (mut reader, writer_handle) = create_sync_pipe(4096).unwrap();
        let mode_err = check_host_pipe_console_mode(writer_handle.as_raw_handle()).unwrap_err();
        assert_eq!(mode_err, ERROR_INVALID_HANDLE);

        let mut writer = BoundedWindowsColorWriter::new(writer_handle).unwrap();
        let reply = make_reply(TerminalColorMode::Light, ColorQuery::Background);
        let cancelled = AtomicBool::new(false);

        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                SafetyCheck::Unavailable
            }),
            ReplyAttempt::DroppedSafetyCheck(SafetyCheck::Unavailable)
        );
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                SafetyCheck::UnsafeMode
            }),
            ReplyAttempt::DroppedSafetyCheck(SafetyCheck::UnsafeMode)
        );
        assert_eq!(writer.write_attempts(), 0);

        // Pre-dispatch cancellation also sends zero bytes.
        cancelled.store(true, Ordering::Release);
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                SafetyCheck::Eligible
            }),
            ReplyAttempt::DroppedCancelled
        );
        assert_eq!(writer.write_attempts(), 0);

        // A valid eligible attempt writes the exact 25-byte fixed reply once.
        cancelled.store(false, Ordering::Release);
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(100), &cancelled, || {
                SafetyCheck::Eligible
            }),
            ReplyAttempt::Accepted
        );
        assert_eq!(writer.write_attempts(), 1);
        drop(writer);

        let mut received = Vec::new();
        reader.read_to_end(&mut received).unwrap();
        assert_eq!(received.as_slice(), &reply.0);
    }

    fn wait_for_write_attempt(shared: &WorkerShared, expected: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while shared.write_attempts.load(Ordering::Acquire) < expected {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for worker write attempt #{expected}"
            );
            thread::sleep(Duration::from_millis(1));
        }
        // Allow the worker thread to enter the kernel WriteFile wait.
        thread::sleep(Duration::from_millis(15));
    }

    #[test]
    fn windows_color_writer_bounds_backpressure_and_never_retries_ambiguous_write() {
        let (reader, writer_handle) = create_sync_pipe(512).unwrap();
        let filled = saturate_sync_pipe(writer_handle.as_raw_handle()).unwrap();
        assert!(
            filled > 0,
            "expected pipe buffer to accept bytes before saturation"
        );

        let mut writer = BoundedWindowsColorWriter::new(writer_handle).unwrap();
        let reply = make_reply(TerminalColorMode::Light, ColorQuery::Background);
        let cancelled = AtomicBool::new(false);

        let started = Instant::now();
        let outcome = writer.try_reply(&reply, Duration::from_millis(150), &cancelled, || {
            SafetyCheck::Eligible
        });
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(1500),
            "bounded reply writer exceeded deadline: {elapsed:?}"
        );
        match outcome {
            ReplyAttempt::Aborted {
                reason: AbortReason::Deadline,
                cancel_invoked: true,
                settled: Some(RawWriteOutcome::Win32Error(code)),
            } => {
                assert_eq!(code, ERROR_OPERATION_ABORTED);
            }
            other => panic!("expected deadline abort with ERROR_OPERATION_ABORTED, got {other:?}"),
        }
        assert_eq!(writer.write_attempts(), 1);

        // Poisoned after an ambiguous/aborted write: never retries even if eligible again.
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                SafetyCheck::Eligible
            }),
            ReplyAttempt::DroppedAfterAmbiguousWrite
        );
        assert_eq!(writer.write_attempts(), 1);

        drop(writer);
        drop(reader);
    }

    #[test]
    fn windows_color_writer_aborts_inflight_write_on_cancellation_without_retry() {
        let (reader, writer_handle) = create_sync_pipe(512).unwrap();
        let filled = saturate_sync_pipe(writer_handle.as_raw_handle()).unwrap();
        assert!(
            filled > 0,
            "expected pipe buffer to accept bytes before saturation"
        );

        let mut writer = BoundedWindowsColorWriter::new(writer_handle).unwrap();
        let reply = make_reply(TerminalColorMode::Dark, ColorQuery::Foreground);
        let cancelled = Arc::new(AtomicBool::new(false));
        let shared = writer.write_attempts_counter();

        let cancel_trigger = cancelled.clone();
        let canceller = thread::spawn(move || {
            wait_for_write_attempt(&shared, 1, Duration::from_secs(1));
            cancel_trigger.store(true, Ordering::Release);
        });

        let started = Instant::now();
        let outcome = writer.try_reply(&reply, Duration::from_secs(2), &cancelled, || {
            SafetyCheck::Eligible
        });
        let elapsed = started.elapsed();
        canceller.join().unwrap();
        assert!(
            elapsed < Duration::from_millis(1500),
            "cancellation did not abort blocked write promptly: {elapsed:?}"
        );
        match outcome {
            ReplyAttempt::Aborted {
                reason: AbortReason::Cancelled,
                cancel_invoked: true,
                settled: Some(RawWriteOutcome::Win32Error(code)),
            } => {
                assert_eq!(code, ERROR_OPERATION_ABORTED);
            }
            other => {
                panic!("expected cancellation abort with ERROR_OPERATION_ABORTED, got {other:?}")
            }
        }
        assert_eq!(writer.write_attempts(), 1);
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                SafetyCheck::Eligible
            }),
            ReplyAttempt::DroppedAfterAmbiguousWrite
        );
        assert_eq!(writer.write_attempts(), 1);

        drop(writer);
        drop(reader);
    }

    #[test]
    fn windows_color_writer_wakes_on_inflight_peer_exit_without_retry() {
        let (reader, writer_handle) = create_sync_pipe(512).unwrap();
        let filled = saturate_sync_pipe(writer_handle.as_raw_handle()).unwrap();
        assert!(
            filled > 0,
            "expected pipe buffer to accept bytes before saturation"
        );

        let mut writer = BoundedWindowsColorWriter::new(writer_handle).unwrap();
        let reply = make_reply(TerminalColorMode::Dark, ColorQuery::Background);
        let cancelled = AtomicBool::new(false);
        let shared = writer.write_attempts_counter();

        let closer = thread::spawn(move || {
            wait_for_write_attempt(&shared, 1, Duration::from_secs(1));
            drop(reader);
        });

        let started = Instant::now();
        let outcome = writer.try_reply(&reply, Duration::from_secs(2), &cancelled, || {
            SafetyCheck::Eligible
        });
        let elapsed = started.elapsed();
        closer.join().unwrap();
        assert!(
            elapsed < Duration::from_millis(1500),
            "peer exit did not wake blocked write promptly: {elapsed:?}"
        );
        match outcome {
            ReplyAttempt::PeerClosed { win32_error } => {
                assert!(
                    win32_error == ERROR_BROKEN_PIPE || win32_error == ERROR_NO_DATA,
                    "unexpected Win32 peer-closed code: {win32_error}"
                );
                assert_eq!(writer.write_attempts(), 1);
                assert_eq!(
                    writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                        SafetyCheck::Eligible
                    }),
                    ReplyAttempt::DroppedAfterAmbiguousWrite
                );
                assert_eq!(writer.write_attempts(), 1);
            }
            // On Windows NPFS, closing the read end of a saturated anonymous pipe can
            // drain the queued buffer and unblock the pending WriteFile with success
            // before subsequent writes observe ERROR_NO_DATA / ERROR_BROKEN_PIPE.
            ReplyAttempt::Accepted => {
                assert_eq!(writer.write_attempts(), 1);
                match writer.try_reply(&reply, Duration::from_millis(100), &cancelled, || {
                    SafetyCheck::Eligible
                }) {
                    ReplyAttempt::PeerClosed { win32_error } => {
                        assert!(
                            win32_error == ERROR_BROKEN_PIPE || win32_error == ERROR_NO_DATA,
                            "unexpected Win32 peer-closed code after peer exit: {win32_error}"
                        );
                    }
                    other => {
                        panic!("expected PeerClosed on write after peer exit, got {other:?}")
                    }
                }
                assert_eq!(writer.write_attempts(), 2);
                assert_eq!(
                    writer.try_reply(&reply, Duration::from_millis(50), &cancelled, || {
                        SafetyCheck::Eligible
                    }),
                    ReplyAttempt::DroppedAfterAmbiguousWrite
                );
                assert_eq!(writer.write_attempts(), 2);
            }
            other => panic!("unexpected outcome when peer exits mid-write: {other:?}"),
        }
    }

    #[test]
    fn windows_color_writer_reports_peer_closed_on_broken_pipe_without_retry() {
        let (reader, writer_handle) = create_sync_pipe(4096).unwrap();
        drop(reader);
        let mut writer = BoundedWindowsColorWriter::new(writer_handle).unwrap();
        let reply = make_reply(TerminalColorMode::Light, ColorQuery::Foreground);
        let cancelled = AtomicBool::new(false);

        let outcome = writer.try_reply(&reply, Duration::from_millis(100), &cancelled, || {
            SafetyCheck::Eligible
        });
        match outcome {
            ReplyAttempt::PeerClosed { win32_error } => {
                assert!(
                    win32_error == ERROR_BROKEN_PIPE || win32_error == ERROR_NO_DATA,
                    "unexpected Win32 peer-closed code: {win32_error}"
                );
            }
            other => panic!("expected PeerClosed on closed pipe, got {other:?}"),
        }
        assert_eq!(writer.write_attempts(), 1);
        assert_eq!(
            writer.try_reply(&reply, Duration::from_millis(100), &cancelled, || {
                SafetyCheck::Eligible
            }),
            ReplyAttempt::DroppedAfterAmbiguousWrite
        );
        assert_eq!(writer.write_attempts(), 1);
    }

    #[test]
    fn windows_portable_pty_identifies_console_host_and_preserves_ordinary_io() {
        let qual = probe_portable_pty_conpty_qualification().unwrap();
        eprintln!(
            "PORTABLE_PTY_EVIDENCE loaded_conpty_dll={:?} kernel32={} ({}) console_host_child={:?} post_close_write_os_error={:?}",
            qual.loaded_conpty_dll,
            qual.kernel32.path.display(),
            qual.kernel32.sha256,
            qual.console_host_child,
            qual.post_close_write_os_error
        );

        assert!(
            qual.kernel32.path.is_file(),
            "expected existing kernel32 path, got {:?}",
            qual.kernel32.path
        );
        assert_eq!(file_name_lower(&qual.kernel32.path), "kernel32.dll");
        assert_eq!(qual.kernel32.sha256.len(), 64);

        let host = qual
            .console_host_child
            .as_ref()
            .expect("expected portable-pty openpty to spawn a direct console-host child");
        assert!(host.path.is_file());
        let host_name = file_name_lower(&host.path);
        assert!(
            host_name == "conhost.exe" || host_name == "openconsole.exe",
            "unexpected console-host executable: {}",
            host.path.display()
        );
        assert_eq!(host.sha256.len(), 64);

        assert!(qual.ordinary_io_output.contains("OW_CONPTY_READY"));
        assert!(qual.ordinary_io_output.contains("OW_GOT=ow-input-ok"));
        assert!(
            matches!(
                qual.post_close_write_os_error,
                Some(code) if code == ERROR_BROKEN_PIPE as i32 || code == ERROR_NO_DATA as i32
            ),
            "expected broken-pipe/no-data on write after ClosePseudoConsole, got {:?}",
            qual.post_close_write_os_error
        );
    }
}
