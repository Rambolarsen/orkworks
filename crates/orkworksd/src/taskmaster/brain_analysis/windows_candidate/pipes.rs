use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{self, NonNull},
    thread,
    time::Duration,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_BROKEN_PIPE, ERROR_HANDLE_EOF, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING,
        ERROR_NOT_FOUND, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE,
        INVALID_HANDLE_VALUE,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{
        CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_FIRST_PIPE_INSTANCE,
        FILE_FLAG_OVERLAPPED, FILE_READ_ATTRIBUTES, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
        PIPE_ACCESS_OUTBOUND,
    },
    System::{
        Pipes::{
            CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_WAIT,
        },
        Threading::CreateEventW,
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
    },
};

const TRANSFER_SIZE: usize = 16 * 1024;

pub(super) struct NativePipes {
    child_ends: Option<[OwnedHandle; 3]>,
    stdin: Option<PipeIo>,
    input: Vec<u8>,
    written: usize,
    stdout: Capture,
    stderr: Capture,
    polling: bool,
}

impl NativePipes {
    pub(super) fn new(
        input: Vec<u8>,
        stdout_limit: usize,
        stderr_limit: usize,
    ) -> io::Result<Self> {
        Self::with_child_inheritance(input, stdout_limit, stderr_limit, true)
    }

    pub(super) fn new_isolated(
        input: Vec<u8>,
        stdout_limit: usize,
        stderr_limit: usize,
    ) -> io::Result<Self> {
        Self::with_child_inheritance(input, stdout_limit, stderr_limit, false)
    }

    fn with_child_inheritance(
        input: Vec<u8>,
        stdout_limit: usize,
        stderr_limit: usize,
        inheritable: bool,
    ) -> io::Result<Self> {
        let (stdin, child_stdin) = pipe(PIPE_ACCESS_OUTBOUND, GENERIC_READ, inheritable)?;
        let (stdout, child_stdout) = pipe(
            PIPE_ACCESS_INBOUND,
            GENERIC_WRITE | FILE_READ_ATTRIBUTES,
            inheritable,
        )?;
        let (stderr, child_stderr) = pipe(
            PIPE_ACCESS_INBOUND,
            GENERIC_WRITE | FILE_READ_ATTRIBUTES,
            inheritable,
        )?;
        Ok(Self {
            child_ends: Some([child_stdin, child_stdout, child_stderr]),
            stdin: Some(stdin),
            input,
            written: 0,
            stdout: Capture::new(stdout, stdout_limit, "stdout"),
            stderr: Capture::new(stderr, stderr_limit, "stderr"),
            polling: true,
        })
    }

    pub(super) fn child_handles(&self) -> [&OwnedHandle; 3] {
        let [stdin, stdout, stderr] = self
            .child_ends
            .as_ref()
            .expect("child endpoint handles are only used before closing them");
        [stdin, stdout, stderr]
    }

    pub(super) fn close_child_ends(&mut self) {
        self.child_ends = None;
    }

    pub(super) fn poll(&mut self) -> io::Result<Option<(Vec<u8>, Vec<u8>)>> {
        if !self.polling {
            return Ok(None);
        }
        self.poll_stdin()?;
        self.stdout.poll()?;
        self.stderr.poll()?;
        if self.stdin.is_some() || !self.stdout.eof || !self.stderr.eof {
            return Ok(None);
        }
        self.polling = false;
        Ok(Some((
            std::mem::take(&mut self.stdout.bytes),
            std::mem::take(&mut self.stderr.bytes),
        )))
    }

