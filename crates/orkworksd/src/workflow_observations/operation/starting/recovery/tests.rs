use super::*;
use crate::workflow_observations::ordinary_io::{
    AFTER_RECOVERY_PLAN, AFTER_RECOVERY_TRUNCATE, BEFORE_RECOVERY_TRUNCATE,
    RECOVERY_TRUNCATE_SYNC_HOOK,
};

struct Fixture {
    _outer: tempfile::TempDir,
    root: PathBuf,
    lease: Arc<WorkspaceLease>,
}

impl Fixture {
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
    fn counter(&self) -> PathBuf {
        self.directory().join("sequence")
    }
    fn segment(&self, session: &str) -> PathBuf {
        self.directory().join(format!("{session}.ndjson"))
    }

    fn reserve(&self) -> StartingDomain {
        StartingDomain::reserve(&self.root, self.lease.clone()).unwrap()
    }

    fn recovery(&self) -> (StartingDomain, RecoveryDomain) {
        let old = self.reserve();
        old.try_retire().unwrap();
        let recovery = old.reserve_recovery(deadline()).unwrap();
        (old, recovery)
    }

    fn append(&self, session: &str, bytes: &[u8]) {
        fs::OpenOptions::new()
            .append(true)
            .open(self.segment(session))
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }
}

fn deadline() -> Instant {
    Instant::now() + crate::workflow_observations::OPERATION_BOUND
}

fn candidate() -> ObservationCandidate {
    ObservationCandidate {
        kind: ObservationKind::Obstacle,
        description: "Synthetic repeated obstacle".into(),
        evidence: "Synthetic evidence".into(),
        problem_area: None,
        reported_impact: Impact::Low,
        confidence: Some(0.8),
    }
}

fn seeded() -> Fixture {
    let fixture = Fixture::new();
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let now = Utc::now();
    for i in 0..4 {
        legacy.test_set_clock(now - chrono::Duration::seconds(10 - i));
        assert!(matches!(
            legacy.record_observation(
                "a",
                ObservationOrigin::Peon,
                &format!("key-{i}"),
                candidate()
            ),
            Ok(RecordOutcome::Accepted(_))
        ));
    }
    legacy.test_set_clock(now);
    legacy
        .record_observation("b", ObservationOrigin::Agent, "other", candidate())
        .unwrap();
    assert_eq!(
        legacy
            .trim_redundant_occurrences(now, &HashSet::new())
            .unwrap()
            .len(),
        2
    );
    drop(legacy);
    fixture
}

fn assert_unavailable(recovery: &RecoveryDomain) {
    assert!(matches!(
        *recovery.state.lock().unwrap(),
        RecoveryState::Unavailable
    ));
    assert!(recovery.recover(deadline()).is_err());
}

fn compare_inner(actual: &StoreInner, expected: &StoreInner) {
    assert_eq!(actual.last_issued_sequence, expected.last_issued_sequence);
    assert_eq!(actual.degraded, expected.degraded);
    assert_eq!(actual.session_cache.len(), expected.session_cache.len());
    for (id, cache) in &expected.session_cache {
        assert_eq!(actual.session_cache[id].observations, cache.observations);
        assert_eq!(actual.session_cache[id].tombstones, cache.tombstones);
    }
    assert_eq!(actual.idempotency.len(), expected.idempotency.len());
    for (key, entry) in &expected.idempotency {
        let actual = &actual.idempotency[key];
        assert_eq!(actual.sequence, entry.sequence);
        assert_eq!(actual.observation_id, entry.observation_id);
        assert_eq!(actual.accepted_at, entry.accepted_at);
        assert_eq!(actual.payload_hash, entry.payload_hash);
    }
    assert_eq!(
        serde_json::to_value(&actual.diagnostics).unwrap(),
        serde_json::to_value(&expected.diagnostics).unwrap()
    );
}

