use super::inventory::{Limits, Manifest};
use super::*;
use std::time::{Duration, Instant};

fn fixture() -> (tempfile::TempDir, OrdinaryIo) {
    let root = tempfile::tempdir().unwrap();
    let lease = Arc::new(WorkspaceLease::acquire(root.path()).unwrap());
    fs::create_dir(root.path().join("workflow-observations")).unwrap();
    let io = OrdinaryIo::open(root.path(), lease).unwrap();
    (root, io)
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[test]
fn inventory_preserves_bounded_raw_bytes_and_explicit_absent_counter() {
    let (root, io) = fixture();
    let empty = io.inventory(deadline()).unwrap();
    assert!(empty.counter.is_none());
    assert!(empty.segments.is_empty());
    io.replace(Entry::Counter, b"").unwrap();
    assert_eq!(io.inventory(deadline()).unwrap().counter, Some(Vec::new()));

    io.replace(Entry::Counter, b"17").unwrap();
    io.append(Entry::Segment("z"), b"last\n").unwrap();
    io.append(Entry::Segment("a"), b"first\n").unwrap();
    let snapshot = io.inventory(deadline()).unwrap();
    assert_eq!(snapshot.counter.as_deref(), Some(b"17".as_slice()));
    assert_eq!(
        snapshot.segments,
        vec![
            ("a".to_string(), b"first\n".to_vec()),
            ("z".to_string(), b"last\n".to_vec())
        ]
    );
    let dir = root.path().join("workflow-observations");
    assert_eq!(fs::read(dir.join("sequence")).unwrap(), b"17");
    fs::remove_file(dir.join("sequence")).unwrap();
    let missing = io.inventory(deadline()).unwrap();
    assert!(missing.counter.is_none());
    assert_eq!(missing.segments, snapshot.segments);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[test]
fn inventory_checks_independent_entry_segment_byte_and_counter_budgets() {
    let (root, io) = fixture();
    io.replace(Entry::Counter, b"1").unwrap();
    io.append(Entry::Segment("a"), b"ab").unwrap();
    io.append(Entry::Segment("b"), b"cd").unwrap();
    let limits = Limits {
        entries: 3,
        segments: 2,
        total_bytes: 5,
        segment_bytes: 2,
        counter_bytes: 1,
    };
    assert!(io.inventory_with_limits(deadline(), limits).is_ok());
    for other in [
        Limits {
            entries: 2,
            ..limits
        },
        Limits {
            segments: 1,
            ..limits
        },
        Limits {
            total_bytes: 4,
            ..limits
        },
        Limits {
            segment_bytes: 1,
            ..limits
        },
        Limits {
            counter_bytes: 0,
            ..limits
        },
    ] {
        assert!(io.inventory_with_limits(deadline(), other).is_err());
    }
    assert_eq!(io.inventory(deadline()).unwrap().segments.len(), 2);
    // The real default budget must reject an oversized leaf before copying.
    let oversized = root.path().join("workflow-observations/large.ndjson");
    let size = crate::workflow_observations::MAX_SEGMENT_BYTES + 1;
    fs::File::create(&oversized).unwrap().set_len(size).unwrap();
    assert!(io.inventory(deadline()).is_err());
    assert_eq!(fs::metadata(&oversized).unwrap().len(), size);
    fs::remove_file(oversized).unwrap();
    io.replace(Entry::Counter, &[b'1'; 65]).unwrap();
    assert!(io.inventory(deadline()).is_err());
    io.replace(Entry::Counter, b"1").unwrap();
    assert_eq!(io.inventory(deadline()).unwrap().segments.len(), 2);
}

#[test]
fn inventory_refuses_unknown_or_nonregular_directory_entries_without_repair() {
    use std::os::unix::fs::symlink;
    let (root, io) = fixture();
    io.replace(Entry::Counter, b"1").unwrap();
    let dir = root.path().join("workflow-observations");
    for name in ["pending.tmp", "not.a.session.ndjson", ".ndjson"] {
        let entry = dir.join(name);
        fs::write(&entry, b"retained").unwrap();
        assert!(io.inventory(deadline()).is_err());
        assert_eq!(fs::read(&entry).unwrap(), b"retained");
        fs::remove_file(entry).unwrap();
    }
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let invalid = dir.join(std::ffi::OsString::from_vec(vec![0xff]));
    match fs::write(&invalid, b"retained") {
        Ok(()) => {
            assert!(io.inventory(deadline()).is_err());
            fs::remove_file(invalid).unwrap();
        }
        // APFS may refuse an invalid byte name before inventory sees it.
        Err(error) if error.raw_os_error() == Some(libc::EILSEQ) => {}
        Err(error) => panic!("unexpected invalid-name fixture error: {error}"),
    }

    let outside = root.path().join("elsewhere");
    fs::write(&outside, b"untouched").unwrap();
    let linked = dir.join("s.ndjson");
    symlink(&outside, &linked).unwrap();
    assert!(io.inventory(deadline()).is_err());
    fs::remove_file(&linked).unwrap();
    fs::hard_link(&outside, &linked).unwrap();
    assert!(io.inventory(deadline()).is_err());
    fs::remove_file(&linked).unwrap();
    fs::create_dir(&linked).unwrap();
    assert!(io.inventory(deadline()).is_err());
    fs::remove_dir(&linked).unwrap();
    let fifo = CString::new(linked.as_os_str().as_bytes()).unwrap();
    // SAFETY: synthetic temporary path and fixed permissions.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(io.inventory(deadline()).is_err());
    fs::remove_file(&linked).unwrap();
    assert_eq!(fs::read(outside).unwrap(), b"untouched");
    assert_eq!(
        io.inventory(deadline()).unwrap().counter.as_deref(),
        Some(b"1".as_slice())
    );
}

#[test]
fn inventory_detects_leaf_change_after_inventory_and_after_copy() {
    let (_root, io) = fixture();
    io.replace(Entry::Counter, b"1").unwrap();
    io.append(Entry::Segment("a"), b"first").unwrap();
    let directory = io.directory().unwrap();
    let manifest = Manifest::capture(&directory, deadline(), Limits::DEFAULT).unwrap();
    io.append(Entry::Segment("a"), b"later").unwrap();
    assert!(manifest.read_files(&directory, deadline()).is_err());

    let manifest = Manifest::capture(&directory, deadline(), Limits::DEFAULT).unwrap();
    let copied = manifest.read_files(&directory, deadline()).unwrap();
    assert_eq!(copied.segments[0].1, b"firstlater");
    io.append(Entry::Segment("a"), b"new").unwrap();
    assert!(manifest.verify(&directory, deadline()).is_err());

    let manifest = Manifest::capture(&directory, deadline(), Limits::DEFAULT).unwrap();
    let _ = manifest.read_files(&directory, deadline()).unwrap();
    // A legitimate same-length counter replacement changes the captured leaf,
    // not the physical observation directory/lease itself.
    io.replace(Entry::Counter, b"2").unwrap();
    assert!(manifest.verify(&directory, deadline()).is_err());
    assert!(io.validate().is_ok());
    assert_eq!(
        io.inventory(deadline()).unwrap().counter.as_deref(),
        Some(b"2".as_slice())
    );
}

#[test]
fn inventory_detects_namespace_change_and_refuses_replaced_binding() {
    let (root, io) = fixture();
    io.replace(Entry::Counter, b"1").unwrap();
    let dir = io.directory().unwrap();
    let manifest = Manifest::capture(&dir, deadline(), Limits::DEFAULT).unwrap();
    io.append(Entry::Segment("new"), b"later").unwrap();
    assert!(manifest.read_files(&dir, deadline()).is_err());
    let manifest = Manifest::capture(&dir, deadline(), Limits::DEFAULT).unwrap();
    let _copied = manifest.read_files(&dir, deadline()).unwrap();
    let old = root.path().join("workflow-observations");
    let moved = root.path().join("retired");
    fs::rename(&old, &moved).unwrap();
    fs::create_dir(&old).unwrap();
    fs::write(old.join("sequence"), b"99").unwrap();
    assert!(io.inventory(deadline()).is_err());
    assert!(io.validate().is_err());
    assert_eq!(fs::read(old.join("sequence")).unwrap(), b"99");
    assert_eq!(fs::read(moved.join("sequence")).unwrap(), b"1");
}

#[test]
fn inventory_obeys_expired_request_without_returning_partial_data() {
    let (_root, io) = fixture();
    io.replace(Entry::Counter, b"1").unwrap();
    assert_eq!(
        io.inventory(Instant::now()).err().unwrap().kind(),
        io::ErrorKind::TimedOut
    );
    let dir = io.directory().unwrap();
    let manifest = Manifest::capture(&dir, deadline(), Limits::DEFAULT).unwrap();
    assert!(manifest.read_files(&dir, Instant::now()).is_err());
    assert!(manifest.verify(&dir, Instant::now()).is_err());
    assert_eq!(
        io.inventory(deadline()).unwrap().counter.as_deref(),
        Some(b"1".as_slice())
    );
}

#[test]
fn inventory_copy_checks_deadline_between_chunks_and_interrupted_reads() {
    use std::cell::Cell;
    struct ExpiringRead<'a> {
        calls: &'a Cell<usize>,
        expired: &'a Cell<bool>,
        interrupted: bool,
    }
    impl Read for ExpiringRead<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(buf.len() <= 8192);
            self.calls.set(self.calls.get() + 1);
            self.expired.set(true);
            if self.interrupted {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            buf[0] = b'x';
            Ok(1)
        }
    }
    for interrupted in [false, true] {
        let calls = Cell::new(0);
        let expired = Cell::new(false);
        let check = || {
            if expired.get() {
                Err(io::Error::from(io::ErrorKind::TimedOut))
            } else {
                Ok(())
            }
        };
        let mut reader = CheckedRead {
            inner: ExpiringRead {
                calls: &calls,
                expired: &expired,
                interrupted,
            },
            check: &check,
        };
        let mut bytes = Vec::new();
        assert_eq!(
            reader.read_to_end(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(calls.get(), 1);
    }
}
