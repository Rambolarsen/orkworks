use super::*;
use crate::workspace_runtime::WorkspaceLease;
use std::time::Instant;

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
    Instant::now() + crate::workflow_observations::OPERATION_BOUND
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

fn record(domain: &StartingDomain, session: &str, key: &str) -> Result<RecordOutcome, RecordError> {
    let started = Instant::now();
    let result = domain.record(
        session,
        ObservationOrigin::Agent,
        key,
        candidate(),
        deadline(),
    );
    if matches!(result, Err(RecordError::PersistFailed)) {
        // Shown only when a test fails (cargo captures output otherwise). An
        // elapsed time near the product's 2 s `bounded_deadline` cap points to
        // deadline expiry under load (#3410); a much shorter one points to a
        // different persistence/validation failure.
        eprintln!(
            "record({session:?}, {key:?}) returned PersistFailed after {} ms (production cap: 2000 ms; tests use a larger bound)",
            started.elapsed().as_millis()
        );
    }
    result
}

#[test]
fn bound_records_share_counter_retry_and_validation_without_legacy_admission() {
    let fixture = Fixture::new(Some(b"9"));
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let RecordOutcome::Accepted(first) = record(&domain, "a", "retry").unwrap() else {
        panic!("bound record was not accepted")
    };
    assert_eq!(first.sequence, 10);
    let RecordOutcome::Duplicate {
        observation_id,
        sequence,
        ..
    } = record(&domain, "a", "retry").unwrap()
    else {
        panic!("retry did not return original acceptance")
    };
    assert_eq!(sequence, 10);
    assert_eq!(observation_id, first.id);
    let mut changed = candidate();
    changed.evidence = "different evidence".into();
    assert_eq!(
        domain
            .record("a", ObservationOrigin::Agent, "retry", changed, deadline())
            .unwrap_err(),
        RecordError::IdempotencyConflict
    );
    let mut invalid = candidate();
    invalid.description.clear();
    assert_eq!(
        domain
            .record("a", ObservationOrigin::Agent, "bad", invalid, deadline())
            .unwrap_err(),
        RecordError::EmptyDescription
    );
    assert!(record(&domain, "../invalid", "bad").is_err());
    assert_eq!(domain.current_counter(deadline()).unwrap(), 10);
    assert!(legacy
        .record_observation("a", ObservationOrigin::Agent, "old", candidate())
        .is_err());
    let RecordOutcome::Accepted(second) = record(&domain, "b", "next").unwrap() else {
        panic!("missing next acceptance")
    };
    assert_eq!(second.sequence, 11);
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"11");
    let state = domain.state.lock().unwrap();
    let StartingState::Qualified(inner) = &*state else {
        panic!("domain invalidated")
    };
    assert_eq!(inner.session_cache["a"].observations[0].observation, first);
    assert_eq!(inner.session_cache["b"].observations[0].observation, second);
    let raw = fs::read(fixture.directory().join("a.ndjson")).unwrap();
    assert_eq!(
        raw,
        (serialize_observation_line(&inner.session_cache["a"].observations[0]).unwrap() + "\n")
            .as_bytes()
    );
}