#[test]
fn anchored_tolerant_recovery_matches_ordinary_prefix_cache_retry_and_diagnostics() {
    let fixture = seeded();
    let mut a = b"interior corruption\n".to_vec();
    a.extend(fs::read(fixture.segment("a")).unwrap());
    let prefix = a.clone();
    a.extend(b"{\"record\": \"observation\"");
    fs::write(fixture.segment("a"), a).unwrap();
    let mut b = fs::read(fixture.segment("b")).unwrap();
    assert_eq!(b.pop(), Some(b'\n'));
    fs::write(fixture.segment("b"), &b).unwrap();
    fs::write(fixture.segment("empty"), b" \n\t").unwrap();
    fs::write(
        fixture.directory().join("a.ndjson.tmp"),
        b"untouched ignored",
    )
    .unwrap();
    fs::write(fixture.directory().join(".ndjson"), b"ignored dotfile").unwrap();

    let parity = Fixture::new();
    fs::create_dir(parity.directory()).unwrap();
    for name in [
        "sequence",
        "a.ndjson",
        "b.ndjson",
        "empty.ndjson",
        "a.ndjson.tmp",
        ".ndjson",
    ] {
        fs::copy(
            fixture.directory().join(name),
            parity.directory().join(name),
        )
        .unwrap();
    }
    let legacy = WorkflowObservationStore::open(parity.root.clone()).unwrap();
    let old = fixture.reserve();
    assert!(old.establish(deadline()).is_err());
    old.try_retire().unwrap();
    let recovery = old.reserve_recovery(deadline()).unwrap();
    recovery.recover(deadline()).unwrap();
    let state = recovery.state.lock().unwrap();
    let RecoveryState::Recovered(actual) = &*state else {
        panic!("no unqualified recovery")
    };
    compare_inner(actual, &legacy.inner.lock().unwrap());
    assert_eq!(actual.last_issued_sequence, 5);
    assert_eq!(actual.session_cache["a"].tombstones.len(), 2);
    assert_eq!(
        actual.idempotency[&("a".into(), hash_key("a", "key-1"))].sequence,
        2
    );
    for name in [
        "sequence",
        "a.ndjson",
        "b.ndjson",
        "empty.ndjson",
        "a.ndjson.tmp",
        ".ndjson",
    ] {
        assert_eq!(
            fs::read(fixture.directory().join(name)).unwrap(),
            fs::read(parity.directory().join(name)).unwrap()
        );
    }
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), prefix);
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), b);
    drop(state);
    assert!(old.current_counter(deadline()).is_err());
    assert!(old.establish(deadline()).is_err());
    assert!(old.reserve_recovery(deadline()).is_err());
    assert!(WorkflowObservationStore::open(fixture.root.clone()).is_err());
    assert!(recovery.recover(deadline()).is_err());
}

#[test]
fn recovered_counter_policy_matches_legacy_without_any_counter_effect() {
    for (raw, expected, degraded) in [
        (None, 5, false),
        (Some(b"1".as_slice()), 5, false),
        (Some(b" 9 \n"), 9, false),
        (Some(b"bad"), 0, true),
        (Some(b""), 0, true),
        (Some(b"\xff"), 5, false),
        (Some(b"0"), 5, false),
        (Some(b"18446744073709551615"), u64::MAX, false),
    ] {
        let fixture = seeded();
        match raw {
            Some(raw) => fs::write(fixture.counter(), raw).unwrap(),
            None => fs::remove_file(fixture.counter()).unwrap(),
        }
        let (_old, recovery) = fixture.recovery();
        recovery.recover(deadline()).unwrap();
        let state = recovery.state.lock().unwrap();
        let RecoveryState::Recovered(inner) = &*state else {
            panic!("no recovery")
        };
        assert_eq!(inner.last_issued_sequence, expected);
        assert_eq!(inner.degraded, degraded);
        assert_eq!(
            inner.diagnostics.contains_key(WORKSPACE_DIAGNOSTIC_KEY),
            degraded
        );
        assert_eq!(fs::read(fixture.counter()).ok().as_deref(), raw);
    }
}

#[test]
fn multiple_exact_tail_repairs_preserve_all_other_manifest_entries() {
    let fixture = seeded();
    let a = fs::read(fixture.segment("a")).unwrap();
    let b = fs::read(fixture.segment("b")).unwrap();
    fixture.append("a", b"{broken");
    fixture.append("b", b"invalid");
    fs::write(fixture.directory().join("ignored.tmp"), b"preserved").unwrap();
    let (_old, recovery) = fixture.recovery();
    recovery.recover(deadline()).unwrap();
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), a);
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), b);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"5");
    assert_eq!(
        fs::read(fixture.directory().join("ignored.tmp")).unwrap(),
        b"preserved"
    );
}

#[test]
fn reserved_sql_tags_without_markers_refuse_all_repairs_even_malformed() {
    for raw in [
        br#"{"record":"sql_observation_v1"}"#.as_slice(),
        br#"{"broken":?,"record":"sql_tombstone_v1","origin":{}"#,
        b"{\"record\":\"sql_observation_v1\"}\nordinary tail",
    ] {
        let fixture = seeded();
        fixture.append("a", b"synthetic crash tail");
        let a = fs::read(fixture.segment("a")).unwrap();
        fs::write(fixture.segment("z"), raw).unwrap();
        let (_old, recovery) = fixture.recovery();
        assert!(recovery.recover(deadline()).is_err());
        assert_unavailable(&recovery);
        assert_eq!(fs::read(fixture.segment("a")).unwrap(), a);
        assert_eq!(fs::read(fixture.segment("z")).unwrap(), raw);
    }
}

