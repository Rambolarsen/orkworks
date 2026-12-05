//! Source-only accepted record mutation in the original qualified lifetime.
use super::*;
use crate::workflow_observations::operation::registry::BoundAdmission;

impl StartingDomain {
    pub(in crate::workflow_observations) fn record(
        &self,
        session_id: &str,
        origin: ObservationOrigin,
        key: &str,
        candidate: ObservationCandidate,
        deadline: Instant,
    ) -> Result<RecordOutcome, RecordError> {
        // Preserve ordinary empty-ID validation; reject unsupported components
        // without invalidating an otherwise qualified lifetime.
        if !session_id.trim().is_empty() && !ordinary_reconstruction::valid_session(session_id) {
            return Err(RecordError::PersistFailed);
        }
        let deadline = bounded_deadline(deadline);
        let admission = self
            .domain
            .admit()
            .map_err(|_| RecordError::PersistFailed)?;
        let mut state = self.state.lock().map_err(|_| RecordError::PersistFailed)?;
        let StartingState::Qualified(inner) = &mut *state else {
            return Err(RecordError::PersistFailed);
        };
        if admission
            .verify_counter(inner.last_issued_sequence, deadline)
            .is_err()
        {
            *state = StartingState::Unavailable;
            return Err(RecordError::PersistFailed);
        }
        if !session_id.trim().is_empty() {
            match admission.supports_segment(session_id) {
                Ok(true) => {}
                Ok(false) => return Err(RecordError::PersistFailed),
                Err(_) => {
                    *state = StartingState::Unavailable;
                    return Err(RecordError::PersistFailed);
                }
            }
        }
        let mut effects = BoundRecordEffects {
            admission: &admission,
            deadline,
            prepared: None,
        };
        let result = record_locked_with(&mut effects, inner, session_id, origin, key, candidate);
        // Includes duplicates, conflicts and rate-limit decisions based on
        // retained state. Never publish a success after uncertain settlement.
        if matches!(result, Err(RecordError::PersistFailed))
            || admission
                .verify_counter(inner.last_issued_sequence, deadline)
                .is_err()
            || effects.verify_prepared().is_err()
        {
            *state = StartingState::Unavailable;
            return Err(RecordError::PersistFailed);
        }
        result
    }
}

struct BoundRecordEffects<'a> {
    admission: &'a BoundAdmission,
    deadline: Instant,
    prepared: Option<ordinary_io::PreparedSegment>,
}

impl BoundRecordEffects<'_> {
    fn verify_prepared(&self) -> io::Result<()> {
        if let Some(witness) = &self.prepared {
            self.admission.verify_prepared(witness, self.deadline)?;
        }
        Ok(())
    }
}

impl RecordEffects for BoundRecordEffects<'_> {
    fn prepare(&mut self, inner: &StoreInner, session: &str, now: DateTime<Utc>) -> io::Result<()> {
        let witness = self.admission.prepare_segment(session, self.deadline)?;
        match (witness.raw(), inner.session_cache.get(session)) {
            (None, None) => {}
            (Some(raw), Some(cached)) => {
                let counter = inner.last_issued_sequence.to_string();
                let reconstructed = ordinary_reconstruction::reconstruct(
                    Some(counter.as_bytes()),
                    [(session, raw)],
                    now,
                    self.deadline,
                )?;
                let actual = &reconstructed.session_cache[session];
                if actual.observations != cached.observations
                    || actual.tombstones != cached.tombstones
                {
                    return Err(unavailable());
                }
            }
            _ => return Err(unavailable()),
        }
        self.prepared = Some(witness);
        self.verify_prepared()
    }

    fn reserve_counter(&mut self, expected: u64) -> io::Result<u64> {
        self.verify_prepared()?;
        let next = self
            .admission
            .reserve_record_counter(expected, self.deadline)?;
        #[cfg(test)]
        run_hook(&AFTER_RECORD_COUNTER);
        Ok(next)
    }

    fn persist_observation(
        &mut self,
        inner: &mut StoreInner,
        session: &str,
        stored: StoredObservation,
        now: DateTime<Utc>,
    ) -> io::Result<()> {
        let expected = inner.last_issued_sequence;
        let witness = self.prepared.as_mut().ok_or_else(unavailable)?;
        let cache = inner.session_cache.entry(session.to_owned()).or_default();
        append_or_rewrite_cache(cache, witness.len(), stored, now, |effect| {
            self.admission.verify_counter(expected, self.deadline)?;
            self.admission
                .persist_prepared(witness, effect, self.deadline)
        })?;
        #[cfg(test)]
        run_hook(&AFTER_RECORD_SEGMENT);
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static AFTER_RECORD_COUNTER: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
    pub(super) static AFTER_RECORD_SEGMENT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(key: &'static std::thread::LocalKey<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>) {
    key.with(|hook| {
        if let Some(callback) = hook.borrow_mut().take() {
            callback();
        }
    });
}
