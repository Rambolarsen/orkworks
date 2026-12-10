use crate::plan::{self, Arm, Observation, ARMS};
use crate::Result;

macro_rules! ensure {
    ($condition:expr, $message:expr $(,)?) => {
        if !$condition {
            return Err($message.into());
        }
    };
}
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::QueryFullProcessImageNameW,
    },
};

const POLL: Duration = Duration::from_millis(20);
const SETTLE: Duration = Duration::from_millis(200);
const ARM: Duration = Duration::from_secs(90);
const TOTAL: Duration = Duration::from_secs(480);
const CLEANUP: Duration = Duration::from_secs(4);
const STDOUT_SIZE: PtySize = PtySize {
    rows: 40,
    cols: 120,
    pixel_width: 0,
    pixel_height: 0,
};

struct Control {
    root: PathBuf,
    receipt: File,
    sequence: u16,
}
impl Control {
    fn new(root: PathBuf) -> Result<Self> {
        ensure!(root.is_absolute(), "control directory must be absolute");
        fs::create_dir(&root)?;
        let receipt = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("receipts.jsonl"))?;
        Ok(Self {
            root,
            receipt,
            sequence: 0,
        })
    }
    fn record(&mut self, value: Value) -> Result<()> {
        serde_json::to_writer(&mut self.receipt, &value)?;
        writeln!(self.receipt)?;
        self.receipt.flush()?;
        Ok(())
    }
    fn check(&self, deadline: Instant) -> Result<()> {
        ensure!(Instant::now() < deadline, "trial deadline reached");
        match fs::symlink_metadata(self.root.join("STOP")) {
            Ok(_) => Err("owner stopped the batch".into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    fn request(
        &mut self,
        arm: &str,
        phase: &str,
        text: &str,
        deadline: Instant,
        mut check_live: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        self.check(deadline)?;
        check_live()?;
        self.sequence += 1;
        let token = format!("confirm-{}", uuid::Uuid::new_v4().simple());
        let response = self.root.join(&token);
        let request = self.root.join(format!("request-{:02}.txt", self.sequence));
        let pending = request.with_extension("tmp");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        writeln!(file, "{arm} / {phase}\n{text}\nOnly if all conditions hold, create an empty file named {token} in the control directory.\nOtherwise create STOP. No response text is forwarded.")?;
        file.flush()?;
        drop(file);
        fs::rename(pending, request)?;
        self.record(json!({"event":"owner_request","arm":arm,"phase":phase}))?;
        loop {
            self.check(deadline)?;
            check_live()?;
            match fs::symlink_metadata(&response) {
                Ok(m) => {
                    ensure!(
                        m.is_file() && m.len() == 0,
                        "invalid owner confirmation file"
                    );
                    self.check(deadline)?;
                    check_live()?;
                    self.record(json!({"event":"owner_confirmed","arm":arm,"phase":phase}))?;
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => thread::sleep(POLL),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

struct Pin {
    canonical: PathBuf,
    launch: PathBuf,
    file: File,
}
impl Pin {
    fn open(path: &Path) -> Result<Self> {
        ensure!(path.is_absolute(), "use an explicit absolute agy.exe path");
        let canonical = fs::canonicalize(path)?;
        let expected =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable")?)
                .join("Microsoft/WinGet/Links/agy.exe");
        ensure!(
            fs::canonicalize(expected)? == canonical,
            "candidate is not the owner-confirmed WinGet Links executable"
        );
        ensure!(
            canonical
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("agy.exe")),
            "unexpected executable basename"
        );
        let value = canonical.to_str().ok_or("non-Unicode executable path")?;
        let normal = value
            .strip_prefix(r"\\?\")
            .ok_or("expected local Windows path")?;
        ensure!(
            normal.as_bytes().get(1..3) == Some(b":\\"),
            "expected local drive path"
        );
        let launch = PathBuf::from(normal);
        ensure!(
            fs::canonicalize(&launch)? == canonical,
            "normalized path identity mismatch"
        );
        // Read sharing only: refuse concurrent modification/replacement.
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&canonical)?;
        let mut pin = Self {
            canonical,
            launch,
            file,
        };
        pin.verify()?;
        Ok(pin)
    }
    fn verify(&mut self) -> Result<()> {
        use std::io::{Seek, SeekFrom};
        self.file.seek(SeekFrom::Start(0))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = self.file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        ensure!(
            format!("{:x}", hasher.finalize()) == plan::SHA256,
            "executable SHA-256 mismatch"
        );
        ensure!(
            fs::canonicalize(&self.launch)? == self.canonical,
            "executable path changed"
        );
        Ok(())
    }
    fn verify_child(&self, child: &dyn Child) -> Result<()> {
        let process = child
            .as_raw_handle()
            .ok_or("owned child handle unavailable")?;
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        // SAFETY: live borrowed process handle and initialized writable buffer.
        if unsafe { QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let image = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
        ensure!(
            fs::canonicalize(image)? == self.canonical,
            "spawned image path differs from pinned candidate"
        );
        Ok(())
    }
}

fn job() -> Result<OwnedHandle> {
    // SAFETY: null attributes/name request a private non-inheritable job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: successful creation returns one owned handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: job is live, info is initialized and sized for the selected class.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(job)
}

#[derive(Clone, Copy)]
struct DraftGate {
    arm: Arm,
    mode: Option<bool>,
    generation: u64,
}
impl DraftGate {
    fn allows(self, observation: &Observation) -> bool {
        observation.submit_allowed(self.arm, self.mode)
            && observation.mode_generation == self.generation
    }
}

struct WriteRequest {
    bytes: Vec<u8>,
    ack: mpsc::Sender<io::Result<()>>,
    deadline: Instant,
    stop: PathBuf,
    before: DraftGate,
}
struct Peer {
    child: Box<dyn Child + Send + Sync>,
    master: Option<Box<dyn MasterPty + Send>>,
    job: Option<OwnedHandle>,
    writes: Option<mpsc::Sender<WriteRequest>>,
    writer: Option<JoinHandle<()>>,
    reader: Option<JoinHandle<()>>,
    observed: Arc<Mutex<Observation>>,
    closed: bool,
}
impl Peer {
    fn start(pin: &Pin, workspace: &Path) -> Result<Self> {
        let job = job()?;
        let pair = native_pty_system().openpty(STDOUT_SIZE)?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut cmd = CommandBuilder::new(&pin.launch);
        cmd.env_clear();
        // Native saved login and configuration may apply. Never pass reporting
        // capabilities, API keys, or unrelated inherited environment.
        for key in [
            "SystemRoot",
            "WINDIR",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "PATH",
            "COMSPEC",
            "PATHEXT",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
        cmd.env("AGY_CLI_OSC7501", "on");
        cmd.env("TERM", "xterm-256color");
        cmd.cwd(workspace);
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        // portable-pty creates a running process; attach the exact root before
        // starting worker threads. Pre-attachment descendants remain unqualified.
        let admission: Result<()> = (|| {
            let handle = child
                .as_raw_handle()
                .ok_or("owned process handle unavailable")?;
            // SAFETY: live owned private job and exact child handle.
            if unsafe { AssignProcessToJobObject(job.as_raw_handle(), handle) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            pin.verify_child(child.as_ref())
        })();

        let observed = Arc::new(Mutex::new(Observation::default()));
        let state = observed.clone();
        let worker_state = observed.clone();
        let r = thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                state.lock().unwrap().feed(&buf[..n]);
                // Display only in the owner's interactive terminal, never log.
                let mut out = io::stdout().lock();
                if out.write_all(&buf[..n]).and_then(|()| out.flush()).is_err() {
                    break;
                }
            }
            state.lock().unwrap().closed = true;
        });
        let (tx, rx) = mpsc::channel::<WriteRequest>();
        let w = thread::spawn(move || {
            for request in rx {
                // A queued write must not intentionally outlive its gate. This
                // check still cannot make the native write atomic with STOP or
                // future TUI output.
                let permitted = Instant::now() < request.deadline
                    && matches!(fs::symlink_metadata(&request.stop), Err(e) if e.kind() == io::ErrorKind::NotFound)
                    && request.before.allows(&worker_state.lock().unwrap());
                let result = if permitted {
                    writer
                        .write_all(&request.bytes)
                        .and_then(|()| writer.flush())
                } else {
                    Err(io::Error::other("queued input gate refused dispatch"))
                };
                let failed = result.is_err();
                let _ = request.ack.send(result);
                if failed {
                    break;
                }
            }
        });
        let mut peer = Self {
            child,
            master: Some(pair.master),
            job: Some(job),
            writes: Some(tx),
            writer: Some(w),
            reader: Some(r),
            observed,
            closed: false,
        };
        if let Err(error) = admission {
            peer.close(Instant::now() + CLEANUP)?;
            return Err(error);
        }
        Ok(peer)
    }
    fn check(&mut self, gate: impl FnOnce(&Observation) -> bool) -> Result<()> {
        ensure!(self.child.try_wait()?.is_none(), "owned child exited");
        ensure!(
            gate(&self.observed.lock().unwrap()),
            "native observation refused further input"
        );
        Ok(())
    }
    fn phase(
        &mut self,
        control: &Control,
        data: Vec<u8>,
        deadline: Instant,
        before: DraftGate,
        gate: impl Fn(&Observation) -> bool,
    ) -> Result<u128> {
        control.check(deadline)?;
        self.check(|o| before.allows(o))?;
        let (ack, result) = mpsc::channel();
        let start = Instant::now();
        self.writes
            .as_ref()
            .ok_or("writer closed")?
            .send(WriteRequest {
                bytes: data,
                ack,
                deadline,
                stop: control.root.join("STOP"),
                before,
            })?;
        loop {
            control.check(deadline)?;
            self.check(&gate)?;
            match result.recv_timeout(POLL.min(deadline.saturating_duration_since(Instant::now())))
            {
                Ok(res) => {
                    res?;
                    control.check(deadline)?;
                    self.check(&gate)?;
                    return Ok(start.elapsed().as_millis());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    fn close(&mut self, deadline: Instant) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        if let Some(job) = self.job.take() {
            // SAFETY: private job contains only the admitted child tree.
            let _ = unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
            drop(job);
        }
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let reaped = loop {
            if self.child.try_wait().ok().flatten().is_some() {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            thread::sleep(POLL);
        };
        self.writes.take();
        let closer = self
            .master
            .take()
            .map(|master| thread::spawn(move || drop(master)));
        let mut settled = true;
        for thread in [self.writer.take(), self.reader.take(), closer]
            .into_iter()
            .flatten()
        {
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            settled &= thread.is_finished() && thread.join().is_ok();
        }
        ensure!(
            reaped && settled,
            "owned process or PTY settlement incomplete; stop"
        );
        Ok(())
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if !self.closed && self.close(Instant::now() + CLEANUP).is_err() {
            eprintln!("Owned process/PTY settlement not established; owner intervention required.");
        }
    }
}

fn run_arm(pin: &mut Pin, control: &mut Control, arm: Arm, total_end: Instant) -> Result<()> {
    let arm_end = (Instant::now() + ARM).min(total_end);
    let deadline = arm_end.checked_sub(CLEANUP).ok_or("deadline")?;
    control.check(deadline)?;
    pin.verify()?;
    control.check(deadline)?;
    let workspace = control.root.join(arm.name);
    fs::create_dir(&workspace)?;
    control.record(json!({"event":"start_attempt","arm":arm.name}))?;
    control.check(deadline)?;
    let mut peer = match Peer::start(pin, &workspace) {
        Ok(peer) => peer,
        Err(error) => {
            let empty_removed = fs::remove_dir(&workspace).is_ok();
            control.record(json!({"event":"start_failed","arm":arm.name,
                "workspaceEmptyRemoved":empty_removed}))?;
            return Err(error);
        }
    };
    let result: Result<()> = (|| {
        control.request(arm.name, "empty-editor",
            "Confirm the exact fresh empty root editor, no login/trust/modal/permission/tool activity, no draft or running turn. Confirm existing strict native permissions; do not alter settings or press any input in the TUI.",
            deadline, || peer.check(|o| o.live() && o.working == 0))?;
        peer.check(|o| o.draft_allowed(arm))?;
        let (mode, generation) = {
            let observation = peer.observed.lock().unwrap();
            (observation.mode, observation.mode_generation)
        };
        let before = DraftGate {
            arm,
            mode,
            generation,
        };
        let same_draft = |o: &Observation| before.allows(o);
        control.record(json!({"event":"draft_attempt","arm":arm.name}))?;
        let started = Instant::now();
        let ack = peer.phase(control, arm.frame(), deadline, before, same_draft)?;
        control.record(json!({"event":"draft_write_ack","arm":arm.name,
            "payloadBytes":arm.payload().len(),"payloadSha256":plan::digest(&arm.payload()),
            "frameSha256":plan::digest(&arm.frame()),"writeAckMs":ack,"observedPasteMode":mode}))?;
        control.request(arm.name, "same-draft",
            "Confirm the same editor contains exactly the complete intended draft, no submission yet or tool/modal activity. If the long text is obscured or cannot be verified, create STOP. No CR has been sent. Confirmation permits one separate Enter.",
            deadline, || peer.check(same_draft))?;
        let owner_ms = started.elapsed().as_millis();
        let settle_from = Instant::now();
        while settle_from.elapsed() < SETTLE {
            control.check(deadline)?;
            peer.check(same_draft)?;
            thread::sleep(POLL);
        }
        control.check(deadline)?;
        peer.check(same_draft)?;
        control.record(json!({"event":"submit_attempt","arm":arm.name,"ownerDraftMs":owner_ms}))?;
        let ack = peer.phase(control, vec![b'\r'], deadline, before, Observation::live)?;
        control.record(json!({"event":"submit_write_ack","arm":arm.name,"writeAckMs":ack}))?;
        control.request(arm.name, "completed",
            "Confirm exactly one root turn submitted, expected fixed OW_PASTE_OK answer, normal empty editor, no tools or approval. Any ambiguity or other behavior: STOP.",
            deadline, || peer.check(Observation::live))?;
        peer.check(Observation::finish_allowed)?;
        let observation = peer.observed.lock().unwrap();
        control.record(json!({"event":"owner_confirmed_result","arm":arm.name,
            "elapsedMs":started.elapsed().as_millis(),"workingFrames":observation.working,
            "idleFrames":observation.idle}))?;
        Ok(())
    })();
    let cleanup = peer.close(arm_end);
    control.record(
        json!({"event":"cleanup","arm":arm.name,"rootAndWorkersSettled":cleanup.is_ok()}),
    )?;
    // No recursive deletion. Unexpected native files are left for owner review.
    let empty_removed = fs::remove_dir(&workspace).is_ok();
    control.record(
        json!({"event":"workspace_empty_removed","arm":arm.name,"removed":empty_removed}),
    )?;
    cleanup?;
    ensure!(
        empty_removed,
        "disposable workspace contains unexpected residue; stop"
    );
    result?;
    pin.verify()?;
    control.check(total_end)?;
    Ok(())
}

pub fn run(exe: PathBuf, root: PathBuf) -> Result<()> {
    ensure!(
        std::env::var_os("ORKWORKS_REPORT_TOKEN").is_none()
            && std::env::var_os("ORKWORKS_SESSION_ID").is_none(),
        "live run must be owner-operated outside an active OrkWorks session"
    );
    ensure!(
        io::stdout().is_terminal(),
        "use a dedicated interactive terminal, not redirected output"
    );
    let mut pin = Pin::open(&exe)?;
    let mut control = Control::new(root)?;
    control.record(json!({"event":"plan","packet":plan::describe()}))?;
    eprintln!("Control folder: {}", control.root.display());
    eprintln!("Use a second owner PowerShell to inspect request-*.txt and create the exact confirmation file. STOP aborts. Do not type into this TUI or redirect output.");
    let end = Instant::now() + TOTAL;
    let approved = control.request("batch", "preflight",
        "Confirm owner-approved four-start/8-minute trial, current Antigravity 1.5.25 strict permission profile (including reads/tools), no auto-run hooks/plugins/status scripts, no remote agent, existing native login, no saved setting changes. If strict or effective profile is uncertain, STOP. This starts real Antigravity and can consume synthetic model turns.",
        (Instant::now() + ARM).min(end), || Ok(()));
    if let Err(error) = approved {
        control.record(json!({"event":"batch_stopped","stage":"preflight"}))?;
        return Err(error);
    }
    for arm in ARMS {
        if let Err(error) = run_arm(&mut pin, &mut control, arm, end) {
            control.record(json!({"event":"batch_stopped","arm":arm.name}))?;
            return Err(error);
        }
    }
    control.record(json!({"event":"batch_completed","arms":4}))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_control_root_is_exclusive_and_stop_is_fail_closed() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("owner-control");
        let control = Control::new(root.clone()).unwrap();
        assert!(Control::new(root.clone()).is_err());
        assert!(control.check(Instant::now() + ARM).is_ok());
        File::create(root.join("STOP")).unwrap();
        assert!(control.check(Instant::now() + ARM).is_err());
        assert!(control.check(Instant::now()).is_err());
    }

    #[test]
    fn queued_write_gate_rejects_observed_mode_round_trip_and_working() {
        let mut observation = Observation::default();
        observation.feed(b"\x1b[?2004h");
        let gate = DraftGate {
            arm: ARMS[2],
            mode: observation.mode,
            generation: observation.mode_generation,
        };
        assert!(gate.allows(&observation));
        observation.feed(b"\x1b[?2004l\x1b[?2004h");
        assert!(!gate.allows(&observation));
        let gate = DraftGate {
            generation: observation.mode_generation,
            ..gate
        };
        assert!(gate.allows(&observation));
        observation.feed(b"\x1b]7501;state=working:app=antigravity\x07");
        assert!(!gate.allows(&observation));
    }

    #[test]
    fn confirmation_rechecks_live_gate_after_receipt_publication() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("owner-control");
        let mut control = Control::new(root.clone()).unwrap();
        let owner_root = root.clone();
        let mock_owner = thread::spawn(move || {
            let request = owner_root.join("request-01.txt");
            let end = Instant::now() + Duration::from_secs(2);
            while !request.is_file() {
                assert!(Instant::now() < end);
                thread::sleep(POLL);
            }
            let text = fs::read_to_string(request).unwrap();
            let token = text
                .split_whitespace()
                .find(|word| word.starts_with("confirm-"))
                .unwrap()
                .trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
            File::create(owner_root.join(token)).unwrap();
        });
        let mut gate_calls = 0;
        let confirmed = control.request(
            "test",
            "draft",
            "Synthetic only",
            Instant::now() + Duration::from_secs(2),
            || {
                gate_calls += 1;
                if gate_calls > 100 {
                    return Err("gate exhausted".into());
                }
                Ok(())
            },
        );
        mock_owner.join().unwrap();
        assert!(confirmed.is_ok());
        assert!(gate_calls >= 3);
        let records = fs::read_to_string(root.join("receipts.jsonl")).unwrap();
        assert!(records.contains("owner_confirmed"));
        assert!(!records.contains("confirm-"));
    }
}
