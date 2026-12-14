use super::*;
use ordinary_io::DELETION_SYNC_HOOK;
use std::sync::atomic::AtomicBool;

struct MaintenanceFixture {
    _outer: tempfile::TempDir,
    root: PathBuf,
    lease: Arc<WorkspaceLease>,
}

impl MaintenanceFixture {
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
    fn segment(&self, id: &str) -> PathBuf {
        self.directory().join(format!("{id}.ndjson"))
    }
    fn reserve(&self) -> StartingDomain {
        let domain = StartingDomain::reserve(&self.root, self.lease.clone()).unwrap();
        domain.establish(deadline()).unwrap();
        domain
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

fn record(domain: &StartingDomain, session: &str, key: &str) -> Result<RecordOutcome, RecordError> {
    domain.record(
        session,
        ObservationOrigin::Peon,
        key,
        candidate(),
        deadline(),
    )
}

fn seeded() -> (MaintenanceFixture, Vec<WorkflowObservation>, DateTime<Utc>) {
    let fixture = MaintenanceFixture::new();
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let now = Utc::now();
    let mut rows = Vec::new();
    for i in 0..5 {
        legacy.test_set_clock(now - chrono::Duration::seconds(30 - i));
        let RecordOutcome::Accepted(row) = legacy
            .record_observation(
                "a",
                ObservationOrigin::Peon,
                &format!("key-{i}"),
                candidate(),
            )
            .unwrap()
        else {
            panic!("fixture not accepted")
        };
        rows.push(row);
    }
    legacy.test_set_clock(now);
    legacy
        .record_observation("b", ObservationOrigin::Agent, "other", candidate())
        .unwrap();
    drop(legacy);
    (fixture, rows, now)
}

#[test]
fn bound_trim_matches_ordinary_bytes_protected_rows_and_tombstone_retry() {
    let (fixture, rows, now) = seeded();
    let parity = MaintenanceFixture::new();
    fs::create_dir(parity.directory()).unwrap();
    for name in ["sequence", "a.ndjson", "b.ndjson"] {
        fs::copy(
            fixture.directory().join(name),
            parity.directory().join(name),
        )
        .unwrap();
    }
    let legacy = WorkflowObservationStore::open(parity.root.clone()).unwrap();
    let domain = fixture.reserve();
    let protected = HashSet::from([rows[2].id.clone()]);
    let plans = domain.plan_redundant_trims(&protected, deadline()).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].session_id, "a");
    assert_eq!(
        plans[0].drop_ids,
        vec![rows[1].id.clone(), rows[3].id.clone()]
    );
    let untouched = fs::read(fixture.segment("b")).unwrap();
    let expected = legacy
        .apply_trim_session("a", &plans[0].drop_ids, &protected, now)
        .unwrap();
    let removed = domain
        .apply_trim_session("a", &plans[0].drop_ids, &protected, now, deadline())
        .unwrap();
    assert_eq!(removed, expected);
    assert_eq!(removed, vec![rows[1].id.clone(), rows[3].id.clone()]);
    assert_eq!(
        fs::read(fixture.segment("a")).unwrap(),
        fs::read(parity.segment("a")).unwrap()
    );
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), untouched);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
    assert!(matches!(
        record(&domain, "a", "key-1"),
        Ok(RecordOutcome::Duplicate { sequence: 2, .. })
    ));
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
    let state = domain.state.lock().unwrap();
    let StartingState::Qualified(inner) = &*state else {
        panic!("domain poisoned")
    };
    let selected = window::select(inner, 0).unwrap();
    assert!(!selected.all_slots_retained);
}

#[test]
fn stale_trim_plan_recomputes_current_protection_and_first_latest() {
    let (fixture, rows, now) = seeded();
    let domain = fixture.reserve();
    let mut plans = domain
        .plan_redundant_trims(&HashSet::new(), deadline())
        .unwrap();
    let mut drop_ids = plans.remove(0).drop_ids;
    drop_ids.extend([rows[0].id.clone(), rows[4].id.clone(), "unknown".into()]);
    let protected = HashSet::from([rows[2].id.clone()]);
    let removed = domain
        .apply_trim_session("a", &drop_ids, &protected, now, deadline())
        .unwrap();
    assert_eq!(removed, vec![rows[1].id.clone(), rows[3].id.clone()]);
    let bytes = fs::read(fixture.segment("a")).unwrap();
    assert!(domain
        .apply_trim_session("a", &drop_ids, &protected, now, deadline())
        .unwrap()
        .is_empty());
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), bytes);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
}

