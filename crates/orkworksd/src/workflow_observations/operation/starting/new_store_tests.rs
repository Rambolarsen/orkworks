use super::*;
use ordinary_io::{
    AFTER_NEW_DIRECTORY, AFTER_ZERO_FILE_SYNC, AFTER_ZERO_PUBLICATION, BEFORE_NEW_DIRECTORY,
};

struct NewFixture {
    _outer: tempfile::TempDir,
    root: PathBuf,
    lease: Arc<WorkspaceLease>,
}

impl NewFixture {
    fn new() -> Self {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("metadata");
        let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
        Self {
            _outer: outer,
            root,
            lease,
        }
    }

    fn directory(&self) -> PathBuf {
        self.root.join("workflow-observations")
    }

    fn create(&self) -> io::Result<StartingDomain> {
        StartingDomain::create_new(&self.root, self.lease.clone(), deadline())
    }

    fn existing_zero_refuses(&self) {
        let domain = StartingDomain::reserve(&self.root, self.lease.clone()).unwrap();
        assert!(domain.establish(deadline()).is_err());
        assert!(domain.current_counter(deadline()).is_err());
    }
}

fn deadline() -> Instant {
    Instant::now() + crate::workflow_observations::OPERATION_BOUND
}

fn record(domain: &StartingDomain) -> Result<RecordOutcome, RecordError> {
    domain.record(
        "synthetic",
        ObservationOrigin::Agent,
        "key",
        ObservationCandidate {
            kind: ObservationKind::Obstacle,
            description: "Synthetic obstacle".into(),
            evidence: "Synthetic evidence".into(),
            problem_area: None,
            reported_impact: Impact::Low,
            confidence: None,
        },
        deadline(),
    )
}

#[test]
fn exclusive_new_store_proves_empty_zero_and_issues_first_slot() {
    let fixture = NewFixture::new();
    let domain = fixture.create().unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 0);
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
    assert_eq!(fs::read_dir(fixture.directory()).unwrap().count(), 1);
    {
        let state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &*state else {
            panic!("zero not qualified")
        };
        assert!(inner.session_cache.is_empty());
        assert!(inner.idempotency.is_empty());
        let selected = window::select(inner, 0).unwrap();
        assert_eq!(selected.high, 0);
        assert!(!selected.closed);
    }
    assert!(fixture.create().is_err());
    assert!(WorkflowObservationStore::open(fixture.root.clone()).is_err());
    let RecordOutcome::Accepted(row) = record(&domain).unwrap() else {
        panic!("first row missing")
    };
    assert_eq!(row.sequence, 1);
    assert!(matches!(
        record(&domain),
        Ok(RecordOutcome::Duplicate { sequence: 1, .. })
    ));
    assert_eq!(domain.current_counter(deadline()).unwrap(), 1);
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"1"
    );
    domain.try_retire().unwrap();
    assert!(record(&domain).is_err());
}

#[test]
fn existing_child_is_never_adopted_as_exclusive_zero() {
    for raw in [None, Some(b"0".as_slice()), Some(b"bad"), Some(b"9")] {
        let fixture = NewFixture::new();
        fs::create_dir(fixture.directory()).unwrap();
        let counter = fixture.directory().join("sequence");
        if let Some(raw) = raw {
            fs::write(&counter, raw).unwrap();
        }
        assert!(fixture.create().is_err());
        assert_eq!(fs::read(counter).ok().as_deref(), raw);
    }
}

#[test]
fn persisted_zero_cannot_qualify_after_reopening_or_replacement() {
    let fixture = NewFixture::new();
    let domain = fixture.create().unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 0);
    domain.try_retire().unwrap();
    let replacement = domain.domain.replace().unwrap();
    assert!(replacement
        .admit()
        .unwrap()
        .reserve_record_counter(0, deadline())
        .is_err());
    drop(replacement);
    drop(domain);
    assert!(fixture.create().is_err());
    fixture.existing_zero_refuses();
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
}

