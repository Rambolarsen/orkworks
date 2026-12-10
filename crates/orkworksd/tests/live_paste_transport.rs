use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const END: &[u8] = b"OW_END_3168";
const ENABLE: &[u8] = b"\x1b[?2004h";
const DISABLE: &[u8] = b"\x1b[?2004l";
const DEADLINE: Duration = Duration::from_secs(8);
const SETTLE: Duration = Duration::from_millis(200);
const OUTPUT_CAP: usize = 16_384;

fn mode(output: &[u8]) -> Option<bool> {
    output
        .windows(ENABLE.len())
        .filter_map(|window| match window {
            ENABLE => Some(true),
            DISABLE => Some(false),
            _ => None,
        })
        .last()
}

// An intentionally synthetic decision oracle, not a live readiness detector.
fn submit_allowed(
    observed_mode: Option<bool>,
    full_write: bool,
    exact_receipt: bool,
    same_editor_draft: bool,
    stopped: bool,
) -> bool {
    observed_mode == Some(true) && full_write && exact_receipt && same_editor_draft && !stopped
}

#[test]
fn synthetic_admission_refuses_unknown_disabled_partial_or_changed_draft() {
    assert_eq!(mode(b""), None);
    assert_eq!(mode(b"\x1b[?20"), None);
    assert_eq!(mode(b"\x1b[?2004x"), None);
    assert_eq!(mode(b"\x1b[?2004h"), Some(true));
    assert_eq!(mode(b"\x1b[?2004h\x1b[?2004l"), Some(false));
    assert!(submit_allowed(Some(true), true, true, true, false));
    for case in [
        (None, true, true, true, false),
        (Some(false), true, true, true, false),
        (Some(true), false, true, true, false),
        (Some(true), true, false, true, false),
        (Some(true), true, true, false, false),
        (Some(true), true, true, true, true),
    ] {
        assert!(!submit_allowed(case.0, case.1, case.2, case.3, case.4));
    }
}

fn receipt(data: &[u8]) -> String {
    format!(
        "{} {:x} {} {}",
        data.len(),
        Sha256::digest(data),
        data.iter().filter(|&&byte| byte == b'\r').count(),
        data.iter().filter(|&&byte| byte == b'\n').count()
    )
}

fn python() -> PathBuf {
    let name = if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    };
    std::env::split_paths(&std::env::var_os("PATH").expect("fixture PATH"))
        .map(|directory| directory.join(name))
        .find(|path| path.is_file() && path.is_absolute())
        .expect("Python 3 is required for the synthetic PTY fixture")
}

type WriteRequest = (Vec<u8>, mpsc::Sender<std::io::Result<()>>);

struct Peer {
    child: Box<dyn Child + Send + Sync>,
    master: Option<Box<dyn MasterPty + Send>>,
    writes: Option<mpsc::Sender<WriteRequest>>,
    writer: Option<JoinHandle<()>>,
    reader: Option<JoinHandle<()>>,
    output: Arc<Mutex<Vec<u8>>>,
    root: tempfile::TempDir,
    deadline: Instant,
}