#[test]
fn same_counter_target_change_refuses_duplicate_before_reservation() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    record(&domain, "a", "retry").unwrap();
    let path = fixture.directory().join("a.ndjson");
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"").unwrap();
    assert!(record(&domain, "a", "retry").is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"10");
    assert_eq!(fs::read(&path).unwrap(), b"");
    fs::write(path, original).unwrap();
    assert!(record(&domain, "a", "retry").is_err());
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn bound_write_retains_retry_tombstone_and_rewrites_exact_ordinary_format() {
    let fixture = Fixture::new(Some(b"1000"));
    let now = Utc::now();
    let mut raw = String::new();
    let input = candidate();
    let fingerprint = format!(
        "v1:{}:{}",
        input.kind.as_str(),
        normalize_description(&input.description)
    );
    for sequence in 1..=MAX_SEGMENT_OBSERVATIONS as u64 {
        let key = format!("old-{sequence}");
        let accepted_at = if sequence == 1 {
            now - chrono::Duration::minutes(5)
        } else {
            now - chrono::Duration::hours(1)
        };
        let stored = StoredObservation {
            observation: WorkflowObservation {
                id: uuid::Uuid::from_u128(sequence as u128).to_string(),
                sequence,
                session_id: "a".into(),
                observed_at: accepted_at.to_rfc3339(),
                kind: input.kind,
                description: input.description.clone(),
                evidence: input.evidence.clone(),
                problem_area: None,
                reported_impact: input.reported_impact,
                source: ObservationSource::Agent,
                confidence: AGENT_CONFIDENCE,
                fingerprint: fingerprint.clone(),
            },
            idempotency_key_hash: hash_key("a", &key),
            payload_hash: hash_payload(
                input.kind,
                &input.description,
                &input.evidence,
                input.reported_impact,
                None,
            ),
        };
        raw += &(serialize_observation_line(&stored).unwrap() + "\n");
    }
    let path = fixture.directory().join("a.ndjson");
    fs::write(&path, raw.as_bytes()).unwrap();
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let RecordOutcome::Accepted(row) = record(&domain, "a", "new").unwrap() else {
        panic!("missing acceptance")
    };
    assert_eq!(row.sequence, 1001);
    let RecordOutcome::Duplicate { sequence, .. } = record(&domain, "a", "old-1").unwrap() else {
        panic!("tombstone retry lost")
    };
    assert_eq!(sequence, 1);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 1001);
    let state = domain.state.lock().unwrap();
    let StartingState::Qualified(inner) = &*state else {
        panic!("domain invalidated")
    };
    let cache = &inner.session_cache["a"];
    assert_eq!(cache.observations.len(), MAX_SEGMENT_OBSERVATIONS);
    assert_eq!(cache.observations[0].observation.sequence, 2);
    assert_eq!(cache.tombstones.len(), 1);
    assert_eq!(cache.tombstones[0].sequence, 1);
    let expected: String = cache
        .tombstones
        .iter()
        .map(|t| serialize_tombstone_line(t).unwrap() + "\n")
        .chain(
            cache
                .observations
                .iter()
                .map(|o| serialize_observation_line(o).unwrap() + "\n"),
        )
        .collect();
    assert_eq!(fs::read(path).unwrap(), expected.as_bytes());
}

#[test]
fn failure_after_counter_reservation_preserves_gap_and_poisons_owner() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let dir = fixture.directory();
    let original = dir.with_extension("held");
    let held = original.clone();
    let replacement = dir.clone();
    AFTER_RECORD_COUNTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, &held).unwrap();
            fs::create_dir(&replacement).unwrap();
            fs::write(replacement.join("sequence"), b"77").unwrap();
        }))
    });
    assert!(record(&domain, "a", "first").is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"77");
    assert_eq!(fs::read(original.join("sequence")).unwrap(), b"10");
    assert!(!original.join("a.ndjson").exists());
    assert!(!dir.join("a.ndjson").exists());
    fs::remove_dir_all(&dir).unwrap();
    fs::rename(original, dir).unwrap();
    assert!(record(&domain, "a", "first").is_err());
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn failure_after_segment_effect_never_returns_acceptance_or_reuses_authority() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let counter = fixture.counter();
    AFTER_RECORD_SEGMENT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::write(counter, b"11").unwrap();
        }))
    });
    assert!(record(&domain, "a", "key").is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"11");
    let raw = fs::read(fixture.directory().join("a.ndjson")).unwrap();
    assert!(!raw.is_empty());
    fs::write(fixture.counter(), b"10").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
    assert!(record(&domain, "a", "key").is_err());
    assert_eq!(fs::read(fixture.directory().join("a.ndjson")).unwrap(), raw);
}

