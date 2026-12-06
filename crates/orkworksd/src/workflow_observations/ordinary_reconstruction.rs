//! Strict, bounded reconstruction from a complete ordinary JSON byte inventory.
//!
//! This staged prerequisite performs no file I/O, repair, admission or cache
//! publication. Success is only a coherent candidate state, not proof of
//! physical continuity. The caller must establish inventory completeness and
//! keep the original owner/lease and inner synchronization throughout adoption.
use super::*;
use serde::de::{MapAccess, Visitor};
use serde_json::{Map, Value};
use std::{
    fmt, io,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Copy)]
struct Limits {
    segments: usize,
    bytes: usize,
    lines: usize,
    line_bytes: usize,
}

const LIMITS: Limits = Limits {
    segments: 4096,
    bytes: 64 * 1024 * 1024,
    lines: 65536,
    line_bytes: 64 * 1024,
};

pub(super) struct Reconstructed {
    pub(super) counter: u64,
    pub(super) session_cache: HashMap<String, SessionCache>,
    pub(super) idempotency: HashMap<(String, String), IdempotencyEntry>,
}

fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "uncertain ordinary observation state",
    )
}

fn check(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "ordinary observation reconstruction deadline",
        ));
    }
    Ok(())
}

fn add(total: &mut usize, count: usize, limit: usize) -> io::Result<()> {
    *total = total
        .checked_add(count)
        .filter(|n| *n <= limit)
        .ok_or_else(refused)?;
    Ok(())
}

fn parse_counter(raw: Option<&[u8]>) -> io::Result<u64> {
    let raw = raw.filter(|bytes| bytes.len() <= 64).ok_or_else(refused)?;
    let value = std::str::from_utf8(raw)
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|n| *n != 0 && *n != u64::MAX)
        .ok_or_else(refused)?;
    // Only a separate exclusive-initialization proof can establish zero.
    // Never synthesize a usable counter from retained rows.
    if value.to_string().as_bytes() != raw {
        return Err(refused());
    }
    Ok(value)
}

/// Deserialize the original object without allowing duplicate fields to be
/// silently collapsed by serde_json::Value, including duplicate record tags.
struct UniqueObject(Map<String, Value>);

impl<'de> Deserialize<'de> for UniqueObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor;
        impl<'de> Visitor<'de> for ObjectVisitor {
            type Value = UniqueObject;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an ordinary record with unique fields")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut map = Map::new();
                while let Some((key, value)) = access.next_entry::<String, Value>()? {
                    if map.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate ordinary record field"));
                    }
                }
                Ok(UniqueObject(map))
            }
        }
        deserializer.deserialize_map(ObjectVisitor)
    }
}

fn decode_record(raw: &[u8]) -> io::Result<ParsedLine> {
    let UniqueObject(mut map) = serde_json::from_slice(raw).map_err(|_| refused())?;
    let tag = map.remove("record").ok_or_else(refused)?;
    let fields: &[&str] = match tag.as_str() {
        Some("observation") => &[
            "id",
            "sequence",
            "sessionId",
            "observedAt",
            "kind",
            "description",
            "evidence",
            "problemArea",
            "reportedImpact",
            "source",
            "confidence",
            "fingerprint",
            "idempotencyKeyHash",
            "payloadHash",
        ],
        Some("tombstone") => &[
            "idempotencyKeyHash",
            "payloadHash",
            "observationId",
            "sequence",
            "acceptedAt",
        ],
        _ => return Err(refused()),
    };
    if map.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err(refused());
    }
    // Use the existing ordinary types (including legacy absent problemArea).
    let value = Value::Object(map);
    if tag.as_str() == Some("observation") {
        serde_json::from_value(value)
            .map(ParsedLine::Observation)
            .map_err(|_| refused())
    } else {
        serde_json::from_value(value)
            .map(ParsedLine::Tombstone)
            .map_err(|_| refused())
    }
}