#[test]
fn bound_delete_revokes_forgets_and_never_advances_counter() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let revoked = Arc::new(AtomicBool::new(true));
    let other_permit = Arc::new(AtomicBool::new(true));
    {
        let mut state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &mut *state else {
            panic!("domain not qualified")
        };
        inner
            .permits
            .insert(("a".into(), "capture".into()), Arc::downgrade(&revoked));
        inner.permits.insert(
            ("b".into(), "capture".into()),
            Arc::downgrade(&other_permit),
        );
        inner.diagnostics.insert(
            "a".into(),
            vec![ObservationDiagnostic {
                code: "fixture".into(),
                message: "synthetic".into(),
                session_id: Some("a".into()),
            }],
        );
    }
    let other = fs::read(fixture.segment("b")).unwrap();
    domain.delete_session_observations("a", deadline()).unwrap();
    assert!(!revoked.load(Ordering::SeqCst));
    assert!(other_permit.load(Ordering::SeqCst));
    assert!(!fixture.segment("a").exists());
    assert_eq!(fs::read(fixture.segment("b")).unwrap(), other);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
    {
        let state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &*state else {
            panic!("domain not qualified")
        };
        assert!(!inner.session_cache.contains_key("a"));
        assert!(!inner.diagnostics.contains_key("a"));
        assert!(!inner.idempotency.keys().any(|(id, _)| id == "a"));
        assert!(!inner.permits.keys().any(|(id, _)| id == "a"));
        assert!(!window::select(inner, 0).unwrap().all_slots_retained);
    }
    // Deleting an already absent session still settles, and retry starts a new slot.
    domain.delete_session_observations("a", deadline()).unwrap();
    assert!(
        matches!(record(&domain,"a","key-0"),Ok(RecordOutcome::Accepted(row)) if row.sequence==7)
    );
}

#[test]
fn unknown_and_empty_segments_are_distinct_and_noops_do_not_advance() {
    let (fixture, _, now) = seeded();
    fs::write(fixture.segment("empty"), b"").unwrap();
    let domain = fixture.reserve();
    assert!(domain
        .apply_trim_session("unknown", &[], &HashSet::new(), now, deadline())
        .unwrap()
        .is_empty());
    assert!(domain
        .apply_trim_session("empty", &[], &HashSet::new(), now, deadline())
        .unwrap()
        .is_empty());
    assert!(fixture.segment("empty").exists());
    domain
        .delete_session_observations("empty", deadline())
        .unwrap();
    domain
        .delete_session_observations("unknown", deadline())
        .unwrap();
    assert!(!fixture.segment("empty").exists());
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
}

#[test]
fn missing_previously_empty_segment_refuses_even_trim_noop() {
    let (fixture, _, now) = seeded();
    fs::write(fixture.segment("empty"), b"").unwrap();
    let domain = fixture.reserve();
    fs::remove_file(fixture.segment("empty")).unwrap();
    assert!(domain
        .apply_trim_session("empty", &[], &HashSet::new(), now, deadline())
        .is_err());
    fs::write(fixture.segment("empty"), b"").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
}