    fn poll_stdin(&mut self) -> io::Result<()> {
        let Some(pipe) = &mut self.stdin else {
            return Ok(());
        };
        if self.written < self.input.len() {
            let remaining = &self.input[self.written..];
            match pipe.poll(Transfer::Write(
                &remaining[..remaining.len().min(TRANSFER_SIZE)],
            )) {
                Ok(None) => return Ok(()),
                Ok(Some(0)) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(Some(written)) => self.written += written,
                Err(error) if peer_closed(&error) => {
                    // The existing capture path lets a child finish without consuming stdin.
                    self.stdin = None;
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
        if self.written == self.input.len() {
            self.stdin = None;
        }
        Ok(())
    }

    pub(super) fn cancel_and_poll(&mut self) -> io::Result<bool> {
        self.polling = false;
        let stdin = self
            .stdin
            .as_mut()
            .map_or(Ok(true), PipeIo::cancel_and_poll);
        let stdout = self.stdout.pipe.cancel_and_poll();
        let stderr = self.stderr.pipe.cancel_and_poll();
        // Service every stream even when another stream's cancellation fails.
        Ok(stdin? & stdout? & stderr?)
    }
}

struct Capture {
    pipe: PipeIo,
    limit: usize,
    name: &'static str,
    bytes: Vec<u8>,
    eof: bool,
}

impl Capture {
    fn new(pipe: PipeIo, limit: usize, name: &'static str) -> Self {
        Self {
            pipe,
            limit,
            name,
            bytes: Vec::new(),
            eof: false,
        }
    }

    fn poll(&mut self) -> io::Result<()> {
        if self.eof {
            return Ok(());
        }
        // Read at most the remaining budget plus one byte to distinguish exact
        // capacity followed by EOF from output that exceeds the limit.
        let remaining = self.limit - self.bytes.len();
        let requested = remaining.saturating_add(1).min(TRANSFER_SIZE);
        match self.pipe.poll(Transfer::Read(requested)) {
            Ok(None) => Ok(()),
            Ok(Some(read)) if read <= remaining => {
                self.bytes.extend_from_slice(self.pipe.read_bytes(read));
                Ok(())
            }
            Ok(Some(_)) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("fixture {} exceeds its capture limit", self.name),
            )),
            Err(error) if peer_closed(&error) => {
                self.eof = true;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

fn peer_closed(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error().map(|code| code as u32),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_HANDLE_EOF)
    )
}

fn pipe(access: u32, child_access: u32, inheritable: bool) -> io::Result<(PipeIo, OwnedHandle)> {
    let name: Vec<u16> = format!(r"\\.\pipe\orkworks-brain-fixture-{}", uuid::Uuid::new_v4())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: name is NUL-terminated, and NULL security attributes prevent
    // inheritance of the server handle.
    let server = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            access | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            TRANSFER_SIZE as u32,
            TRANSFER_SIZE as u32,
            0,
            ptr::null(),
        )
    };
    if server == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned an owned server handle.
    let server = unsafe { OwnedHandle::from_raw_handle(server) };
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: inheritable.into(),
    };
    // SAFETY: name and attributes are valid for the call. Opening the one
    // available client endpoint establishes the connection. The pairing does
    // not disconnect or accept another client for the lifetime of the server.
    let child = unsafe {
        CreateFileW(
            name.as_ptr(),
            child_access,
            0,
            &attributes,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if child == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateFileW returned an owned client handle.
    let child = unsafe { OwnedHandle::from_raw_handle(child) };
    Ok((PipeIo::new(server)?, child))
}

struct OperationStorage {
    overlapped: OVERLAPPED,
    bytes: [u8; TRANSFER_SIZE],
}

enum Transfer<'a> {
    Read(usize),
    Write(&'a [u8]),
}

struct PipeIo {
    handle: OwnedHandle,
    event: OwnedHandle,
    // Raw ownership keeps the allocation stable and avoids Rust references
    // to storage that the kernel may be accessing while I/O is pending.
    storage: NonNull<OperationStorage>,
    pending: bool,
    cancel_requested: bool,
}

impl PipeIo {
    fn new(handle: OwnedHandle) -> io::Result<Self> {
        // SAFETY: no optional arguments are present. The manual-reset event
        // belongs to this single operation slot and starts nonsignaled.
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: CreateEventW returned an owned event handle.
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        let storage = NonNull::from(Box::leak(Box::new(OperationStorage {
            overlapped: OVERLAPPED::default(),
            bytes: [0; TRANSFER_SIZE],
        })));
        Ok(Self {
            handle,
            event,
            storage,
            pending: false,
            cancel_requested: false,
        })
    }

    fn overlapped(&self) -> *mut OVERLAPPED {
        // SAFETY: PipeIo owns a live, stable allocation and only derives a raw
        // field pointer here. This does not read or write operation storage.
        unsafe { ptr::addr_of_mut!((*self.storage.as_ptr()).overlapped) }
    }

    fn bytes(&self) -> *mut u8 {
        // SAFETY: the allocation stays live and stable through completion.
        unsafe { ptr::addr_of_mut!((*self.storage.as_ptr()).bytes).cast::<u8>() }
    }

    fn poll(&mut self, transfer: Transfer<'_>) -> io::Result<Option<usize>> {
        if self.pending {
            return self.observe_completion();
        }
        let handle = self.handle.as_raw_handle();
        let overlapped = self.overlapped();
        let buffer = self.bytes();
        // SAFETY: there is no outstanding I/O. This slot, its buffer and both
        // handles remain live until any newly issued operation completes.
        unsafe {
            overlapped.write(OVERLAPPED {
                hEvent: self.event.as_raw_handle(),
                ..Default::default()
            });
        }
        let started = match transfer {
            Transfer::Read(length) => {
                // SAFETY: length is bounded by the capture caller, and all
                // storage and handles outlive synchronous and pending reads.
                unsafe { ReadFile(handle, buffer, length as u32, ptr::null_mut(), overlapped) }
            }
            Transfer::Write(bytes) => {
                // SAFETY: bytes is bounded by the stdin caller. Copying into
                // the slot's own allocation keeps its contents frozen until
                // Windows completes the write.
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
                    WriteFile(
                        handle,
                        buffer,
                        bytes.len() as u32,
                        ptr::null_mut(),
                        overlapped,
                    )
                }
            }
        };
        if started == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(error);
            }
            self.pending = true;
            return Ok(None);
        }
        self.pending = true;
        self.observe_completion()
    }

    fn observe_completion(&mut self) -> io::Result<Option<usize>> {
        let mut transferred = 0;
        // SAFETY: this is the same live pipe and OVERLAPPED slot supplied to
        // the transfer. FALSE asks Windows to report without waiting.
        let result = unsafe {
            GetOverlappedResult(
                self.handle.as_raw_handle(),
                self.overlapped(),
                &mut transferred,
                0,
            )
        };
        if result == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_IO_INCOMPLETE as i32) {
                return Ok(None);
            }
            self.pending = false;
            return Err(error);
        }
        self.pending = false;
        Ok(Some(transferred as usize))
    }

    fn read_bytes(&self, length: usize) -> &[u8] {
        assert!(!self.pending && length <= TRANSFER_SIZE);
        // SAFETY: the completed operation no longer accesses the initialized
        // buffer. The slice borrows this slot, keeping it alive and preventing
        // another transfer until the borrow ends.
        unsafe { std::slice::from_raw_parts(self.bytes(), length) }
    }

    fn cancel_and_poll(&mut self) -> io::Result<bool> {
        if !self.pending {
            return Ok(true);
        }
        let cancel = if self.cancel_requested {
            Ok(())
        } else {
            self.request_cancel()
        };
        self.cancel_requested = cancel.is_ok();
        // Cancellation request success and ERROR_NOT_FOUND are not completions.
        // During teardown any actual I/O result is terminal, including failure.
        let _ = self.observe_completion();
        cancel.map(|()| !self.pending)
    }

    fn request_cancel(&self) -> io::Result<()> {
        // SAFETY: this is the original pipe and operation slot. Both stay
        // live until operation completion is confirmed.
        if unsafe { CancelIoEx(self.handle.as_raw_handle(), self.overlapped()) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for PipeIo {
    fn drop(&mut self) {
        // The owner normally observes completion before dropping the pipes.
        // On unwinding, keep ownership here until the kernel releases the slot.
        while self.pending {
            let _ = self.cancel_and_poll();
            if self.pending {
                thread::sleep(Duration::from_millis(1));
            }
        }
        // SAFETY: only this PipeIo owns the allocation, and no pending I/O
        // can still access its OVERLAPPED record or buffer.
        unsafe { drop(Box::from_raw(self.storage.as_ptr())) };
    }
}

#[cfg(test)]
mod tests {
    use super::super::process::{NativeLaunch, NativeProcess};
    use super::NativePipes;
    use std::{
        fs::{self, File},
        io::{self, Read, Write},
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    fn until_ready<T>(mut poll: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(result) = poll()? {
                return Ok(result);
            }
            assert!(Instant::now() < deadline, "pipe completion timed out");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn capture_completes_and_closes_stdin_after_writing() {
        let mut pipes = NativePipes::new(b"prompt".to_vec(), 3, 3).unwrap();
        let [stdin, stdout, stderr] = pipes.child_handles();
        let mut stdin = File::from(stdin.try_clone().unwrap());
        File::from(stdout.try_clone().unwrap())
            .write_all(b"out")
            .unwrap();
        File::from(stderr.try_clone().unwrap())
            .write_all(b"err")
            .unwrap();
        pipes.close_child_ends();
        let (stdout, stderr) = until_ready(|| pipes.poll()).unwrap();
        assert_eq!(stdout, b"out");
        assert_eq!(stderr, b"err");
        let mut input = [0; 16];
        assert_eq!(stdin.read(&mut input).unwrap(), 6);
        assert_eq!(&input[..6], b"prompt");
        assert_eq!(stdin.read(&mut input).unwrap(), 0);
        assert!(pipes.poll().unwrap().is_none());
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn rejects_output_over_the_capture_limit() {
        let mut pipes = NativePipes::new(Vec::new(), 3, 0).unwrap();
        File::from(pipes.child_handles()[1].try_clone().unwrap())
            .write_all(b"over")
            .unwrap();
        pipes.close_child_ends();
        let error = until_ready(|| pipes.poll()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        until_ready(|| pipes.cancel_and_poll().map(|done| done.then_some(()))).unwrap();
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn cancellation_completes_pending_io_with_live_peers() {
        let mut pipes = NativePipes::new(vec![b'x'; 1024 * 1024], 8, 8).unwrap();
        let peers = pipes
            .child_handles()
            .map(|handle| handle.try_clone().unwrap());
        pipes.close_child_ends();
        until_ready(|| {
            assert!(pipes.poll()?.is_none());
            Ok(pipes.stdin.as_ref().filter(|pipe| pipe.pending).map(|_| ()))
        })
        .unwrap();
        assert!(pipes.stdout.pipe.pending);
        assert!(pipes.stderr.pipe.pending);
        until_ready(|| pipes.cancel_and_poll().map(|done| done.then_some(()))).unwrap();
        assert!(pipes.poll().unwrap().is_none());
        drop(peers);
    }

    const INHERITANCE_SENTINEL: &str =
        "taskmaster::brain_analysis::windows_candidate::pipes::tests::inheritance_sentinel";
    const SENTINEL_ROOT: &str = "ORKWORKS_TEST_BRAIN_INHERITANCE_SENTINEL";

    #[test]
    fn inheritance_sentinel() {
        let Some(root) = std::env::var_os(SENTINEL_ROOT) else {
            return;
        };
        let root = PathBuf::from(root);
        fs::write(root.join("ready"), b"ready").unwrap();
        let deadline = Instant::now() + Duration::from_secs(25);
        while !root.join("release").exists() {
            assert!(Instant::now() < deadline, "sentinel release timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for_sentinel(root: &Path) {
        until_ready(|| match fs::read(root.join("ready")) {
            Ok(bytes) if bytes == b"ready" => Ok(Some(())),
            Ok(_) => Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        })
        .unwrap();
    }

    struct ReapSentinel(Child);
    impl Drop for ReapSentinel {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn concurrent_launch_inheritance_is_visible_at_pipe_eof() {
        let program = std::env::current_exe().unwrap();

        let broad_root = tempfile::tempdir().unwrap();
        let mut watched = NativePipes::new(Vec::new(), 8, 8).unwrap();
        let mut command = Command::new(&program);
        crate::providers::set_inference_environment(&mut command);
        let mut broad = ReapSentinel(
            command
                .args(["--exact", INHERITANCE_SENTINEL])
                .env(SENTINEL_ROOT, broad_root.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        wait_for_sentinel(broad_root.path());
        watched.close_child_ends();
        assert!(broad.0.try_wait().unwrap().is_none());
        assert!(watched.poll().unwrap().is_none());
        assert!(watched.stdout.pipe.pending);
        assert!(watched.stderr.pipe.pending);
        fs::write(broad_root.path().join("release"), b"release").unwrap();
        assert!(until_ready(|| broad.0.try_wait()).unwrap().success());
        let (stdout, stderr) = until_ready(|| watched.poll()).unwrap();
        assert!(stdout.is_empty() && stderr.is_empty());

        let limited_root = tempfile::tempdir().unwrap();
        let mut watched = NativePipes::new(Vec::new(), 8, 8).unwrap();
        let mut own_stdio = NativePipes::new(Vec::new(), 4096, 4096).unwrap();
        command.env(SENTINEL_ROOT, limited_root.path());
        let launch = NativeLaunch {
            #[cfg(feature = "windows-brain-qualification")]
            batch: None,
            program,
            args: ["--exact", INHERITANCE_SENTINEL].map(Into::into).into(),
            cwd: limited_root.path().to_path_buf(),
            env: command
                .get_envs()
                .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value.to_owned())))
                .collect(),
        };
        let mut limited = NativeProcess::create(&launch, own_stdio.child_handles()).unwrap();
        own_stdio.close_child_ends();
        limited.assign_job().unwrap();
        limited.resume().unwrap();
        wait_for_sentinel(limited_root.path());
        watched.close_child_ends();
        let (stdout, stderr) = until_ready(|| watched.poll()).unwrap();
        assert!(stdout.is_empty() && stderr.is_empty());
        assert_eq!(limited.exit_code().unwrap(), None);
        fs::write(limited_root.path().join("release"), b"release").unwrap();
        assert_eq!(until_ready(|| limited.exit_code()).unwrap(), 0);
        limited.close_leader();
        until_ready(|| {
            limited
                .active_processes()
                .map(|count| (count == 0).then_some(()))
        })
        .unwrap();
    }

    fn fixture_launch(root: &Path) -> NativeLaunch {
        let program = std::env::current_exe().unwrap();
        let mut command = Command::new(&program);
        crate::providers::set_inference_environment(&mut command);
        command.env(SENTINEL_ROOT, root);
        NativeLaunch {
            #[cfg(feature = "windows-brain-qualification")]
            batch: None,
            program,
            args: ["--exact", INHERITANCE_SENTINEL].map(Into::into).into(),
            cwd: root.to_path_buf(),
            env: command
                .get_envs()
                .filter_map(|(key, value)| value.map(|value| (key.to_owned(), value.to_owned())))
                .collect(),
        }
    }

    fn unrelated_sentinel(root: &Path) -> io::Result<ReapSentinel> {
        let mut command = Command::new(std::env::current_exe()?);
        crate::providers::set_inference_environment(&mut command);
        command
            .args(["--exact", INHERITANCE_SENTINEL])
            .env(SENTINEL_ROOT, root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(ReapSentinel)
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn isolated_launch_reaches_eof_while_unrelated_child_lives() {
        let root = tempfile::tempdir().unwrap();
        let unrelated = tempfile::tempdir().unwrap();
        let mut pipes = NativePipes::new_isolated(Vec::new(), 4096, 4096).unwrap();
        let mut owner = NativeProcess::new().unwrap();
        let mut sentinel = None;
        owner
            .spawn_isolated(
                &fixture_launch(root.path()),
                pipes.child_handles(),
                |_, _| {
                    sentinel = Some(unrelated_sentinel(unrelated.path())?);
                    wait_for_sentinel(unrelated.path());
                    Ok(())
                },
            )
            .unwrap();
        let mut sentinel = sentinel.unwrap();
        pipes.close_child_ends();
        owner.assign_job().unwrap();
        owner.resume().unwrap();
        wait_for_sentinel(root.path());
        fs::write(root.path().join("release"), b"release").unwrap();
        assert_eq!(until_ready(|| owner.exit_code()).unwrap(), 0);
        owner.close_leader();
        let (stdout, stderr) = until_ready(|| pipes.poll()).unwrap();
        assert!(!stdout.is_empty());
        assert!(stderr.is_empty());
        assert_eq!(owner.active_processes().unwrap(), 0);
        assert!(sentinel.0.try_wait().unwrap().is_none());
        fs::write(unrelated.path().join("release"), b"release").unwrap();
        assert!(until_ready(|| sentinel.0.try_wait()).unwrap().success());
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn isolated_launch_setup_failure_settles_owned_processes_and_pipes() {
        let root = tempfile::tempdir().unwrap();
        let mut pipes = NativePipes::new_isolated(Vec::new(), 4096, 4096).unwrap();
        let mut owner = NativeProcess::new().unwrap();
        let mut observed = None;
        let error = owner
            .spawn_isolated(
                &fixture_launch(root.path()),
                pipes.child_handles(),
                |helper, worker| {
                    observed = Some([helper.try_clone()?, worker.try_clone()?]);
                    Err(io::Error::other("fixture refused after suspended creation"))
                },
            )
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "fixture refused after suspended creation"
        );
        pipes.close_child_ends();
        assert_eq!(owner.active_processes().unwrap(), 2);
        owner.terminate().unwrap();
        for handle in &observed.unwrap() {
            assert_signalled(handle);
        }
        assert!(until_ready(|| owner.exit_code()).unwrap() != 0);
        owner.close_leader();
        until_ready(|| owner.reap_helper().map(|done| done.then_some(()))).unwrap();
        let (stdout, stderr) = until_ready(|| pipes.poll()).unwrap();
        assert!(stdout.is_empty() && stderr.is_empty());
        assert!(!root.path().join("ready").exists());
        assert_eq!(owner.active_processes().unwrap(), 0);
    }

    fn assert_signalled(handle: &std::os::windows::io::OwnedHandle) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject,
        };
        // SAFETY: the borrowed original or duplicate is a live process handle.
        assert_eq!(
            unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) },
            WAIT_OBJECT_0
        );
    }

    const ISOLATION_OWNER: &str =
        "taskmaster::brain_analysis::windows_candidate::pipes::tests::isolated_launch_owner_fixture";
    const OWNER_ROOT: &str = "ORKWORKS_TEST_BRAIN_ISOLATION_OWNER";

    #[test]
    fn isolated_launch_owner_fixture() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::GetProcessId;

        let Some(root) = std::env::var_os(OWNER_ROOT).map(PathBuf::from) else {
            return;
        };
        let pipes = NativePipes::new_isolated(Vec::new(), 4096, 4096).unwrap();
        let mut owner = NativeProcess::new().unwrap();
        let error = owner
            .spawn_isolated(
                &fixture_launch(&root),
                pipes.child_handles(),
                |helper, worker| {
                    // SAFETY: both are the live original handles returned by CreateProcessW.
                    let helper = unsafe { GetProcessId(helper.as_raw_handle()) };
                    let worker = unsafe { GetProcessId(worker.as_raw_handle()) };
                    assert!(helper != 0 && worker != 0 && helper != worker);
                    fs::write(root.join("processes.pending"), format!("{helper} {worker}"))?;
                    fs::rename(root.join("processes.pending"), root.join("processes"))?;
                    // If the outer test fails before terminating us, normal unwinding
                    // still closes the fixture Job and kills both suspended processes.
                    thread::sleep(Duration::from_secs(25));
                    Err(io::Error::other("owner fixture was not terminated"))
                },
            )
            .unwrap_err();
        panic!("{error}");
    }

    #[test]
    #[ignore = "requires the isolated serialized Windows candidate suite"]
    fn isolated_launch_job_closes_when_owner_is_terminated() {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::{
            Foundation::WAIT_TIMEOUT,
            Storage::FileSystem::SYNCHRONIZE,
            System::Threading::{OpenProcess, WaitForSingleObject},
        };

        let root = tempfile::tempdir().unwrap();
        let unrelated = tempfile::tempdir().unwrap();
        let mut sentinel = unrelated_sentinel(unrelated.path()).unwrap();
        wait_for_sentinel(unrelated.path());

        let mut command = Command::new(std::env::current_exe().unwrap());
        crate::providers::set_inference_environment(&mut command);
        let mut owner = ReapSentinel(
            command
                .args(["--exact", ISOLATION_OWNER])
                .env(OWNER_ROOT, root.path())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let processes = until_ready(|| match fs::read_to_string(root.path().join("processes")) {
            Ok(contents) => Ok(Some(contents)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        })
        .unwrap();
        let (helper, worker) = processes.split_once(' ').unwrap();
        let observed = [helper, worker].map(|pid| {
            // SAFETY: request only wait access while the disposable owner still
            // holds the original process handles, preventing PID reuse.
            let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid.parse().unwrap()) };
            assert!(
                !process.is_null(),
                "open fixture child: {}",
                io::Error::last_os_error()
            );
            // SAFETY: successful OpenProcess transfers a kernel handle.
            let handle = unsafe { OwnedHandle::from_raw_handle(process) };
            // SAFETY: the borrowed process handle is live.
            assert_eq!(
                unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) },
                WAIT_TIMEOUT
            );
            handle
        });
        assert!(owner.0.try_wait().unwrap().is_none());
        assert!(!root.path().join("ready").exists());

        owner.0.kill().unwrap();
        assert!(!owner.0.wait().unwrap().success());
        for handle in &observed {
            assert_signalled(handle);
        }
        assert!(!root.path().join("ready").exists());
        assert!(sentinel.0.try_wait().unwrap().is_none());
        fs::write(unrelated.path().join("release"), b"release").unwrap();
        assert!(until_ready(|| sentinel.0.try_wait()).unwrap().success());
    }
}
