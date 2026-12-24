//! Workflow evidence of a session kept in a SQL workspace.
use super::sql_writes::evidence::Evidence;
use super::sql_writes::SessionWrites;
use super::*;
use crate::session_store::StoreError;
use crate::workflow_observations::sql_origin::WriteError;
use crate::workflow_observations::{
    ObservationCandidate, ObservationOrigin, RecordError, RecordOutcome,
};

/// Whether the same output should be offered again. Damaged or foreign evidence
/// files do not heal by waiting, and must not keep Peon from newer output.
fn is_worth_retrying(error: &StoreError) -> bool {
    error.is_temporary() && !matches!(error, StoreError::Conflict)
}

impl SessionApplication {
    /// Only for a blocking thread that holds no application guard.
    pub(super) fn record_peon_evidence_sql(
        &self,
        writes: &SessionWrites,
        captured_path: Option<&Path>,
        session_id: &str,
        range: &PeonObservationOutputRange,
        candidates: Vec<(usize, ObservationCandidate)>,
        is_current: impl Fn(&SessionHandle) -> bool,
    ) -> PeonObservationRecordResult {
        let mut result = PeonObservationRecordResult {
            accepted_observation: false,
            output_range_completed: true,
        };
        if candidates.is_empty() || !writes.is_at(captured_path) {
            return result;
        }
        let evidence = candidates
            .into_iter()
            .map(|(index, candidate)| Evidence {
                origin: ObservationOrigin::Peon,
                key: range.key(session_id, index),
                candidate,
            })
            .collect();
        let made_it = |handle: &SessionHandle| {
            let runtime = handle.runtime.identity();
            runtime.runtime_instance_id == range.runtime_instance_id
                && runtime.run_generation == range.run_generation
                && is_current(handle)
        };
        let mut failed = |error: &dyn std::fmt::Display, retry: bool| {
            tracing::warn!(session_id, %error, retry, "peon workflow evidence was not saved");
            result.output_range_completed &= !retry;
        };
        match writes.record_evidence(session_id, evidence, made_it) {
            Ok(saved) => {
                for outcome in saved {
                    match outcome {
                        Ok(RecordOutcome::Accepted(_)) => result.accepted_observation = true,
                        Ok(RecordOutcome::Duplicate { .. }) => {}
                        Err(WriteError::Candidate(error)) => {
                            failed(&error, is_retryable_observation_record_error(&error))
                        }
                        Err(WriteError::Storage(error)) => {
                            failed(&error, is_worth_retrying(&error))
                        }
                    }
                }
            }
            // The session went on without this attempt.
            Err(StoreError::Missing) => {}
            Err(error) => failed(&error, is_worth_retrying(&error)),
        }
        result
    }
}

/// Only for a blocking thread that holds no application guard.
pub(super) fn record_agent_evidence_sql(
    writes: &SessionWrites,
    session_id: &str,
    key: &str,
    candidate: ObservationCandidate,
) -> Result<RecordOutcome, WorkflowObservationPersistenceError> {
    use WorkflowObservationPersistenceError::{Record, SessionNotInWorkspace, Unavailable};
    let evidence = vec![Evidence {
        origin: ObservationOrigin::Agent,
        key: key.to_owned(),
        candidate,
    }];
    let failed = |error: StoreError| match error {
        StoreError::Missing => SessionNotInWorkspace,
        error => {
            tracing::warn!(session_id, %error, "reported workflow evidence was not saved");
            if error.is_temporary() {
                Unavailable
            } else {
                Record(RecordError::PersistFailed)
            }
        }
    };
    let saved = writes.record_evidence(session_id, evidence, |_| true);
    match saved.map_err(failed)?.pop() {
        Some(Ok(outcome)) => Ok(outcome),
        Some(Err(WriteError::Candidate(error))) => Err(Record(error)),
        Some(Err(WriteError::Storage(error))) => Err(failed(error)),
        None => Err(Record(RecordError::PersistFailed)),
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "sql_evidence_tests.rs"]
mod tests;
