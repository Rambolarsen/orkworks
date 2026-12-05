use super::*;
use std::time::{Duration, Instant};

const NOW: &str = "2026-12-04T12:00:00Z";
const OLD: &str = "2026-12-04T11:00:00Z";

fn observation(session: &str, sequence: u64) -> StoredObservation {
    let kind = ObservationKind::Obstacle;
    let description = "Synthetic obstacle".to_owned();
    let evidence = "Synthetic evidence".to_owned();
    StoredObservation {
        payload_hash: hash_payload(kind, &description, &evidence, Impact::Low, None),
        idempotency_key_hash: hash_key(session, &sequence.to_string()),
        observation: WorkflowObservation {
            id: uuid::Uuid::from_u128(sequence as u128).to_string(),
            sequence,
            session_id: session.to_owned(),
            observed_at: NOW.to_owned(),
            kind,
            fingerprint: format!(
                "v1:{}:{}",
                kind.as_str(),
                normalize_description(&description)
            ),
            description,
            evidence,
            problem_area: None,
            reported_impact: Impact::Low,
            source: ObservationSource::Agent,
            confidence: AGENT_CONFIDENCE,
        },
    }
}

fn tombstone(session: &str, sequence: u64) -> Tombstone {
    let value = observation(session, sequence);
    Tombstone {
        idempotency_key_hash: value.idempotency_key_hash,
        payload_hash: value.payload_hash,
        observation_id: value.observation.id,
        sequence,
        accepted_at: value.observation.observed_at,
    }
}

fn line(value: &StoredObservation) -> String {
    serialize_observation_line(value).unwrap() + "\n"
}

fn tomb_line(value: &Tombstone) -> String {
    serialize_tombstone_line(value).unwrap() + "\n"
}

fn decode(counter: Option<&[u8]>, segments: &[(&str, &str)]) -> std::io::Result<Reconstructed> {
    reconstruct(
        counter,
        segments
            .iter()
            .map(|(name, bytes)| (*name, bytes.as_bytes())),
        parse_time(NOW).unwrap(),
        Instant::now() + Duration::from_secs(2),
    )
}

#[test]
fn writer_bytes_reconstruct_sorted_cache_and_live_retries_without_filling_gaps() {
    let mut v2 = observation("a", 5);
    v2.observation.problem_area = Some("synthetic area".into());
    v2.observation.fingerprint = fingerprint_v2(v2.observation.kind, "synthetic area");
    v2.payload_hash = hash_payload(
        v2.observation.kind,
        &v2.observation.description,
        &v2.observation.evidence,
        v2.observation.reported_impact,
        Some("synthetic area"),
    );
    let first = observation("a", 1);
    let tomb = tombstone("a", 3);
    let raw = line(&v2) + &tomb_line(&tomb) + &line(&first);
    let other = line(&observation("b", 4));
    let state = decode(Some(b"19"), &[("a", &raw), ("b", &other), ("empty", "")]).unwrap();
    assert_eq!(state.counter, 19);
    assert_eq!(
        state.session_cache["a"].observations,
        vec![first.clone(), v2]
    );
    assert_eq!(state.session_cache["a"].tombstones, vec![tomb.clone()]);
    assert_eq!(state.session_cache["b"].observations.len(), 1);
    assert_eq!(state.idempotency.len(), 4);
    let retry = &state.idempotency[&("a".into(), tomb.idempotency_key_hash)];
    assert_eq!(retry.sequence, 3);
    assert_eq!(retry.observation_id, tomb.observation_id);
    assert_eq!(retry.accepted_at, tomb.accepted_at);
    assert_eq!(retry.payload_hash, tomb.payload_hash);
    assert_eq!(decode(Some(b"19"), &[]).unwrap().counter, 19);
}

#[test]
fn refuses_unproved_or_exhausted_counter() {
    for raw in [
        None,
        Some(b"".as_slice()),
        Some(b"0"),
        Some(b"01"),
        Some(b"+1"),
        Some(b"1\n"),
        Some(b"-1"),
        Some(b"18446744073709551615"),
        Some(b"18446744073709551616"),
        Some(b"bad"),
    ] {
        assert!(decode(raw, &[]).is_err(), "{raw:?}");
    }
    assert!(decode(Some(b"1"), &[("a", &line(&observation("a", 2)))]).is_err());
    assert!(decode(Some(b"9"), &[("a", &line(&observation("a", 0)))]).is_err());
}

#[test]
fn rejects_duplicate_identities_slots_segments_and_live_retry_keys() {
    let first = observation("a", 1);
    let one = line(&first);
    let mut same_id = observation("b", 2);
    same_id.observation.id = first.observation.id.clone();
    let mut same_slot = observation("b", 1);
    same_slot.observation.id = uuid::Uuid::from_u128(999).to_string();
    let mut tomb = tombstone("b", 2);
    tomb.observation_id = first.observation.id.clone();
    for second in [line(&same_id), line(&same_slot), tomb_line(&tomb)] {
        assert!(decode(Some(b"9"), &[("a", &one), ("b", &second)]).is_err());
    }
    assert!(decode(Some(b"9"), &[("a", &one), ("a", "")]).is_err());
    let mut reuse = observation("a", 2);
    reuse.idempotency_key_hash = first.idempotency_key_hash.clone();
    assert!(decode(Some(b"9"), &[("a", &(one.clone() + &line(&reuse)))]).is_err());
    let mut expired = first;
    expired.observation.observed_at = OLD.into();
    let state = decode(Some(b"9"), &[("a", &(line(&expired) + &line(&reuse)))]).unwrap();
    assert_eq!(state.idempotency.len(), 1);
    assert_eq!(state.idempotency.values().next().unwrap().sequence, 2);
}