#[test]
fn target_replaced_after_preparation_refuses_effect_without_overwriting() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    record(&domain, "a", "first").unwrap();
    let target = fixture.directory().join("a.ndjson");
    let held = target.with_extension("held");
    let original = held.clone();
    let replacement = target.clone();
    AFTER_RECORD_COUNTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            fs::rename(&replacement, &original).unwrap();
            fs::write(replacement, b"replacement\n").unwrap();
        }))
    });
    assert!(record(&domain, "a", "second").is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"11");
    assert_eq!(fs::read(target).unwrap(), b"replacement\n");
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn concurrent_bound_writes_issue_unique_slots_in_one_cache() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = Arc::new(fixture.reserve());
    domain.establish(deadline()).unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let handles: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|session| {
            let domain = domain.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let RecordOutcome::Accepted(row) = record(&domain, session, "unique").unwrap()
                else {
                    panic!("missing acceptance")
                };
                row.sequence
            })
        })
        .collect();
    barrier.wait();
    let mut slots: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    slots.sort();
    assert_eq!(slots, vec![10, 11]);
    assert_eq!(domain.current_counter(deadline()).unwrap(), 11);
}

#[test]
fn changed_counter_after_reservation_stops_before_segment_effect() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let counter = fixture.counter();
    AFTER_RECORD_COUNTER.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || fs::write(counter, b"11").unwrap()));
    });
    assert!(record(&domain, "a", "key").is_err());
    assert!(!fixture.directory().join("a.ndjson").exists());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"11");
    fs::write(fixture.counter(), b"10").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn missing_previously_empty_segment_invalidates_without_reservation() {
    let fixture = Fixture::new(Some(b"9"));
    let target = fixture.directory().join("a.ndjson");
    fs::write(&target, b"").unwrap();
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    fs::remove_file(&target).unwrap();
    assert!(record(&domain, "a", "key").is_err());
    assert_eq!(fs::read(fixture.counter()).unwrap(), b"9");
    fs::write(&target, b"").unwrap();
    assert!(domain.current_counter(deadline()).is_err());
}

#[test]
fn rate_limit_and_same_key_retry_do_not_reserve_another_slot() {
    let fixture = Fixture::new(None);
    let legacy = WorkflowObservationStore::open(fixture.root.clone()).unwrap();
    let now = Utc::now();
    legacy.test_set_clock(now);
    for i in 0..MAX_ACCEPTED_PER_SESSION_MINUTE {
        assert!(matches!(
            legacy.record_observation(
                "a",
                ObservationOrigin::Agent,
                &format!("key-{i}"),
                candidate()
            ),
            Ok(RecordOutcome::Accepted(_))
        ));
    }
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    {
        let mut state = domain.state.lock().unwrap();
        let StartingState::Qualified(inner) = &mut *state else {
            panic!("domain not qualified")
        };
        inner.clock_override = Some(now);
    }
    assert_eq!(
        record(&domain, "a", "extra").unwrap_err(),
        RecordError::RateLimited
    );
    assert!(matches!(
        record(&domain, "a", "key-0"),
        Ok(RecordOutcome::Duplicate { sequence: 1, .. })
    ));
    assert_eq!(
        domain.current_counter(deadline()).unwrap(),
        MAX_ACCEPTED_PER_SESSION_MINUTE as u64
    );
}

#[test]
fn unsupported_filename_length_does_not_invalidate_qualified_domain() {
    let fixture = Fixture::new(Some(b"9"));
    let domain = fixture.reserve();
    domain.establish(deadline()).unwrap();
    let unsupported = "a".repeat(256);
    assert!(record(&domain, &unsupported, "key").is_err());
    assert_eq!(domain.current_counter(deadline()).unwrap(), 9);
    assert!(matches!(
        record(&domain, "a", "key"),
        Ok(RecordOutcome::Accepted(_))
    ));
}