#[test]
fn changed_target_refuses_deletion_without_mutation_or_rehabilitation() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let path = fixture.segment("a");
    let raw = fs::read(&path).unwrap();
    fs::write(&path, b"").unwrap();
    assert!(domain.delete_session_observations("a", deadline()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"");
    fs::write(path, raw).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn valid_impossible_filename_delete_keeps_legacy_noop_and_revocation() {
    let (fixture, _, now) = seeded();
    let domain = fixture.reserve();
    let id = "a".repeat(256);
    let permit = Arc::new(AtomicBool::new(true));
    {
        let mut state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &mut *state else {
            panic!("not qualified")
        };
        inner
            .permits
            .insert((id.clone(), "capture".into()), Arc::downgrade(&permit));
        inner.diagnostics.insert(id.clone(), Vec::new());
    }
    assert!(domain
        .apply_trim_session(&id, &[], &HashSet::new(), now, deadline())
        .unwrap()
        .is_empty());
    domain.delete_session_observations(&id, deadline()).unwrap();
    assert!(!permit.load(Ordering::SeqCst));
    assert!(domain
        .delete_session_observations("../invalid", deadline())
        .is_err());
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
    let state = domain.state.lock().unwrap();
    let StartingState::Qualified(inner) = &*state else {
        panic!("not qualified")
    };
    assert!(!inner.diagnostics.contains_key(&id));
}

#[test]
fn target_replaced_after_trim_preparation_refuses_without_overwriting() {
    let (fixture, rows, now) = seeded();
    let domain = fixture.reserve();
    let path = fixture.segment("a");
    let saved = fixture.root.join("original-segment");
    let replacement = path.clone();
    AFTER_MAINTENANCE_PREPARE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, saved).unwrap();
            fs::write(replacement, b"replacement\n").unwrap();
        }))
    });
    assert!(domain
        .apply_trim_session("a", &[rows[1].id.clone()], &HashSet::new(), now, deadline())
        .is_err());
    assert_eq!(fs::read(path).unwrap(), b"replacement\n");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn replacement_directory_before_deletion_is_never_touched() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let dir = fixture.directory();
    let held = fixture.root.join("held");
    let replacement = dir.clone();
    let saved = held.clone();
    let raw = fs::read(fixture.segment("a")).unwrap();
    AFTER_MAINTENANCE_PREPARE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, saved).unwrap();
            fs::create_dir(&replacement).unwrap();
            fs::write(replacement.join("sequence"), b"77").unwrap();
            fs::write(replacement.join("a.ndjson"), b"new").unwrap();
        }))
    });
    assert!(domain.delete_session_observations("a", deadline()).is_err());
    assert_eq!(fs::read(held.join("a.ndjson")).unwrap(), raw);
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), b"new");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn counter_change_after_trim_effect_refuses_output_and_poison_is_permanent() {
    let (fixture, rows, now) = seeded();
    let domain = fixture.reserve();
    let counter = fixture.counter();
    let original = fs::read(fixture.segment("a")).unwrap();
    AFTER_MAINTENANCE_EFFECT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || fs::write(counter, b"7").unwrap()))
    });
    assert!(domain
        .apply_trim_session("a", &[rows[1].id.clone()], &HashSet::new(), now, deadline())
        .is_err());
    let settled = fs::read(fixture.segment("a")).unwrap();
    assert_ne!(settled, original);
    fs::write(fixture.counter(), b"6").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), settled);
}

#[test]
fn counter_change_before_delete_leaves_original_segment() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let raw = fs::read(fixture.segment("a")).unwrap();
    let counter = fixture.counter();
    AFTER_MAINTENANCE_PREPARE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || fs::write(counter, b"7").unwrap()))
    });
    assert!(domain.delete_session_observations("a", deadline()).is_err());
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn both_original_syncs_are_attempted_on_uncertain_unlink_settlement() {
    for fail_root in [false, true] {
        let (fixture, _, _) = seeded();
        let domain = fixture.reserve();
        let permit = Arc::new(AtomicBool::new(true));
        {
            let mut state = domain.state.lock().unwrap();
            let StartingState::Qualified(inner) = &mut *state else {
                panic!("not qualified")
            };
            inner
                .permits
                .insert(("a".into(), "held".into()), Arc::downgrade(&permit));
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = calls.clone();
        DELETION_SYNC_HOOK.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |_, root| {
                observed.lock().unwrap().push(root);
                if root == fail_root {
                    Err(io::Error::other("synthetic sync error"))
                } else {
                    Ok(())
                }
            }))
        });
        assert!(domain.delete_session_observations("a", deadline()).is_err());
        DELETION_SYNC_HOOK.with(|hook| *hook.borrow_mut() = None);
        assert_eq!(*calls.lock().unwrap(), vec![false, true]);
        assert!(!permit.load(Ordering::SeqCst));
        assert!(!fixture.segment("a").exists());
        assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
        assert!(domain.current_counter(deadline()).is_err());
        assert!(domain.delete_session_observations("a", deadline()).is_err());
    }
}

#[test]
fn busy_retirement_during_held_maintenance_preserves_domain_until_settlement() {
    let (fixture, _, _) = seeded();
    let domain = Arc::new(fixture.reserve());
    let held = domain.clone();
    AFTER_MAINTENANCE_PREPARE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            assert_eq!(
                held.try_retire().unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }))
    });
    domain.delete_session_observations("a", deadline()).unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
    domain.try_retire().unwrap();
    assert!(domain.delete_session_observations("b", deadline()).is_err());
    assert!(fixture.segment("b").exists());
}