impl Peer {
    fn start(scenario: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/live-paste-peer.py");
        let mut cmd = CommandBuilder::new(python());
        cmd.env_clear();
        // Python/Windows loader needs the system directory; no inherited credentials.
        #[cfg(windows)]
        if let Some(value) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", value);
        }
        cmd.cwd(root.path());
        cmd.args(["-I", "-S", "-B"]);
        cmd.arg(fixture);
        cmd.arg(scenario);
        let mut read = pair.master.try_clone_reader().unwrap();
        let mut write = pair.master.take_writer().unwrap();
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);

        let output = Arc::new(Mutex::new(Vec::new()));
        let out = output.clone();
        let reader = thread::spawn(move || {
            let mut buf = [0; 1024];
            while let Ok(n) = read.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut captured = out.lock().unwrap();
                let keep = n.min(OUTPUT_CAP.saturating_sub(captured.len()));
                captured.extend_from_slice(&buf[..keep]);
                // Continue draining after the cap so closing ConPTY is not blocked.
            }
        });
        let (writes, requests) = mpsc::channel::<WriteRequest>();
        let writer = thread::spawn(move || {
            for (bytes, ack) in requests {
                let result = write.write_all(&bytes).and_then(|()| write.flush());
                let failed = result.is_err();
                let _ = ack.send(result);
                if failed {
                    break;
                }
            }
        });
        Self {
            child,
            master: Some(pair.master),
            writes: Some(writes),
            writer: Some(writer),
            reader: Some(reader),
            output,
            root,
            deadline: Instant::now() + DEADLINE,
        }
    }

    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn wait_receipt(&mut self, name: &str) -> String {
        loop {
            if let Ok(error) = fs::read_to_string(self.root.path().join("error")) {
                panic!("synthetic peer error: {error}");
            }
            if let Ok(value) = fs::read_to_string(self.root.path().join(name)) {
                assert!(value.len() <= 128, "invalid fixture receipt size");
                return value;
            }
            if self.child.try_wait().unwrap().is_some() {
                // The peer can finish between the first file check and try_wait.
                let value = fs::read_to_string(self.root.path().join(name))
                    .unwrap_or_else(|_| panic!("peer exited before {name}"));
                assert!(value.len() <= 128, "invalid fixture receipt size");
                return value;
            }
            assert!(!self.remaining().is_zero(), "deadline waiting for {name}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn phase(&self, bytes: &[u8]) {
        let (tx, rx) = mpsc::channel();
        let mut framed = bytes.to_vec();
        framed.extend_from_slice(END);
        self.writes.as_ref().unwrap().send((framed, tx)).unwrap();
        rx.recv_timeout(self.remaining())
            .expect("native writer phase timed out")
            .expect("native writer phase failed");
    }

    fn mode(&self) -> Option<bool> {
        let output = self.output.lock().unwrap();
        // A saturated capture may have missed a later disable.
        (output.len() < OUTPUT_CAP).then(|| mode(&output)).flatten()
    }

    fn wait_mode(&self, expected: bool) {
        while self.mode() != Some(expected) {
            assert!(
                !self.remaining().is_zero(),
                "expected mode not observed: {expected}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn resize(&self) {
        let size = PtySize {
            rows: 30,
            cols: 90,
            pixel_width: 0,
            pixel_height: 0,
        };
        let master = self.master.as_ref().unwrap();
        master.resize(size).unwrap();
        let actual = master.get_size().unwrap();
        assert_eq!((actual.rows, actual.cols), (size.rows, size.cols));
    }

    fn finish(&mut self, cancelled: bool) {
        if cancelled {
            self.child.kill().unwrap();
        }
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.success(), !cancelled, "peer exited: {status}");
                break;
            }
            assert!(Instant::now() < end, "owned peer did not exit");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
        }
        let end = Instant::now() + Duration::from_secs(2);
        let reaped = loop {
            if self.child.try_wait().ok().flatten().is_some() {
                break true;
            }
            if Instant::now() >= end {
                break false;
            }
            thread::sleep(Duration::from_millis(10));
        };
        self.writes.take();
        // ClosePseudoConsole is synchronous. Keep the reader draining and
        // settle the close separately rather than block the test on its Drop.
        let closer = self
            .master
            .take()
            .map(|master| thread::spawn(move || drop(master)));
        let end = Instant::now() + Duration::from_secs(2);
        let mut settled = true;
        for handle in [self.writer.take(), self.reader.take(), closer]
            .into_iter()
            .flatten()
        {
            while !handle.is_finished() && Instant::now() < end {
                thread::sleep(Duration::from_millis(10));
            }
            if handle.is_finished() {
                settled &= handle.join().is_ok();
            } else {
                settled = false;
            }
        }
        if !reaped || !settled {
            let message = format!(
                "owned synthetic PTY cleanup incomplete: reaped={reaped} workers_settled={settled}"
            );
            if thread::panicking() {
                eprintln!("{message}");
            } else {
                panic!("{message}");
            }
        }
    }
}

