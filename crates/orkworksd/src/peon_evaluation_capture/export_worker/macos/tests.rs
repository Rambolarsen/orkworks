use super::*;
use std::{
    fs::{self, Permissions},
    io::Cursor,
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

const PACKET: &[u8] = r#"{"synthetic":"exact test bytes ☃"}"#.as_bytes();

fn destination() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let path = dir.path().join("capture.json");
    (dir, path)
}

fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut result = (bytes.len() as u32).to_be_bytes().to_vec();
    result.extend_from_slice(bytes);
    result
}

fn request(path: &Path, packet: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut bytes = frame(path.to_str().unwrap().as_bytes());
    bytes.extend(frame(packet));
    bytes.extend_from_slice(tail);
    bytes
}

fn run(bytes: Vec<u8>) -> (bool, Vec<u8>) {
    let mut output = Vec::new();
    let ok = serve(&mut Cursor::new(bytes), &mut output);
    (ok, output)
}

#[test]
fn commits_exact_bytes_once_only_after_complete_sequence() {
    let (dir, path) = destination();
    let (ok, output) = run(request(&path, PACKET, b"C"));
    assert!(ok);
    assert_eq!(output, b"QRS");
    assert_eq!(fs::read(&path).unwrap(), PACKET);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn eof_or_wrong_or_extra_commit_abandons_stage() {
    for tail in [b"".as_slice(), b"X", b"CC"] {
        let (dir, path) = destination();
        let (ok, output) = run(request(&path, PACKET, tail));
        assert!(!ok);
        assert_eq!(output, b"QRF");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

#[test]
fn stage_stays_empty_until_the_worker_validates_commit_and_eof() {
    struct ObserveCommit<'a> {
        directory: &'a Path,
        target: &'a Path,
        input: Cursor<Vec<u8>>,
        commit_offset: u64,
        checks: usize,
    }

    impl Read for ObserveCommit<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            if self.input.position() >= self.commit_offset {
                assert!(!self.target.exists());
                let mut entries = fs::read_dir(self.directory).unwrap();
                let stage = entries.next().unwrap().unwrap();
                assert!(entries.next().is_none());
                assert_eq!(stage.metadata().unwrap().len(), 0);
                self.checks += 1;
            }
            self.input.read(bytes)
        }
    }

    let (dir, path) = destination();
    let bytes = request(&path, PACKET, b"CC");
    let mut input = ObserveCommit {
        directory: dir.path(),
        target: &path,
        commit_offset: (bytes.len() - 2) as u64,
        input: Cursor::new(bytes),
        checks: 0,
    };
    let mut output = Vec::new();
    assert!(!serve(&mut input, &mut output));
    assert_eq!(input.checks, 2); // Read C and then wait for EOF.
    assert_eq!(output, b"QRF");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn refused_destination_never_accepts_packet() {
    let (dir, path) = destination();
    fs::write(&path, b"existing").unwrap();
    let (ok, output) = run(request(&path, PACKET, b"C"));
    assert!(!ok);
    assert_eq!(output, b"F");
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn malformed_and_oversize_frames_are_refused_without_copy() {
    let (dir, path) = destination();
    for bytes in [
        vec![0, 0],
        4097u32.to_be_bytes().to_vec(),
        frame(&[255]),
        frame(b""),
    ] {
        assert_eq!(run(bytes), (false, b"F".to_vec()));
    }
    for packet in [
        b"".as_slice(),
        b"not JSON",
        b"[]",
        &[255],
        &vec![b'x'; 65537],
    ] {
        assert_eq!(run(request(&path, packet, b"C")), (false, b"QF".to_vec()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    let mut partial = frame(path.to_str().unwrap().as_bytes());
    partial.extend_from_slice(&100u32.to_be_bytes());
    partial.extend_from_slice(b"{");
    assert_eq!(run(partial), (false, b"QF".to_vec()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn timed_pair(duration: Duration) -> (TimedInput, UnixStream) {
    let (reader, writer) = UnixStream::pair().unwrap();
    let file = File::from(OwnedFd::from(reader));
    (
        TimedInput {
            file,
            deadline: Instant::now() + duration,
        },
        writer,
    )
}

#[test]
fn one_deadline_refuses_partial_length_and_commit_without_eof() {
    let (mut input, mut peer) = timed_pair(Duration::from_millis(150));
    peer.write_all(&[0, 0]).unwrap();
    let mut output = Vec::new();
    assert!(!serve(&mut input, &mut output));
    assert_eq!(output, b"F");
    drop(peer);

    let (dir, path) = destination();
    let (mut input, mut peer) = timed_pair(Duration::from_secs(2));
    peer.write_all(&request(&path, PACKET, b"C")).unwrap();
    // No EOF: keep peer open for the whole worker deadline.
    let mut output = Vec::new();
    assert!(!serve(&mut input, &mut output));
    assert_eq!(output, b"QRF");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    drop(peer);
}

#[test]
fn actual_local_stream_is_eligible_but_regular_file_is_not() {
    let (input, _peer) = timed_pair(Duration::from_secs(1));
    assert!(private_stream(&input.file).is_ok());
    let ordinary = tempfile::tempfile().unwrap();
    assert!(private_stream(&ordinary).is_err());
}

#[test]
fn successful_input_does_not_extend_the_absolute_deadline() {
    let (mut input, mut peer) = timed_pair(Duration::from_secs(1));
    let original_deadline = input.deadline;
    let mut byte = [0];
    peer.write_all(&[1]).unwrap();
    input.read_exact(&mut byte).unwrap();
    assert_eq!(byte, [1]);
    assert_eq!(input.deadline, original_deadline);
    std::thread::sleep(Duration::from_millis(1100));
    peer.write_all(&[2]).unwrap();
    assert_eq!(
        input.read(&mut byte).unwrap_err().kind(),
        io::ErrorKind::TimedOut,
    );
}

#[test]
fn lost_success_receipt_does_not_claim_failure_or_retract_publication() {
    struct LostReceipt(Vec<u8>);
    impl Write for LostReceipt {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.extend_from_slice(bytes);
            if self.0.len() > 2 {
                Err(io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(bytes.len())
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (dir, path) = destination();
    let mut receipt = LostReceipt(Vec::new());
    assert!(!serve(
        &mut Cursor::new(request(&path, PACKET, b"C")),
        &mut receipt,
    ));
    assert_eq!(receipt.0, b"QRS"); // Never send F after publication.
    assert_eq!(fs::read(&path).unwrap(), PACKET);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