#[test]
fn unsupported_linked_or_ill_typed_segment_refuses_all_repairs() {
    for kind in 0..3 {
        let fixture = seeded();
        fixture.append("a", b"tail");
        let a = fs::read(fixture.segment("a")).unwrap();
        let target = fixture.root.join("unrelated");
        fs::write(&target, b"untouched").unwrap();
        let path = fixture.segment("z");
        match kind {
            0 => std::os::unix::fs::symlink(&target, &path).unwrap(),
            1 => fs::hard_link(&target, &path).unwrap(),
            _ => fs::create_dir(&path).unwrap(),
        }
        let (_old, recovery) = fixture.recovery();
        assert!(recovery.recover(deadline()).is_err());
        assert_unavailable(&recovery);
        assert_eq!(fs::read(fixture.segment("a")).unwrap(), a);
        assert_eq!(fs::read(target).unwrap(), b"untouched");
    }
}

#[test]
fn aggregate_line_and_single_line_limits_refuse_before_any_truncate() {
    for oversized in [false, true] {
        let fixture = seeded();
        fixture.append("a", b"tail");
        let a = fs::read(fixture.segment("a")).unwrap();
        if oversized {
            fs::write(fixture.segment("z"), vec![b' '; 65537]).unwrap();
        } else {
            fs::write(fixture.segment("y"), b" \n".repeat(32769)).unwrap();
            fs::write(fixture.segment("z"), b" \n".repeat(32769)).unwrap();
        }
        let (_old, recovery) = fixture.recovery();
        assert!(recovery.recover(deadline()).is_err());
        assert_unavailable(&recovery);
        assert_eq!(fs::read(fixture.segment("a")).unwrap(), a);
    }
}

#[test]
fn marker_preflight_and_active_old_domain_refuse_replacement_without_effects() {
    let fixture = seeded();
    let old = fixture.reserve();
    old.establish(deadline()).unwrap();
    assert!(old.reserve_recovery(deadline()).is_err());
    assert_eq!(old.current_counter(deadline()).unwrap(), 5);
    old.try_retire().unwrap();
    fs::write(fixture.root.join("format.json"), b"marker").unwrap();
    assert!(old.reserve_recovery(deadline()).is_err());
    fs::remove_file(fixture.root.join("format.json")).unwrap();
    let recovery = old.reserve_recovery(deadline()).unwrap();
    recovery.recover(deadline()).unwrap();
    assert!(old.current_counter(deadline()).is_err());
}

#[test]
fn same_counter_non_target_change_after_plan_stops_before_any_repair() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let a = fs::read(fixture.segment("a")).unwrap();
    let path = fixture.segment("b");
    AFTER_RECOVERY_PLAN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || fs::write(path, b"changed").unwrap()))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), a);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"5");
}

#[test]
fn replacement_leaf_after_malformed_tail_plan_never_receives_truncate() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let raw = fs::read(fixture.segment("a")).unwrap();
    let path = fixture.segment("a");
    let held = fixture.root.join("held-a");
    let saved = held.clone();
    let copied = raw.clone();
    BEFORE_RECOVERY_TRUNCATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&path, saved).unwrap();
            fs::write(path, copied).unwrap();
        }))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
    assert_eq!(fs::read(held).unwrap(), raw);
}

#[test]
fn directory_replacement_before_truncate_never_touches_either_target() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let raw = fs::read(fixture.segment("a")).unwrap();
    let dir = fixture.directory();
    let saved = fixture.root.join("held");
    let held = saved.clone();
    BEFORE_RECOVERY_TRUNCATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&dir, held).unwrap();
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("sequence"), b"77").unwrap();
            fs::write(dir.join("a.ndjson"), b"replacement").unwrap();
        }))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(saved.join("a.ndjson")).unwrap(), raw);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), b"replacement");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
}