#[test]
fn refuses_ambiguous_or_invalid_records_without_tolerant_repair() {
    let valid = line(&observation("a", 1));
    let mut value: serde_json::Value = serde_json::from_str(&valid).unwrap();
    value.as_object_mut().unwrap().remove("problemArea");
    let legacy = value.to_string() + "\n";
    assert!(decode(Some(b"9"), &[("a", &legacy)]).is_ok());
    for (key, replacement) in [
        ("id", serde_json::json!("not-a-uuid")),
        ("sessionId", serde_json::json!("b")),
        ("observedAt", serde_json::json!("bad")),
        ("confidence", serde_json::json!(0.1)),
        ("fingerprint", serde_json::json!("wrong")),
        ("payloadHash", serde_json::json!("a".repeat(64))),
        ("idempotencyKeyHash", serde_json::json!("A".repeat(64))),
        ("record", serde_json::json!("sql_observation")),
        ("extra", serde_json::json!(true)),
        ("problemArea", serde_json::json!("NONCANONICAL")),
    ] {
        let mut corrupt = value.clone();
        corrupt[key] = replacement;
        assert!(
            decode(Some(b"9"), &[("a", &(corrupt.to_string() + "\n"))]).is_err(),
            "{key}"
        );
    }
    for raw in [
        valid.trim_end().to_owned(),
        valid.clone() + "\n",
        valid.clone() + "{\n",
        valid.replacen('{', "{\"sequence\":1,", 1),
    ] {
        assert!(decode(Some(b"9"), &[("a", &raw)]).is_err());
    }
    assert!(decode(Some(b"9"), &[("../a", "")]).is_err());
}

#[test]
fn refuses_expired_deadline_and_oversized_segment() {
    assert!(reconstruct(
        Some(b"9"),
        [("a", b"".as_slice())],
        parse_time(NOW).unwrap(),
        Instant::now()
    )
    .is_err());
    let raw = " ".repeat(MAX_SEGMENT_BYTES as usize + 1);
    assert!(decode(Some(b"9"), &[("a", &raw)]).is_err());
}

#[test]
fn exact_scaled_resource_bounds_pass_and_one_over_refuses() {
    let raw = line(&observation("a", 1));
    let counter = b"9";
    let limits = Limits {
        segments: 1,
        bytes: raw.len() + counter.len(),
        lines: 1,
        line_bytes: raw.len() - 1,
    };
    let run = |limits| {
        reconstruct_with_limits(
            Some(counter),
            [("a", raw.as_bytes())],
            parse_time(NOW).unwrap(),
            Instant::now() + Duration::from_secs(2),
            limits,
        )
    };
    assert!(run(limits).is_ok());
    for smaller in [
        Limits {
            segments: 0,
            ..limits
        },
        Limits {
            bytes: limits.bytes - 1,
            ..limits
        },
        Limits { lines: 0, ..limits },
        Limits {
            line_bytes: limits.line_bytes - 1,
            ..limits
        },
    ] {
        assert!(run(smaller).is_err());
    }
}

#[test]
fn observation_and_tombstone_limits_are_independent() {
    let mut raw = String::new();
    for i in 1..=MAX_SEGMENT_OBSERVATIONS as u64 {
        // The old records do not occupy live retry slots.
        let mut value = observation("a", i);
        value.observation.observed_at = OLD.into();
        raw += &line(&value);
    }
    assert!(decode(Some(b"10000"), &[("a", &raw)]).is_ok());
    raw += &line(&observation("a", 1001));
    assert!(decode(Some(b"10000"), &[("a", &raw)]).is_err());
    let mut raw = String::new();
    for i in 1..=MAX_TOMBSTONES as u64 {
        raw += &tomb_line(&tombstone("a", i));
    }
    assert!(decode(Some(b"10000"), &[("a", &raw)]).is_ok());
    raw += &tomb_line(&tombstone("a", 2000));
    assert!(decode(Some(b"10000"), &[("a", &raw)]).is_err());
}

#[test]
fn writer_truncated_problem_area_preserves_its_fingerprint_and_payload() {
    let root = tempfile::tempdir().unwrap();
    let store = WorkflowObservationStore::open(root.path().into()).unwrap();
    let candidate = ObservationCandidate {
        kind: ObservationKind::Obstacle,
        description: "Synthetic obstacle".into(),
        evidence: "Synthetic evidence".into(),
        problem_area: Some(format!("{} y", "x".repeat(MAX_PROBLEM_AREA_CHARS - 1))),
        reported_impact: Impact::Low,
        confidence: None,
    };
    let RecordOutcome::Accepted(accepted) = store
        .record_observation(
            "fixture",
            ObservationOrigin::Agent,
            "fixture-key",
            candidate,
        )
        .unwrap()
    else {
        panic!("fresh synthetic candidate was not accepted")
    };
    assert!(accepted.problem_area.as_ref().unwrap().ends_with(' '));
    let dir = root.path().join("workflow-observations");
    let counter = fs::read(dir.join("sequence")).unwrap();
    let raw = fs::read(dir.join("fixture.ndjson")).unwrap();
    let state = reconstruct(
        Some(&counter),
        [("fixture", raw.as_slice())],
        Utc::now(),
        Instant::now() + Duration::from_secs(2),
    )
    .unwrap();
    assert_eq!(
        state.session_cache["fixture"].observations[0].observation,
        accepted
    );
    assert_eq!(fs::read(dir.join("fixture.ndjson")).unwrap(), raw);
}
