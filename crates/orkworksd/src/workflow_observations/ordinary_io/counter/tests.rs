use super::*;
use std::time::{Duration, Instant};

struct Fixture {
    _outer: tempfile::TempDir,
    root: PathBuf,
    io: OrdinaryIo,
}

impl Fixture {
    fn new(bytes: Option<&[u8]>) -> Self {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("metadata");
        let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
        fs::create_dir(root.join("workflow-observations")).unwrap();
        let io = OrdinaryIo::open(&root, lease).unwrap();
        let fixture = Self {
            _outer: outer,
            root,
            io,
        };
        if let Some(bytes) = bytes {
            fs::write(fixture.counter(), bytes).unwrap();
        }
        fixture
    }
    fn directory(&self) -> PathBuf {
        self.root.join("workflow-observations")
    }
    fn counter(&self) -> PathBuf {
        self.directory().join("sequence")
    }
    fn no_scratch(&self) {
        assert_eq!(
            fs::read_dir(self.directory()).unwrap().count(),
            usize::from(self.counter().exists())
        );
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

#[test]
fn exact_existing_counter_increments_without_changing_other_bytes() {
    let fixture = Fixture::new(Some(b"9"));
    let counter = fixture.counter();
    fs::set_permissions(&counter, fs::Permissions::from_mode(0o640)).unwrap();
    let previous = fs::metadata(&counter).unwrap();
    let segment = fixture.directory().join("synthetic.ndjson");
    fs::write(&segment, b"synthetic original bytes\n").unwrap();
    assert_eq!(fixture.io.reserve_counter(9, deadline()).unwrap(), 10);
    assert_eq!(fs::read(&counter).unwrap(), b"10");
    let current = fs::metadata(&counter).unwrap();
    assert_ne!(
        (previous.dev(), previous.ino()),
        (current.dev(), current.ino())
    );
    assert_eq!(current.mode() & 0o777, 0o640);
    assert_eq!(
        (previous.uid(), previous.gid()),
        (current.uid(), current.gid())
    );
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fixture.io.reserve_counter(10, deadline()).unwrap(), 11);
    assert_eq!(fs::read(&counter).unwrap(), b"11");
    assert_eq!(fs::read(segment).unwrap(), b"synthetic original bytes\n");
    assert_eq!(fs::read_dir(fixture.directory()).unwrap().count(), 2);
}

#[test]
fn absent_malformed_regressed_unexpected_and_exhausted_counters_refuse_unchanged() {
    for bytes in [
        None,
        Some(b"".as_slice()),
        Some(b"0"),
        Some(b"8"),
        Some(b"10"),
        Some(b"09"),
        Some(b"9\n"),
        Some(b"+9"),
        Some(b"bad"),
    ] {
        let fixture = Fixture::new(bytes);
        assert!(
            fixture.io.reserve_counter(9, deadline()).is_err(),
            "{bytes:?}"
        );
        assert_eq!(fs::read(fixture.counter()).ok().as_deref(), bytes);
        fixture.no_scratch();
    }
    for expected in [0, u64::MAX - 1, u64::MAX] {
        let raw = expected.to_string();
        let fixture = Fixture::new(Some(raw.as_bytes()));
        assert!(fixture.io.reserve_counter(expected, deadline()).is_err());
        assert_eq!(fs::read(fixture.counter()).unwrap(), raw.as_bytes());
        fixture.no_scratch();
    }
}

#[test]
fn retained_counter_operand_must_be_regular_single_link() {
    let fixture = Fixture::new(None);
    let outside = fixture.root.join("outside");
    fs::write(&outside, b"9").unwrap();
    std::os::unix::fs::symlink(&outside, fixture.counter()).unwrap();
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"9");
    fs::remove_file(fixture.counter()).unwrap();
    fs::hard_link(&outside, fixture.counter()).unwrap();
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(outside).unwrap(), b"9");
    fixture.no_scratch();
}

#[test]
fn target_change_after_staging_refuses_without_overwriting_new_value() {
    let fixture = Fixture::new(Some(b"9"));
    let target = fixture.counter();
    AFTER_STAGE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(target, b"17").unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"17");
    fixture.no_scratch();
}

#[test]
fn prepublication_physical_loss_never_writes_replacement_or_original_counter() {
    let fixture = Fixture::new(Some(b"9"));
    let dir = fixture.directory();
    let held = dir.with_extension("held");
    let replacement = dir.clone();
    let original = held.clone();
    AFTER_STAGE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, &original).unwrap();
            fs::create_dir(&replacement).unwrap();
            fs::write(replacement.join("sequence"), b"77").unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
    assert_eq!(fs::read(held.join("sequence")).unwrap(), b"9");
    assert_eq!(fs::read_dir(held).unwrap().count(), 1);
}

#[test]
fn postpublication_physical_loss_is_uncertain_not_rollback_or_replacement_effect() {
    let fixture = Fixture::new(Some(b"9"));
    let dir = fixture.directory();
    let held = dir.with_extension("held");
    let replacement = dir.clone();
    let original = held.clone();
    AFTER_PUBLISH.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, &original).unwrap();
            fs::create_dir(&replacement).unwrap();
            fs::write(replacement.join("sequence"), b"77").unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
    assert_eq!(fs::read(held.join("sequence")).unwrap(), b"10");
    assert_eq!(fs::read_dir(held).unwrap().count(), 1);
}

#[test]
fn deadline_refuses_before_effect() {
    let fixture = Fixture::new(Some(b"9"));
    assert!(fixture.io.reserve_counter(9, Instant::now()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
    fixture.no_scratch();
}

#[test]
fn replacement_counter_with_same_bytes_after_publication_is_uncertain() {
    let fixture = Fixture::new(Some(b"9"));
    let target = fixture.counter();
    let old = target.with_extension("published");
    let held = old.clone();
    AFTER_PUBLISH.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&target, &held).unwrap();
            fs::write(target, b"10").unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"10");
    assert_eq!(fs::read(old).unwrap(), b"10");
}

#[test]
fn same_inode_permission_change_after_publication_is_uncertain() {
    let fixture = Fixture::new(Some(b"9"));
    fs::set_permissions(fixture.counter(), fs::Permissions::from_mode(0o640)).unwrap();
    let target = fixture.counter();
    AFTER_PUBLISH.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::set_permissions(target, fs::Permissions::from_mode(0o600)).unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"10");
    assert_eq!(
        fs::metadata(fixture.counter()).unwrap().mode() & 0o777,
        0o600
    );
    fixture.no_scratch();
}

#[test]
fn permission_change_during_settlement_cannot_be_rebased_as_valid() {
    let fixture = Fixture::new(Some(b"9"));
    fs::set_permissions(fixture.counter(), fs::Permissions::from_mode(0o640)).unwrap();
    let directory = fixture.directory();
    BEFORE_RENAME.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            let staged = fs::read_dir(directory)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(".ordinary-observation-")
                })
                .unwrap();
            fs::set_permissions(staged, fs::Permissions::from_mode(0o600)).unwrap();
        }))
    });
    assert!(fixture.io.reserve_counter(9, deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"10");
    assert_eq!(
        fs::metadata(fixture.counter()).unwrap().mode() & 0o777,
        0o600
    );
    fixture.no_scratch();
}