#[test]
fn qualified_zero_supports_empty_maintenance_and_first_issuance() {
    let fixture = MaintenanceFixture::new();
    let domain =
        StartingDomain::create_new(&fixture.root, fixture.lease.clone(), deadline()).unwrap();
    assert!(domain
        .plan_redundant_trims(&HashSet::new(), deadline())
        .unwrap()
        .is_empty());
    assert!(domain
        .apply_trim_session("a", &[], &HashSet::new(), Utc::now(), deadline())
        .unwrap()
        .is_empty());
    domain.delete_session_observations("a", deadline()).unwrap();
    assert_eq!(domain.current_counter(deadline()).unwrap(), 0);
    assert!(
        matches!(record(&domain,"a","new"), Ok(RecordOutcome::Accepted(row)) if row.sequence == 1)
    );
}

#[test]
fn recreated_leaf_after_deletion_refuses_success_without_touching_replacement() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let path = fixture.segment("a");
    let replacement = path.clone();
    AFTER_MAINTENANCE_EFFECT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(replacement, b"new leaf\n").unwrap()
        }))
    });
    assert!(domain.delete_session_observations("a", deadline()).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"new leaf\n");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
    fs::remove_file(path).unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn root_replacement_during_delete_sync_settles_only_original_directories() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    use std::os::unix::fs::MetadataExt;
    let root_meta = fs::metadata(&fixture.root).unwrap();
    let dir_meta = fs::metadata(fixture.directory()).unwrap();
    let expected_root = (root_meta.dev(), root_meta.ino());
    let expected_dir = (dir_meta.dev(), dir_meta.ino());
    let root = fixture.root.clone();
    let held = fixture.root.with_extension("held");
    let saved = held.clone();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    DELETION_SYNC_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |file, is_root| {
            let metadata = file.metadata().unwrap();
            assert_eq!(
                (metadata.dev(), metadata.ino()),
                if is_root { expected_root } else { expected_dir }
            );
            observed.lock().unwrap().push(is_root);
            if !is_root {
                fs::rename(&root, &saved).unwrap();
                fs::create_dir(&root).unwrap();
                let replacement = root.join("workflow-observations");
                fs::create_dir(&replacement).unwrap();
                fs::write(replacement.join("sequence"), b"77").unwrap();
                fs::write(replacement.join("a.ndjson"), b"untouched").unwrap();
            }
            Ok(())
        }));
    });
    assert!(domain.delete_session_observations("a", deadline()).is_err());
    DELETION_SYNC_HOOK.with(|hook| *hook.borrow_mut() = None);
    assert_eq!(*calls.lock().unwrap(), vec![false, true]);
    assert!(!held.join("workflow-observations/a.ndjson").exists());
    assert_eq!(
        fs::read(held.join("workflow-observations/sequence")).unwrap(),
        b"6"
    );
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), b"untouched");
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn concurrent_trim_and_record_share_one_counter_and_retained_cache() {
    let (fixture, rows, now) = seeded();
    let domain = Arc::new(fixture.reserve());
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let writer = {
        let domain = domain.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            record(&domain, "a", "concurrent")
        })
    };
    let trim = {
        let domain = domain.clone();
        let barrier = barrier.clone();
        let id = rows[1].id.clone();
        std::thread::spawn(move || {
            barrier.wait();
            domain.apply_trim_session("a", &[id], &HashSet::new(), now, deadline())
        })
    };
    barrier.wait();
    let RecordOutcome::Accepted(row) = writer.join().unwrap().unwrap() else {
        panic!("record missing")
    };
    assert_eq!(row.sequence, 7);
    assert_eq!(trim.join().unwrap().unwrap(), vec![rows[1].id.clone()]);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 7);
    assert!(matches!(
        record(&domain, "a", "key-1"),
        Ok(RecordOutcome::Duplicate { sequence: 2, .. })
    ));
}

#[test]
fn expired_plan_refuses_before_planning_without_file_effects() {
    let (fixture, _, _) = seeded();
    let domain = fixture.reserve();
    let raw = fs::read(fixture.segment("a")).unwrap();
    assert!(domain
        .plan_redundant_trims(&HashSet::new(), Instant::now())
        .is_err());
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"6");
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn oversized_trim_intent_is_nonpoisoning_input_refusal() {
    let (fixture, _, now) = seeded();
    let domain = fixture.reserve();
    let raw = fs::read(fixture.segment("a")).unwrap();
    let ids = vec!["invalid synthetic plan".to_owned(); MAX_SEGMENT_OBSERVATIONS + 1];
    assert_eq!(
        domain
            .apply_trim_session("a", &ids, &HashSet::new(), now, deadline())
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(fs::read(fixture.segment("a")).unwrap(), raw);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 6);
}