fn digest_shape(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn valid_session(session: &str) -> bool {
    !session.is_empty()
        && session.len() <= 256
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

fn validate_observation(session: &str, stored: &StoredObservation) -> io::Result<()> {
    let v = &stored.observation;
    if v.session_id != session {
        return Err(refused());
    }
    let origin = match v.source {
        ObservationSource::Agent => ObservationOrigin::Agent,
        ObservationSource::Peon => ObservationOrigin::Peon,
    };
    let candidate = ObservationCandidate {
        kind: v.kind,
        description: v.description.clone(),
        evidence: v.evidence.clone(),
        problem_area: v.problem_area.clone(),
        reported_impact: v.reported_impact,
        confidence: Some(v.confidence),
    };
    let (source, confidence) = validate_candidate(origin, &candidate).map_err(|_| refused())?;
    if source != v.source || confidence != v.confidence {
        return Err(refused());
    }
    let fingerprint = match v.problem_area.as_deref() {
        Some(area) => {
            // The writer normalizes *before* truncating. At the exact
            // character limit it can retain a trailing ASCII space, which
            // normalizing the retained area alone would erase. A synthetic
            // suffix proves that precise representation can be writer output.
            // Do not normalize the stored value or recompute its identity
            // from the synthetic candidate. Other non-provable forms refuse.
            let canonical = canonicalize_problem_area(area).map_err(|_| refused())?;
            let provable_truncation = area.chars().count() == MAX_PROBLEM_AREA_CHARS
                && area.ends_with(' ')
                && canonicalize_problem_area(&format!("{area}x")).is_ok_and(|v| v == area);
            if canonical != area && !provable_truncation {
                return Err(refused());
            }
            fingerprint_v2(v.kind, area)
        }
        None => format!(
            "v1:{}:{}",
            v.kind.as_str(),
            normalize_description(&v.description)
        ),
    };
    if fingerprint != v.fingerprint
        || hash_payload(
            v.kind,
            &v.description,
            &v.evidence,
            v.reported_impact,
            v.problem_area.as_deref(),
        ) != stored.payload_hash
    {
        return Err(refused());
    }
    Ok(())
}

/// Shared identity and retry projection for observations and tombstones.
/// Expired duplicate keys are legitimate; conflicting live keys are not.
struct RetainedIdentity<'a> {
    id: &'a str,
    sequence: u64,
    accepted_at: &'a str,
    key: &'a str,
    payload: &'a str,
}

struct Reconstruction {
    state: Reconstructed,
    ids: HashSet<Uuid>,
    slots: HashSet<u64>,
    now: DateTime<Utc>,
}

impl Reconstruction {
    fn retain(&mut self, session: &str, identity: RetainedIdentity<'_>) -> io::Result<()> {
        let id = Uuid::parse_str(identity.id).map_err(|_| refused())?;
        if id.to_string() != identity.id
            || identity.sequence == 0
            || identity.sequence > self.state.counter
            || parse_time(identity.accepted_at).is_none()
            || !digest_shape(identity.key)
            || !digest_shape(identity.payload)
            || !self.ids.insert(id)
            || !self.slots.insert(identity.sequence)
        {
            return Err(refused());
        }
        if within_window(self.now, identity.accepted_at)
            && self
                .state
                .idempotency
                .insert(
                    (session.to_owned(), identity.key.to_owned()),
                    IdempotencyEntry {
                        observation_id: identity.id.to_owned(),
                        sequence: identity.sequence,
                        accepted_at: identity.accepted_at.to_owned(),
                        payload_hash: identity.payload.to_owned(),
                    },
                )
                .is_some()
        {
            return Err(refused());
        }
        Ok(())
    }

    fn segment(
        &mut self,
        session: &str,
        bytes: &[u8],
        limits: Limits,
        lines: &mut usize,
        deadline: Instant,
    ) -> io::Result<()> {
        if !valid_session(session)
            || self.state.session_cache.contains_key(session)
            || bytes.len() as u64 > MAX_SEGMENT_BYTES
        {
            return Err(refused());
        }
        let mut cache = SessionCache::default();
        if !bytes.is_empty() {
            // A partial/unterminated tail is not evidence of coherent retention.
            // The ordinary recovery path may still repair it separately.
            let complete = bytes.strip_suffix(b"\n").ok_or_else(refused)?;
            for line in complete.split(|byte| *byte == b'\n') {
                check(deadline)?;
                add(lines, 1, limits.lines)?;
                if line.len() > limits.line_bytes {
                    return Err(refused());
                }
                match decode_record(line)? {
                    ParsedLine::Observation(stored) => {
                        if cache.observations.len() >= MAX_SEGMENT_OBSERVATIONS {
                            return Err(refused());
                        }
                        validate_observation(session, &stored)?;
                        self.retain(
                            session,
                            RetainedIdentity {
                                id: &stored.observation.id,
                                sequence: stored.observation.sequence,
                                accepted_at: &stored.observation.observed_at,
                                key: &stored.idempotency_key_hash,
                                payload: &stored.payload_hash,
                            },
                        )?;
                        cache.observations.push(stored);
                    }
                    ParsedLine::Tombstone(tomb) => {
                        if cache.tombstones.len() >= MAX_TOMBSTONES {
                            return Err(refused());
                        }
                        self.retain(
                            session,
                            RetainedIdentity {
                                id: &tomb.observation_id,
                                sequence: tomb.sequence,
                                accepted_at: &tomb.accepted_at,
                                key: &tomb.idempotency_key_hash,
                                payload: &tomb.payload_hash,
                            },
                        )?;
                        cache.tombstones.push(tomb);
                    }
                }
                check(deadline)?;
            }
        }
        cache.observations.sort_by_key(|o| o.observation.sequence);
        cache.tombstones.sort_by_key(|t| t.sequence);
        check(deadline)?;
        self.state.session_cache.insert(session.to_owned(), cache);
        Ok(())
    }
}

/// The borrowed bytes must come from an already bounded, complete inventory.
/// No partially reconstructed candidate escapes any error/deadline.
pub(super) fn reconstruct<'a>(
    counter: Option<&[u8]>,
    segments: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    now: DateTime<Utc>,
    deadline: Instant,
) -> io::Result<Reconstructed> {
    reconstruct_with_limits(counter, segments, now, deadline, LIMITS)
}

fn reconstruct_with_limits<'a>(
    counter: Option<&[u8]>,
    segments: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    now: DateTime<Utc>,
    deadline: Instant,
    limits: Limits,
) -> io::Result<Reconstructed> {
    let deadline = deadline.min(Instant::now() + Duration::from_secs(2));
    check(deadline)?;
    let mut bytes = 0;
    add(&mut bytes, counter.map_or(0, |raw| raw.len()), limits.bytes)?;
    let mut reconstruction = Reconstruction {
        state: Reconstructed {
            counter: parse_counter(counter)?,
            session_cache: HashMap::new(),
            idempotency: HashMap::new(),
        },
        ids: HashSet::new(),
        slots: HashSet::new(),
        now,
    };
    let mut count = 0;
    let mut lines = 0;
    for (session, raw) in segments {
        check(deadline)?;
        add(&mut count, 1, limits.segments)?;
        add(&mut bytes, raw.len(), limits.bytes)?;
        reconstruction.segment(session, raw, limits, &mut lines, deadline)?;
    }
    check(deadline)?;
    Ok(reconstruction.state)
}

#[cfg(test)]
mod tests;
