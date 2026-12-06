//! Source-only anchored maintenance in the original qualified lifetime.
//! Maintenance intents never carry a new authority; recompute any trim
//! against the current retained cache before committing an exact file effect.
use super::*;
use crate::workflow_observations::operation::registry::BoundAdmission;

impl StartingDomain {
    pub(in crate::workflow_observations) fn plan_redundant_trims(
        &self,
        protected_ids: &HashSet<String>,
        deadline: Instant,
    ) -> io::Result<Vec<RedundantTrimPlan>> {
        self.with_maintenance(deadline, |_admission, inner, deadline| {
            let plans = plan_redundant_trims_cache(inner, protected_ids, || {
                if Instant::now() >= deadline {
                    Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "observation trim planning expired",
                    ))
                } else {
                    Ok(())
                }
            })?;
            Ok((plans, None))
        })
    }

    pub(in crate::workflow_observations) fn apply_trim_session(
        &self,
        session: &str,
        drop_ids: &[String],
        protected_ids: &HashSet<String>,
        now: DateTime<Utc>,
        deadline: Instant,
    ) -> io::Result<Vec<String>> {
        validate_session(session)?;
        if drop_ids.len() > MAX_SEGMENT_OBSERVATIONS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "observation trim intent exceeds segment bound",
            ));
        }
        self.with_maintenance(deadline, |admission, inner, deadline| {
            let Some(mut witness) = prepare_target(admission, inner, session, now, deadline)?
            else {
                return Ok((Vec::new(), None));
            };
            let expected = inner.last_issued_sequence;
            let removed = if let Some(cache) = inner.session_cache.get_mut(session) {
                apply_trim_cache(cache, drop_ids, protected_ids, now, |bytes| {
                    admission.verify_counter(expected, deadline)?;
                    admission.persist_prepared(
                        &mut witness,
                        SegmentWrite::Replace(bytes),
                        deadline,
                    )?;
                    #[cfg(test)]
                    run_hook(&AFTER_MAINTENANCE_EFFECT);
                    Ok(())
                })?
            } else {
                Vec::new()
            };
            Ok((removed, Some(witness)))
        })
    }

    pub(in crate::workflow_observations) fn delete_session_observations(
        &self,
        session: &str,
        deadline: Instant,
    ) -> io::Result<()> {
        validate_session(session)?;
        self.with_maintenance(deadline, |admission, inner, deadline| {
            // Match ordinary durable cleanup: revoke before attempting
            // storage work, and forget retry/cache only after settlement.
            revoke_session(inner, session);
            let mut witness =
                prepare_target(admission, inner, session, current_time(inner), deadline)?;
            admission.verify_counter(inner.last_issued_sequence, deadline)?;
            if let Some(witness) = witness.as_mut() {
                admission.remove_prepared(witness, deadline)?;
            } else {
                admission.settle_impossible_segment(session, deadline)?;
            }
            #[cfg(test)]
            run_hook(&AFTER_MAINTENANCE_EFFECT);
            forget_session(inner, session);
            Ok(((), witness))
        })
    }

    /// The original permit outlives the inner guard and final witness checks.
    /// Every ambiguous outcome is terminal; no cache or removed IDs escape.
    fn with_maintenance<T>(
        &self,
        deadline: Instant,
        operation: impl FnOnce(
            &BoundAdmission,
            &mut StoreInner,
            Instant,
        ) -> io::Result<(T, Option<ordinary_io::PreparedSegment>)>,
    ) -> io::Result<T> {
        let deadline = bounded_deadline(deadline);
        let admission = self.domain.admit()?;
        let mut state = self.state.lock().map_err(|_| unavailable())?;
        let StartingState::Qualified(inner) = &mut *state else {
            return Err(unavailable());
        };
        let expected = inner.last_issued_sequence;
        let result = (|| {
            admission.verify_counter(expected, deadline)?;
            let (value, witness) = operation(&admission, inner, deadline)?;
            admission.verify_counter(expected, deadline)?;
            if let Some(witness) = witness {
                admission.verify_prepared(&witness, deadline)?;
            }
            Ok(value)
        })();
        if result.is_err() {
            *state = StartingState::Unavailable;
        }
        result
    }
}

fn validate_session(session: &str) -> io::Result<()> {
    if !ordinary_reconstruction::valid_session(session) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid observation maintenance identity",
        ));
    }
    Ok(())
}

/// None signifies an exact component too long to exist, not an absent file.
/// An unexpectedly cached impossible component is uncertainty.
fn prepare_target(
    admission: &BoundAdmission,
    inner: &StoreInner,
    session: &str,
    now: DateTime<Utc>,
    deadline: Instant,
) -> io::Result<Option<ordinary_io::PreparedSegment>> {
    let witness = if admission.supports_segment(session)? {
        Some(admission.prepare_matching_segment(inner, session, now, deadline)?)
    } else {
        if inner.session_cache.contains_key(session) {
            return Err(unavailable());
        }
        None
    };
    #[cfg(test)]
    run_hook(&AFTER_MAINTENANCE_PREPARE);
    if let Some(witness) = &witness {
        admission.verify_prepared(witness, deadline)?;
    } else if admission.supports_segment(session)? {
        return Err(unavailable());
    }
    Ok(witness)
}

#[cfg(test)]
thread_local! {
    pub(super) static AFTER_MAINTENANCE_PREPARE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
    pub(super) static AFTER_MAINTENANCE_EFFECT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(key: &'static std::thread::LocalKey<std::cell::RefCell<Option<Box<dyn FnOnce()>>>>) {
    key.with(|hook| {
        let callback = hook.borrow_mut().take();
        if let Some(callback) = callback {
            callback();
        }
    });
}
