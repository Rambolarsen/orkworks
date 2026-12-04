use super::{window::*, *};

fn fixture(high: u64) -> StoreInner {
    StoreInner {
        permits: HashMap::new(),
        capture_gate: None,
        last_issued_sequence: high,
        degraded: false,
        idempotency: HashMap::new(),
        diagnostics: HashMap::new(),
        session_cache: HashMap::new(),
        clock_override: None,
    }
}

fn id(seed: u64) -> String {
    uuid::Uuid::from_u128(u128::from(seed)).to_string()
}

fn row(sequence: u64, seed: u64, session: &str) -> StoredObservation {
    StoredObservation {
        observation: WorkflowObservation {
            id: id(seed),
            sequence,
            session_id: session.into(),
            observed_at: "2026-01-01T00:00:00Z".into(),
            kind: ObservationKind::Obstacle,
            description: "synthetic description".into(),
            evidence: "synthetic evidence".into(),
            problem_area: None,
            reported_impact: Impact::Medium,
            source: ObservationSource::Peon,
            confidence: 0.8,
            fingerprint: "synthetic fingerprint".into(),
        },
        idempotency_key_hash: String::new(),
        payload_hash: String::new(),
    }
}

fn add(inner: &mut StoreInner, sequence: u64, seed: u64, session: &str) {
    inner
        .session_cache
        .entry(session.into())
        .or_default()
        .observations
        .push(row(sequence, seed, session));
}

fn tombstone(inner: &mut StoreInner, sequence: u64, seed: u64) {
    inner
        .session_cache
        .entry("tombstones".into())
        .or_default()
        .tombstones
        .push(Tombstone {
            idempotency_key_hash: String::new(),
            payload_hash: String::new(),
            observation_id: id(seed),
            sequence,
            accepted_at: "2026-01-01T00:00:00Z".into(),
        });
}

#[test]
fn owner_window_is_fixed_and_does_not_close_early() {
    let watermark = 10;
    for consumed in [0, 1, 255, 256, 257] {
        let high = watermark + consumed;
        let mut inner = fixture(high);
        for sequence in (1..=high).rev() {
            add(
                &mut inner,
                sequence,
                sequence,
                if sequence % 2 == 0 { "a" } else { "b" },
            );
        }
        let selected = select(&inner, watermark).unwrap();
        let end = high.min(watermark + 256);
        assert_eq!(selected.high, high);
        assert_eq!(selected.end, end);
        assert_eq!(selected.closed, consumed >= 256);
        assert_eq!(selected.all_slots_retained, consumed >= 256);
        assert_eq!(
            selected
                .candidates
                .iter()
                .map(|row| row.sequence)
                .collect::<Vec<_>>(),
            ((watermark + 1)..=end).collect::<Vec<_>>()
        );
    }
}

#[test]
fn owner_window_handles_checked_u64_boundary_and_regression() {
    let high = u64::MAX;
    let watermark = high - 256;
    let mut inner = fixture(high);
    add(&mut inner, watermark + 1, 1, "a");
    add(&mut inner, high, 2, "b");
    let selected = select(&inner, watermark).unwrap();
    assert!(selected.closed);
    assert!(!selected.all_slots_retained);
    assert_eq!(selected.candidates[1].sequence, high);
    assert_eq!(
        select(&inner, watermark + 1).err(),
        Some(WindowError::Counter)
    );
    assert_eq!(select(&fixture(9), 10).err(), Some(WindowError::Counter));
}

#[test]
fn gaps_and_tombstones_never_count_as_retained_accepted_slots() {
    let mut inner = fixture(257);
    for sequence in 2..=257 {
        if !matches!(sequence, 5 | 7) {
            add(&mut inner, sequence, sequence, "a");
        }
    }
    tombstone(&mut inner, 5, 5);
    let selected = select(&inner, 1).unwrap();
    assert!(selected.closed);
    assert!(!selected.all_slots_retained);
    assert_eq!(selected.candidates.len(), 254);
    assert!(selected
        .candidates
        .iter()
        .all(|row| !matches!(row.sequence, 5 | 7)));
    assert_eq!(selected.candidates[0].id, uuid::Uuid::from_u128(2));
    assert_eq!(selected.candidates[0].session_id, "a");
    assert_eq!(selected.candidates[0].fingerprint, "synthetic fingerprint");
    assert_eq!(selected.candidates[0].confidence, 0.8);
}

#[test]
fn conflicting_slots_and_identities_are_unavailable_even_outside_window() {
    let mut inner = fixture(500);
    add(&mut inner, 12, 1, "a");
    add(&mut inner, 12, 2, "b");
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
    inner.session_cache.clear();
    add(&mut inner, 12, 1, "a");
    add(&mut inner, 13, 1, "b");
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
    inner.session_cache.clear();
    add(&mut inner, 12, 1, "a");
    add(&mut inner, 1, 1, "b");
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
    inner.session_cache.clear();
    add(&mut inner, 12, 1, "a");
    tombstone(&mut inner, 12, 2);
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
    inner.session_cache.remove("tombstones");
    tombstone(&mut inner, 500, 1);
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
}

#[test]
fn invalid_counter_state_and_malformed_rows_are_unavailable() {
    let mut inner = fixture(10);
    inner.degraded = true;
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Counter));
    inner.degraded = false;
    add(&mut inner, 11, 1, "a");
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Ambiguous));
    inner.session_cache.clear();
    add(&mut inner, 0, 1, "a");
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Ambiguous));
    inner.session_cache.clear();
    let mut malformed = row(1, 1, "a");
    malformed.observation.id.clear();
    inner
        .session_cache
        .entry("a".into())
        .or_default()
        .observations
        .push(malformed);
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Ambiguous));
}

#[test]
fn bounded_traversal_accounts_for_tombstones_and_sparse_hash_capacity() {
    let mut inner = fixture(MAX_WORKSPACE_OBSERVATIONS as u64 + 1);
    for sequence in 1..=MAX_WORKSPACE_OBSERVATIONS as u64 {
        add(&mut inner, sequence, sequence, "a");
    }
    assert!(select(&inner, 0).unwrap().all_slots_retained);
    tombstone(&mut inner, MAX_WORKSPACE_OBSERVATIONS as u64 + 1, 20000);
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Budget));
    inner.session_cache.clear();
    inner.session_cache.reserve(MAX_WORKSPACE_OBSERVATIONS + 1);
    assert_eq!(select(&inner, 0).err(), Some(WindowError::Budget));
}

#[test]
fn alternate_uuid_case_cannot_hide_identity_collision() {
    let mut inner = fixture(500);
    add(&mut inner, 12, 0xabcdef, "a");
    let mut outside = row(500, 0xabcdef, "b");
    outside.observation.id.make_ascii_uppercase();
    inner
        .session_cache
        .entry("b".into())
        .or_default()
        .observations
        .push(outside);
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
}

#[test]
fn oversized_id_outside_window_refuses_selection() {
    let mut inner = fixture(500);
    add(&mut inner, 12, 1, "a");
    let mut outside = row(500, 2, "b");
    outside.observation.id = "x".repeat(37);
    inner
        .session_cache
        .entry("b".into())
        .or_default()
        .observations
        .push(outside);
    assert_eq!(select(&inner, 10).err(), Some(WindowError::Ambiguous));
}