#[test]
fn replaced_zero_counter_refuses_before_first_issuance() {
    let fixture = NewFixture::new();
    let domain = fixture.create().unwrap();
    let path = fixture.directory().join("sequence");
    let held = fixture.root.join("held-counter");
    fs::rename(&path, &held).unwrap();
    fs::write(&path, b"0").unwrap();
    assert!(record(&domain).is_err());
    assert!(!fixture.directory().join("synthetic.ndjson").exists());
    assert_eq!(fs::read(&path).unwrap(), b"0");
    fs::remove_file(&path).unwrap();
    fs::rename(held, path).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn root_only_reservation_excludes_legacy_sql_and_second_initializer() {
    let fixture = NewFixture::new();
    let root = fixture.root.clone();
    let lease = fixture.lease.clone();
    BEFORE_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            assert!(WorkflowObservationStore::open(root.clone()).is_err());
            assert!(SqlCandidate::bind(&root, &lease).is_err());
            // Avoid a recursive test hook; it is taken before invoking.
            assert!(StartingDomain::create_new(&root, lease, deadline()).is_err());
            assert!(!root.join("workflow-observations").exists());
        }))
    });
    let domain = fixture.create().unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 0);
}

#[test]
fn child_appearing_before_exclusive_mkdir_is_not_touched() {
    let fixture = NewFixture::new();
    let child = fixture.directory();
    BEFORE_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::create_dir(&child).unwrap();
            fs::write(child.join("sequence"), b"17").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"17"
    );
    assert!(fixture.create().is_err());
}

#[test]
fn marker_appearing_after_directory_creation_refuses_without_counter() {
    let fixture = NewFixture::new();
    let marker = fixture.root.join("format.json");
    AFTER_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(marker, b"synthetic marker").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert!(fixture.directory().is_dir());
    assert!(!fixture.directory().join("sequence").exists());
    fs::remove_file(fixture.root.join("format.json")).unwrap();
    assert!(fixture.create().is_err());
    fixture.existing_zero_refuses();
}

#[test]
fn extra_segment_after_zero_publication_refuses_without_rollback() {
    let fixture = NewFixture::new();
    let segment = fixture.directory().join("extra.ndjson");
    AFTER_ZERO_PUBLICATION.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(segment, b"").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
    assert!(fixture.directory().join("extra.ndjson").exists());
    fs::remove_file(fixture.directory().join("extra.ndjson")).unwrap();
    assert!(fixture.create().is_err());
    fixture.existing_zero_refuses();
}

#[test]
fn root_replacement_before_mkdir_refuses_on_original_and_replacement() {
    let fixture = NewFixture::new();
    let root = fixture.root.clone();
    let held = fixture.root.with_extension("held");
    let saved = held.clone();
    BEFORE_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&root, &saved).unwrap();
            fs::create_dir(&root).unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert!(!fixture.directory().exists());
    assert!(!held.join("workflow-observations").exists());
}

#[test]
fn lease_replacement_after_directory_creation_prevents_counter_creation() {
    let fixture = NewFixture::new();
    let lock = fixture.root.join(".sidecar.lock");
    let held = fixture.root.join("old-lock");
    AFTER_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&lock, held).unwrap();
            fs::write(lock, b"replacement").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert!(fixture.directory().is_dir());
    assert!(!fixture.directory().join("sequence").exists());
}

#[test]
fn preexisting_markers_and_expired_deadline_are_inert() {
    for marker in ["format.json", "session-store"] {
        let fixture = NewFixture::new();
        fs::write(fixture.root.join(marker), b"synthetic").unwrap();
        assert!(fixture.create().is_err());
        assert!(!fixture.directory().exists());
    }
    let fixture = NewFixture::new();
    assert!(
        StartingDomain::create_new(&fixture.root, fixture.lease.clone(), Instant::now()).is_err()
    );
    assert!(!fixture.directory().exists());
}

#[test]
fn concurrent_initializers_publish_exactly_one_qualified_domain() {
    let fixture = Arc::new(NewFixture::new());
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let fixture = fixture.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                fixture.create()
            })
        })
        .collect();
    barrier.wait();
    let qualified: Vec<_> = handles
        .into_iter()
        .filter_map(|handle| handle.join().unwrap().ok())
        .collect();
    assert_eq!(qualified.len(), 1);
    assert_eq!(qualified[0].current_counter(deadline()).unwrap(), 0);
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
}