fn probe(scenario: &str, payload: &[u8]) {
    let mut peer = Peer::start(scenario);
    assert_eq!(peer.wait_receipt("ready"), "ready");
    if scenario != "legacy" {
        // The peer explicitly enables paste, but only the host-observed marker
        // permits framing even in this synthetic case.
        peer.wait_mode(true);
    }
    let mut full = Vec::new();
    if scenario == "legacy" {
        full.extend_from_slice(payload);
        full.push(b'\r');
    } else {
        full.extend_from_slice(b"\x1b[200~");
        full.extend_from_slice(payload);
        full.extend_from_slice(b"\x1b[201~");
    }
    let sent = if scenario == "partial" {
        &full[..full.len() / 2]
    } else {
        &full
    };
    let start = Instant::now();
    peer.phase(sent);
    let first = peer.wait_receipt("phase1");
    let exact = first == receipt(&full);
    let duration = start.elapsed().as_millis();
    assert_eq!(first, receipt(sent), "native bytes differed in {scenario}");
    assert_eq!(exact, scenario != "partial", "full-receipt classification");
    let settled_from = Instant::now();
    if scenario == "legacy" {
        // Only an exact receipt qualifies this transport profile.
        eprintln!("LIVE_PASTE_EVIDENCE os={} scenario={} payload={} expected={} observed={} exact={} elapsed_ms={}",
            std::env::consts::OS, scenario, payload.len(), receipt(&full), first, exact, duration);
        peer.finish(false);
        return;
    }
    // Allow native output to drain and keep Enter outside the paste write.
    thread::sleep(SETTLE);
    peer.wait_mode(scenario != "disable");
    let observed = peer.mode();
    assert_eq!(
        observed,
        Some(scenario != "disable"),
        "unqualified mode observation"
    );
    peer.resize();

    if scenario == "cancel" {
        peer.finish(true);
        assert!(!peer.root.path().join("phase2").exists());
        eprintln!("LIVE_PASTE_EVIDENCE os={} scenario=cancel payload={} phase1={} mode={observed:?} elapsed_ms={duration} phase2=not-sent",
            std::env::consts::OS, payload.len(), first);
        return;
    }
    let same_draft = !matches!(scenario, "disable" | "competing");
    let submit = submit_allowed(observed, scenario != "partial", exact, same_draft, false);
    assert_eq!(
        submit,
        scenario == "paste",
        "synthetic submission disposition"
    );
    let phase2 = if submit {
        b"\r".as_slice()
    } else if scenario == "competing" {
        b"X".as_slice()
    } else {
        b"".as_slice()
    };
    let settle_ms = settled_from.elapsed().as_millis();
    assert!(settle_ms >= SETTLE.as_millis());
    let phase2_start = Instant::now();
    peer.phase(phase2);
    let second = peer.wait_receipt("phase2");
    let phase2_ms = phase2_start.elapsed().as_millis();
    assert_eq!(second, receipt(phase2), "second synthetic phase differed");
    if scenario != "paste" {
        assert!(!submit, "negative control sent automatic Enter");
    }
    eprintln!("LIVE_PASTE_EVIDENCE os={} scenario={} payload={} expected={} observed={} exact={} mode={observed:?} elapsed_ms={duration} settle_ms={settle_ms} enter_sent={submit} phase2={second} phase2_ms={phase2_ms}",
        std::env::consts::OS, scenario, payload.len(), receipt(&full), first, exact);
    peer.finish(false);
}

#[test]
#[ignore = "run explicitly for native synthetic qualification"]
fn native_synthetic_live_paste_transport() {
    let short = b"synthetic prompt";
    let multiline = "first synthetic line\nsecond synthetic line\n".repeat(24);
    for (scenario, payload) in [
        ("legacy", short.as_slice()),
        ("legacy", multiline.as_bytes()),
        ("paste", short.as_slice()),
        ("paste", multiline.as_bytes()),
        ("disable", short.as_slice()),
        ("partial", multiline.as_bytes()),
        ("competing", short.as_slice()),
        ("cancel", short.as_slice()),
    ] {
        probe(scenario, payload);
    }
}
