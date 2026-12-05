use super::*;
use crate::workspace_runtime::WorkspaceLease;
use std::time::{Duration, Instant};

struct Fixture {
    _outer: tempfile::TempDir,
    root: PathBuf,
    lease: Arc<WorkspaceLease>,
}

impl Fixture {
    fn new(counter: Option<&[u8]>) -> Self {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("metadata");
        let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
        fs::create_dir(root.join("workflow-observations")).unwrap();
        let fixture = Self {
            _outer: outer,
            root,
            lease,
        };
        if let Some(counter) = counter {
            fs::write(fixture.counter(), counter).unwrap();
        }
        fixture
    }

    fn directory(&self) -> PathBuf {
        self.root.join("workflow-observations")
    }

    fn counter(&self) -> PathBuf {
        self.directory().join("sequence")
    }

    fn reserve(&self) -> StartingDomain {
        StartingDomain::reserve(&self.root, self.lease.clone()).unwrap()
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

fn candidate() -> ObservationCandidate {
    ObservationCandidate {
        kind: ObservationKind::Obstacle,
        description: "Synthetic obstacle".into(),
        evidence: "Synthetic evidence".into(),
        problem_area: None,
        reported_impact: Impact::Low,
        confidence: None,
    }
}

#[test]
fn real_writer_cache_is_reconstructed_once_under_original_owner() {
    let fixture = Fixture::new(None);
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let RecordOutcome::Accepted(row) = legacy
        .record_observation("fixture", ObservationOrigin::Agent, "retry", candidate())
        .unwrap()
    else {
        panic!("fresh synthetic report was not accepted")
    };
    // A counter-before-append gap is not filled from retained max.
    fs::write(fixture.counter(), b"9").unwrap();
    let segment = fixture.directory().join("fixture.ndjson");
    let original = fs::read(&segment).unwrap();

    let domain = fixture.reserve();
    assert!(domain.current_counter(deadline()).is_err());
    assert!(legacy.workspace_observations().is_err());
    assert!(WorkflowObservationStore::open(fixture.root.clone()).is_err());
    assert!(SqlCandidate::bind(&fixture.root, &fixture.lease).is_err());
    domain.establish(deadline()).unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
    {
        let state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &*state else {
            panic!("coherent starting state was not published");
        };
        assert_eq!(inner.last_issued_sequence, 9);
        assert!(!inner.degraded);
        assert_eq!(
            inner.session_cache["fixture"].observations[0].observation,
            row
        );
        assert_eq!(
            inner.idempotency[&("fixture".to_owned(), hash_key("fixture", "retry"))].sequence,
            1
        );
        assert_eq!(window::select(inner, 8).unwrap().high, 9);
    }
    // An already qualified lifetime cannot be rebuilt as a new cache.
    assert!(domain.establish(deadline()).is_err());
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
    assert_eq!(fs::read(segment).unwrap(), original);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
}

#[test]
fn unproved_initial_counter_never_rehabilitates_the_reserved_lifetime() {
    for raw in [
        None,
        Some(b"".as_slice()),
        Some(b"0"),
        Some(b"bad"),
        Some(b"18446744073709551615"),
    ] {
        let fixture = Fixture::new(raw);
        let domain = fixture.reserve();
        assert!(domain.establish(deadline()).is_err(), "{raw:?}");
        assert!(domain.current_counter(deadline()).is_err());
        assert_eq!(fs::read(fixture.counter()).ok().as_deref(), raw);
        fs::write(fixture.counter(), b"9").unwrap();
        assert!(domain.establish(deadline()).is_err());
        assert!(domain.current_counter(deadline()).is_err());
        assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
    }
}

#[test]
fn ambiguous_retained_bytes_and_sql_markers_never_repair_or_publish() {
    for raw in [
        b"{\n".as_slice(),
        b"{\"record\":\"sql_observation_v1\"}\n",
        b"\n",
    ] {
        let fixture = Fixture::new(Some(b"9"));
        let file = fixture.directory().join("fixture.ndjson");
        fs::write(&file, raw).unwrap();
        let domain = fixture.reserve();
        assert!(domain.establish(deadline()).is_err());
        assert_eq!(fs::read(&file).unwrap(), raw);
        fs::remove_file(file).unwrap();
        assert!(domain.establish(deadline()).is_err());
        assert!(domain.current_counter(deadline()).is_err());
    }
    for marker in ["format.json", "session-store"] {
        let fixture = Fixture::new(Some(b"9"));
        let marker = fixture.root.join(marker);
        fs::create_dir(&marker).unwrap();
        assert!(StartingDomain::reserve(&fixture.root, fixture.lease.clone()).is_err());
        fs::remove_dir(&marker).unwrap();
        let domain = fixture.reserve();
        fs::create_dir(&marker).unwrap();
        assert!(domain.establish(deadline()).is_err());
        assert!(marker.is_dir());
        fs::remove_dir(marker).unwrap();
        assert!(domain.establish(deadline()).is_err());
    }
    let fixture = Fixture::new(Some(b"9"));
    let marker = fixture.root.join("format.json");
    std::os::unix::fs::symlink("missing-target", &marker).unwrap();
    assert!(StartingDomain::reserve(&fixture.root, fixture.lease.clone()).is_err());
    assert!(fs::symlink_metadata(marker)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn unexpected_current_counter_poisons_even_after_exact_bytes_are_restored() {
    for value in [
        None,
        Some(b"8".as_slice()),
        Some(b"10"),
        Some(b"bad"),
        Some(b"09"),
        Some(b"18446744073709551615"),
    ] {
        let fixture = Fixture::new(Some(b"9"));
        let domain = fixture.reserve();
        domain.establish(deadline()).unwrap();
        match value {
            None => fs::remove_file(fixture.counter()).unwrap(),
            Some(raw) => fs::write(fixture.counter(), raw).unwrap(),
        }
        assert!(domain.current_counter(deadline()).is_err(), "{value:?}");
        fs::write(fixture.counter(), b"9").unwrap();
        assert!(domain.current_counter(deadline()).is_err());
        assert!(domain.establish(deadline()).is_err());
    }
}

#[test]
fn currentness_accepts_exact_counter_replacement_but_refuses_sql_appearance() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let scratch = fixture.directory().join("synthetic-scratch");
    fs::write(&scratch, b"9").unwrap();
    fs::rename(&scratch, fixture.counter()).unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
    let marker = fixture.root.join("session-store");
    fs::create_dir(&marker).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    fs::remove_dir(marker).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn detected_root_child_or_lease_replacement_is_irreversible() {
    for target in ["root", "child", "lease"] {
        let fixture = Fixture::new(Some(b"9"));
        let domain = fixture.reserve();
        domain.establish(deadline()).unwrap();
        let original = match target {
            "root" => fixture.root.clone(),
            "child" => fixture.directory(),
            _ => fixture.root.join(".sidecar.lock"),
        };
        let held = original.with_extension("held");
        fs::rename(&original, &held).unwrap();
        match target {
            "root" => {
                fs::create_dir_all(fixture.directory()).unwrap();
                fs::write(fixture.counter(), b"9").unwrap();
            }
            "child" => {
                fs::create_dir(&original).unwrap();
                fs::write(fixture.counter(), b"9").unwrap();
            }
            _ => fs::write(&original, b"replacement").unwrap(),
        }
        assert!(domain.current_counter(deadline()).is_err(), "{target}");
        match target {
            "lease" => fs::remove_file(&original).unwrap(),
            _ => fs::remove_dir_all(&original).unwrap(),
        }
        fs::rename(held, original).unwrap();
        assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
        assert!(domain.current_counter(deadline()).is_err());
        assert!(domain.establish(deadline()).is_err());
    }
}

#[test]
fn busy_retirement_leaves_proof_intact_idle_retirement_fences_lifetime() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let permit = domain.domain.admit().unwrap();
    assert_eq!(
        domain.try_retire().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
    drop(permit);
    domain.try_retire().unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    assert!(domain.establish(deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
}

#[test]
fn expired_proof_refuses_without_rehabilitation() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    assert!(domain.establish(Instant::now()).is_err());
    assert!(domain.establish(deadline()).is_err());
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    assert!(domain.current_counter(Instant::now()).is_err());
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn retained_slot_above_counter_refuses_even_with_valid_ordinary_rows() {
    let fixture = Fixture::new(None);
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    legacy
        .record_observation("fixture", ObservationOrigin::Agent, "a", candidate())
        .unwrap();
    legacy
        .record_observation("fixture", ObservationOrigin::Agent, "b", candidate())
        .unwrap();
    fs::write(fixture.counter(), b"1").unwrap();
    let segment = fixture.directory().join("fixture.ndjson");
    let original = fs::read(&segment).unwrap();
    let domain = fixture.reserve();
    assert!(domain.establish(deadline()).is_err());
    assert_eq!(fs::read(&segment).unwrap(), original);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"1");
    fs::write(fixture.counter(), b"2").unwrap();
    assert!(domain.establish(deadline()).is_err());
}

#[test]
fn change_between_reconstruction_and_publication_never_publishes_cache() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    let path = fixture.counter();
    AFTER_RECONSTRUCTION.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(path, b"10").unwrap();
        }))
    });
    assert!(domain.establish(deadline()).is_err());
    assert!(matches!(
        *domain.state.lock().unwrap(),
        StartingState::Unavailable
    ));
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"10");
    fs::write(fixture.counter(), b"9").unwrap();
    assert!(domain.establish(deadline()).is_err());
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn segment_or_namespace_change_after_decode_prevents_publication() {
    for change in ["segment", "new-entry"] {
        let fixture = Fixture::new(Some(b"9"));
        let existing = fixture.directory().join("fixture.ndjson");
        fs::write(&existing, b"").unwrap();
        let changed = if change == "segment" {
            existing.clone()
        } else {
            fixture.directory().join("other.ndjson")
        };
        let domain = fixture.reserve();
        let target = changed.clone();
        AFTER_RECONSTRUCTION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                fs::write(target, b"\n").unwrap();
            }))
        });
        assert!(domain.establish(deadline()).is_err(), "{change}");
        assert!(matches!(
            *domain.state.lock().unwrap(),
            StartingState::Unavailable
        ));
        assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
        if change == "segment" {
            fs::write(changed, b"").unwrap();
        } else {
            fs::remove_file(changed).unwrap();
        }
        assert!(domain.establish(deadline()).is_err());
        assert!(domain.current_counter(deadline()).is_err());
    }
}

#[test]
fn concurrent_start_attempts_publish_only_one_cache() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = Arc::new(fixture.reserve());
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let domain = domain.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                domain.establish(deadline()).is_ok()
            })
        })
        .collect();
    barrier.wait();
    assert_eq!(
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .filter(|ok| *ok)
            .count(),
        1
    );
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
}