#[test]
fn counter_change_after_truncate_refuses_cache_then_fresh_unqualified_retry() {
    let fixture = seeded();
    let prefix = fs::read(fixture.segment("a")).unwrap();
    fixture.append("a", b"tail");
    let b_prefix = fs::read(fixture.segment("b")).unwrap();
    fixture.append("b", b"second tail");
    let b_prior = fs::read(fixture.segment("b")).unwrap();
    let path = fixture.counter();
    AFTER_RECOVERY_TRUNCATE
        .with(|hook| *hook.borrow_mut() = Some(Box::new(move || fs::write(path, b"6").unwrap())));
    let (old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), prefix);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), b_prior);
    assert!(recovery.reserve_replacement(deadline()).is_err());
    recovery.try_retire().unwrap();
    let next = recovery.reserve_replacement(deadline()).unwrap();
    next.recover(deadline()).unwrap();
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), b_prefix);
    let state = next.state.lock().unwrap();
    let RecoveryState::Recovered(inner) = &*state else {
        panic!("fresh recovery missing")
    };
    assert_eq!(inner.last_issued_sequence, 6);
    assert!(old.current_counter(deadline()).is_err());
    assert!(recovery.recover(deadline()).is_err());
}

#[test]
fn same_byte_replacement_after_truncate_is_not_rebaselined() {
    let fixture = seeded();
    let prefix = fs::read(fixture.segment("a")).unwrap();
    fixture.append("a", b"tail");
    let path = fixture.segment("a");
    let saved = fixture.root.join("held-a");
    let copied = prefix.clone();
    AFTER_RECOVERY_TRUNCATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&path, saved).unwrap();
            fs::write(path, copied).unwrap();
        }))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), prefix);
}

#[test]
fn busy_retirement_and_legacy_admission_cannot_interrupt_held_recovery() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let (old, recovery) = fixture.recovery();
    let recovery = Arc::new(recovery);
    let held = recovery.clone();
    let root = fixture.root.clone();
    let lease = fixture.lease.clone();
    AFTER_RECOVERY_PLAN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            assert_eq!(
                held.try_retire().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            assert!(WorkflowObservationStore::open(root.clone()).is_err());
            assert!(SqlCandidate::bind(&root, &lease).is_err());
        }))
    });
    recovery.recover(deadline()).unwrap();
    assert!(old.current_counter(deadline()).is_err());
    recovery.try_retire().unwrap();
    assert!(recovery.recover(deadline()).is_err());
}

#[test]
fn marker_appearing_after_plan_refuses_before_truncation() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let raw = fs::read(fixture.segment("a")).unwrap();
    let marker = fixture.root.join("session-store");
    AFTER_RECOVERY_PLAN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(marker, b"synthetic marker").unwrap()
        }))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
}

#[test]
fn injected_truncate_sync_failure_never_publishes_partial_cache() {
    let fixture = seeded();
    let prefix = fs::read(fixture.segment("a")).unwrap();
    fixture.append("a", b"tail");
    RECOVERY_TRUNCATE_SYNC_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(|| Err(io::Error::other("synthetic sync failure"))))
    });
    let (old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    // The effect can already have occurred: failure is not rollback.
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), prefix);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"5");
    assert!(old.current_counter(deadline()).is_err());
    recovery.try_retire().unwrap();
    let fresh = recovery.reserve_replacement(deadline()).unwrap();
    fresh.recover(deadline()).unwrap();
    assert!(matches!(
        *fresh.state.lock().unwrap(),
        RecoveryState::Recovered(_)
    ));
    assert!(recovery.recover(deadline()).is_err());
}

#[test]
fn child_replacement_after_truncate_never_touches_replacement_or_publishes_cache() {
    let fixture = seeded();
    let prefix = fs::read(fixture.segment("a")).unwrap();
    fixture.append("a", b"tail");
    let dir = fixture.directory();
    let saved = fixture.root.join("held");
    let held = saved.clone();
    AFTER_RECOVERY_TRUNCATE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&dir, held).unwrap();
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("sequence"), b"77").unwrap();
            fs::write(dir.join("a.ndjson"), b"replacement").unwrap();
        }))
    });
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(saved.join("a.ndjson")).unwrap(), prefix);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), b"replacement");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
}

#[test]
fn unsupported_actual_segment_name_refuses_without_other_repairs() {
    let fixture = seeded();
    fixture.append("a", b"tail");
    let raw = fs::read(fixture.segment("a")).unwrap();
    fs::write(fixture.segment("unsupported name"), b"synthetic").unwrap();
    let (_old, recovery) = fixture.recovery();
    assert!(recovery.recover(deadline()).is_err());
    assert_unavailable(&recovery);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
    assert_eq!(
        fs::read(fixture.segment("unsupported name")).unwrap(),
        b"synthetic"
    );
}
