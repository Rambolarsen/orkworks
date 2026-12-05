//! Source-only, structural window selection. The caller must have a qualified
//! domain, current physical counter, and the original inner-state guard. This
//! does not establish eligibility, access, privacy, or continuity on its own.
use super::*;

const WINDOW_SLOTS: u64 = 256;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum WindowError {
    Counter,
    Budget,
    Ambiguous,
}

/// Borrow only the fields needed for later identity/access and family checks.
/// Raw descriptions, evidence text, timestamps and retry keys are not copied.
pub(super) struct WindowCandidate<'a> {
    pub(super) id: uuid::Uuid,
    pub(super) sequence: u64,
    pub(super) session_id: &'a str,
    pub(super) kind: ObservationKind,
    pub(super) source: ObservationSource,
    pub(super) reported_impact: Impact,
    pub(super) confidence: f64,
    pub(super) fingerprint: &'a str,
}

pub(super) struct WindowSelection<'a> {
    pub(super) high: u64,
    pub(super) end: u64,
    pub(super) closed: bool,
    /// Structural presence only. Even true does not establish eligible coverage
    /// or permission to publish a zero-match result.
    pub(super) all_slots_retained: bool,
    pub(super) candidates: Vec<WindowCandidate<'a>>,
}

enum Slot<'a> {
    Accepted(WindowCandidate<'a>),
    Tombstone,
}

fn entries(inner: &StoreInner) -> impl Iterator<Item = (u64, &str, Option<&WorkflowObservation>)> {
    inner.session_cache.values().flat_map(|cache| {
        cache
            .observations
            .iter()
            .map(|stored| {
                let row = &stored.observation;
                (row.sequence, row.id.as_str(), Some(row))
            })
            .chain(
                cache
                    .tombstones
                    .iter()
                    .map(|row| (row.sequence, row.observation_id.as_str(), None)),
            )
    })
}

fn identity(raw: &str) -> Result<uuid::Uuid, WindowError> {
    // The ordinary writer issues hyphenated UUIDs. Bound parsing and compare
    // binary identity rather than allowing alternate case to hide collisions.
    if raw.len() != 36 {
        return Err(WindowError::Ambiguous);
    }
    uuid::Uuid::parse_str(raw).map_err(|_| WindowError::Ambiguous)
}

pub(super) fn select(
    inner: &StoreInner,
    watermark: u64,
) -> Result<WindowSelection<'_>, WindowError> {
    let high = inner.last_issued_sequence;
    let horizon = watermark
        .checked_add(WINDOW_SLOTS)
        .ok_or(WindowError::Counter)?;
    if inner.degraded || high < watermark {
        return Err(WindowError::Counter);
    }
    let end = high.min(horizon);
    let closed = high >= horizon;
    let count = usize::try_from(end - watermark).map_err(|_| WindowError::Counter)?;

    // Reuse the existing workspace observation bound as a conservative visit
    // budget, counting tombstones too. HashMap iteration costs capacity, even
    // when empty after deletion; refuse a sparse oversized map before walking.
    if inner.session_cache.capacity() > MAX_WORKSPACE_OBSERVATIONS {
        return Err(WindowError::Budget);
    }
    inner
        .session_cache
        .values()
        .try_fold(0usize, |seen, cache| {
            seen.checked_add(cache.observations.len())
                .and_then(|seen| seen.checked_add(cache.tombstones.len()))
                .filter(|seen| *seen <= MAX_WORKSPACE_OBSERVATIONS)
                .ok_or(WindowError::Budget)
        })?;

    let mut slots = Vec::with_capacity(count);
    slots.resize_with(count, || None);
    let mut selected_ids = HashSet::with_capacity(count);
    for (sequence, raw_id, row) in entries(inner) {
        if sequence == 0 || sequence > high {
            return Err(WindowError::Ambiguous);
        }
        let id = identity(raw_id)?;
        if sequence <= watermark || sequence > end {
            continue;
        }
        let slot = &mut slots[(sequence - watermark - 1) as usize];
        if slot.is_some() || !selected_ids.insert(id) {
            return Err(WindowError::Ambiguous);
        }
        *slot = Some(match row {
            Some(row) => Slot::Accepted(WindowCandidate {
                id,
                sequence,
                session_id: &row.session_id,
                kind: row.kind,
                source: row.source,
                reported_impact: row.reported_impact,
                confidence: row.confidence,
                fingerprint: &row.fingerprint,
            }),
            None => Slot::Tombstone,
        });
    }

    // Catch collisions with selected IDs anywhere else in the retained cache
    // without storing unbounded global identities. This is a second bounded
    // pass, not a claim of global strict reconstruction of unrelated slots.
    for (sequence, raw_id, _) in entries(inner) {
        if (sequence <= watermark || sequence > end) && selected_ids.contains(&identity(raw_id)?) {
            return Err(WindowError::Ambiguous);
        }
    }

    let candidates: Vec<_> = slots
        .into_iter()
        .filter_map(|slot| match slot {
            Some(Slot::Accepted(row)) => Some(row),
            _ => None,
        })
        .collect();
    Ok(WindowSelection {
        high,
        end,
        closed,
        all_slots_retained: closed && candidates.len() == WINDOW_SLOTS as usize,
        candidates,
    })
}
