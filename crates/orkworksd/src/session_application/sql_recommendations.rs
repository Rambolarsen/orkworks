//! Taskmaster in a SQL workspace. Recommendations stay files, but the evidence and
//! the sessions they refer to are read from the store, before any guard is taken.
use super::sql_writes::SessionWrites;
use super::*;
use crate::taskmaster::store::StoreError;

/// Evidence removed during the read, or a store that is busy, is worth another read.
const ATTEMPTS: usize = 3;

pub(super) fn storage_failed(failure: ReadFailure) -> StoreError {
    StoreError::Io(std::io::Error::other(failure.message()))
}

impl SessionApplication {
    /// Only for a blocking thread that holds no application guard.
    pub(super) fn refresh_recommendations_sql(
        &self,
        writes: &SessionWrites,
        is_expected: impl Fn(&WorkspaceState) -> bool,
    ) {
        for _ in 0..ATTEMPTS {
            let evidence = match writes.read_workspace_evidence() {
                Ok(evidence) => evidence,
                Err(error) if error.is_temporary() => {
                    tracing::debug!(%error, "workflow evidence could not be evaluated yet");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%error, "workflow evidence could not be evaluated");
                    return;
                }
            };
            let workspace = self.state.workspace.lock().unwrap();
            let Some(ws) = workspace
                .as_ref()
                .filter(|ws| writes.owns(ws) && is_expected(ws))
            else {
                return;
            };
            if evidence.is_complete_for(ws) {
                return Self::evaluate_workflow_evidence(ws, &evidence.observations);
            }
        }
        tracing::warn!("workflow evidence was not evaluated; the next evaluation tries again");
    }

    /// The record of the session that reports a completion, unchanged while it is held.
    /// `None` in a JSON workspace.
    pub(super) fn reporting_session(
        &self,
        id: &str,
    ) -> Result<Option<SavedRecord>, RecommendationCompleteError> {
        SavedRecord::hold_blocking(&self.state, id).map_err(|failure| match failure {
            ReadFailure::Missing => RecommendationCompleteError::Conflict,
            failure => RecommendationCompleteError::Store(storage_failed(failure)),
        })
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "sql_recommendations_tests.rs"]
mod tests;