#[test]
fn symlink_child_and_wrong_lease_never_create_or_modify_storage() {
    let fixture = NewFixture::new();
    let target = fixture.root.join("unrelated");
    fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, fixture.directory()).unwrap();
    assert!(fixture.create().is_err());
    assert!(fs::read_dir(&target).unwrap().next().is_none());
    let other = NewFixture::new();
    assert!(StartingDomain::create_new(&other.root, fixture.lease.clone(), deadline()).is_err());
    assert!(!other.directory().exists());
}

#[test]
fn replacement_zero_after_publication_is_not_rebaselined() {
    let fixture = NewFixture::new();
    let path = fixture.directory().join("sequence");
    let saved = fixture.root.join("original-zero");
    AFTER_ZERO_PUBLICATION.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&path, saved).unwrap();
            fs::write(path, b"0").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
    assert!(fixture.create().is_err());
    fixture.existing_zero_refuses();
}

#[test]
fn zero_with_unexpected_retained_segment_invalidates_before_issuance() {
    let fixture = NewFixture::new();
    let domain = fixture.create().unwrap();
    let path = fixture.directory().join("extra.ndjson");
    fs::write(&path, b"").unwrap();
    assert!(record(&domain).is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
    fs::remove_file(path).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn metadata_change_during_zero_settlement_never_qualifies() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = NewFixture::new();
    let path = fixture.directory().join("sequence");
    AFTER_ZERO_FILE_SYNC.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode ^ 0o100)).unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"0"
    );
    assert!(fixture.create().is_err());
    fixture.existing_zero_refuses();
}

#[test]
fn live_prior_storage_claim_does_not_reset_missing_child_to_zero() {
    let fixture = NewFixture::new();
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let RecordOutcome::Accepted(row) = legacy
        .record_observation(
            "old",
            ObservationOrigin::Agent,
            "key",
            ObservationCandidate {
                kind: ObservationKind::Obstacle,
                description: "Synthetic obstacle".into(),
                evidence: "Synthetic evidence".into(),
                problem_area: None,
                reported_impact: Impact::Low,
                confidence: None,
            },
        )
        .unwrap()
    else {
        panic!("legacy fixture missing")
    };
    let saved = fixture.root.join("old-observations");
    fs::rename(fixture.directory(), &saved).unwrap();
    let old_bytes = fs::read(saved.join("old.ndjson")).unwrap();
    assert!(fixture.create().is_err());
    assert!(!fixture.directory().exists());
    assert_eq!(fs::read(saved.join("sequence")).unwrap(), b"1");
    assert_eq!(fs::read(saved.join("old.ndjson")).unwrap(), old_bytes);
    assert_eq!(legacy.session_observations("old").unwrap(), vec![row]);
}

#[test]
fn first_issued_gap_does_not_restore_zero_authority() {
    let fixture = NewFixture::new();
    let domain = fixture.create().unwrap();
    let path = fixture.directory().join("sequence");
    AFTER_RECORD_COUNTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(path, b"2").unwrap();
        }))
    });
    assert!(record(&domain).is_err());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"2"
    );
    assert!(!fixture.directory().join("synthetic.ndjson").exists());
    fs::write(fixture.directory().join("sequence"), b"1").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    assert!(record(&domain).is_err());
}

#[test]
fn replaced_child_after_creation_never_initializes_replacement() {
    let fixture = NewFixture::new();
    let child = fixture.directory();
    let held = fixture.root.join("created-child");
    let saved = held.clone();
    AFTER_NEW_DIRECTORY.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&child, saved).unwrap();
            fs::create_dir(&child).unwrap();
            fs::write(child.join("sequence"), b"19").unwrap();
        }))
    });
    assert!(fixture.create().is_err());
    assert!(!held.join("sequence").exists());
    assert_eq!(
        fs::read(fixture.directory().join("sequence")).unwrap(),
        b"19"
    );
}
