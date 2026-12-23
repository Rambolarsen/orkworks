//! Authenticated live-session revisioned metadata read/patch operations.

use super::sql_descriptive::{apply_agent_patch_sql, validate_agent_patch_sql};
use super::sql_writes::SessionWrites;
use super::SessionApplication;
use crate::metadata::agent_patch::{AgentPatchEnvelope, AgentPatchError};
use crate::metadata::session_transactions::{MetadataRevision, RevisionedSession};
use crate::runtime::terminal_runtime::verify_workflow_report_token;
use crate::session_types::MemoryState;
use crate::{AppState, SessionHandle};
use serde::Serialize;
use std::path::Path as FilePath;
use std::sync::Arc;

pub(crate) enum MetadataOperation {
    Read,
    Patch { body: Vec<u8>, validate_only: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MetadataAccessError {
    Unauthorized,
    BadRequest,
    Conflict,
    Internal,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ValidatedResponse {
    validated: bool,
    metadata_revision: MetadataRevision,
}

enum ParsedOperation {
    Read,
    Patch {
        envelope: AgentPatchEnvelope,
        validate_only: bool,
    },
}

pub(crate) fn perform(
    state: &Arc<AppState>,
    id: &str,
    token: &str,
    operation: MetadataOperation,
) -> Result<serde_json::Value, MetadataAccessError> {
    let operation = match operation {
        MetadataOperation::Patch {
            body,
            validate_only,
        } => {
            if !verify_workflow_report_token(id, token) {
                return Err(MetadataAccessError::Unauthorized);
            }
            let mut envelope = serde_json::from_slice::<AgentPatchEnvelope>(&body)
                .map_err(|_| MetadataAccessError::BadRequest)?;
            if !validate_only {
                // Clone the trusted root and release its lock before opening Git.
                // Recheck session, token, workspace and revision at admission below.
                let root = state
                    .workspace
                    .lock()
                    .map_err(|_| MetadataAccessError::Internal)?
                    .as_ref()
                    .ok_or(MetadataAccessError::Unauthorized)?
                    .path
                    .clone();
                envelope.patch.observe_checkpoint(root);
            }
            ParsedOperation::Patch {
                envelope,
                validate_only,
            }
        }
        MetadataOperation::Read => ParsedOperation::Read,
    };
    if let Some(writes) = SessionApplication::new(state.clone()).sql_writes() {
        return perform_sql(state, &writes, id, token, operation);
    }
    // Keep workspace and session identity stable through the store transaction.
    // The order matches existing application code: workspace, then sessions.
    let workspace_guard = state
        .workspace
        .lock()
        .map_err(|_| MetadataAccessError::Internal)?;
    let workspace = workspace_guard
        .as_ref()
        .ok_or(MetadataAccessError::Unauthorized)?;
    let mut sessions_guard = state
        .sessions
        .lock()
        .map_err(|_| MetadataAccessError::Internal)?;
    if !sessions_guard
        .get(id)
        .is_some_and(|handle| may_access(handle, id, token))
    {
        return Err(MetadataAccessError::Unauthorized);
    }
    let record = workspace
        .metadata
        .try_read_revisioned_session(id)
        .map_err(|_| MetadataAccessError::Internal)?
        .ok_or(MetadataAccessError::Internal)?;
    if !is_running_in(&record, &workspace.path) {
        return Err(MetadataAccessError::Unauthorized);
    }
    match operation {
        ParsedOperation::Read => {
            serde_json::to_value(record).map_err(|_| MetadataAccessError::Internal)
        }
        ParsedOperation::Patch {
            envelope,
            validate_only,
        } => {
            if validate_only {
                let revision = workspace
                    .metadata
                    .validate_agent_patch(id, &envelope.metadata_revision, &envelope.patch)
                    .map_err(map_patch_error)?;
                validated(revision)
            } else {
                let scope = envelope.patch.scope();
                let updates_summary = envelope.patch.updates_summary();
                let updated = workspace
                    .metadata
                    .apply_agent_patch(id, &envelope.metadata_revision, &envelope.patch)
                    .map_err(map_patch_error)?;
                let value =
                    serde_json::to_value(&updated).map_err(|_| MetadataAccessError::Internal)?;
                let handle = sessions_guard
                    .get_mut(id)
                    .ok_or(MetadataAccessError::Internal)?;
                crate::runtime::observed_status::mirror_agent_metadata_patch(
                    handle,
                    &updated.metadata,
                    scope,
                    updates_summary,
                );
                Ok(value)
            }
        }
    }
}

/// The session is running and the caller holds its report token.
fn may_access(handle: &SessionHandle, id: &str, token: &str) -> bool {
    handle.info.id == id
        && handle.info.memory_state == MemoryState::Live
        && handle.info.lifecycle == "alive"
        && handle.info.lifecycle_phase == "active"
        && verify_workflow_report_token(id, token)
}

fn is_running_in(record: &RevisionedSession, workspace: &FilePath) -> bool {
    let meta = &record.metadata;
    FilePath::new(&meta.workspace) == workspace
        && meta.lifecycle == "alive"
        && meta.lifecycle_phase == "active"
        && meta.status == "running"
}

fn validated(revision: MetadataRevision) -> Result<serde_json::Value, MetadataAccessError> {
    serde_json::to_value(ValidatedResponse {
        validated: true,
        metadata_revision: revision,
    })
    .map_err(|_| MetadataAccessError::Internal)
}

/// The same operations without holding a guard while the store answers.
fn perform_sql(
    state: &Arc<AppState>,
    writes: &Arc<SessionWrites>,
    id: &str,
    token: &str,
    operation: ParsedOperation,
) -> Result<serde_json::Value, MetadataAccessError> {
    let admitted = || {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(id)?;
        may_access(handle, id, token).then(|| handle.runtime.identity())
    };
    let runtime = admitted().ok_or(MetadataAccessError::Unauthorized)?;
    let workspace = writes
        .with_workspace(|ws| ws.path.clone())
        .map_err(|_| MetadataAccessError::Unauthorized)?;
    if let ParsedOperation::Patch {
        envelope,
        validate_only: false,
    } = operation
    {
        let (session, token) = (id.to_owned(), token.to_owned());
        let record = apply_agent_patch_sql(
            writes,
            id,
            runtime,
            envelope,
            move |handle| may_access(handle, &session, &token),
            move |record| is_running_in(record, &workspace),
        )
        .map_err(map_patch_error)?;
        return serde_json::to_value(record).map_err(|_| MetadataAccessError::Internal);
    }
    let record = writes
        .record(id)
        .map_err(|_| MetadataAccessError::Internal)?;
    if !is_running_in(&record, &workspace) {
        return Err(MetadataAccessError::Unauthorized);
    }
    let result = match operation {
        ParsedOperation::Read => {
            serde_json::to_value(record).map_err(|_| MetadataAccessError::Internal)?
        }
        ParsedOperation::Patch { envelope, .. } => {
            validate_agent_patch_sql(writes, &record, &envelope).map_err(map_patch_error)?;
            validated(record.revision)?
        }
    };
    // The session may have ended or resumed while the store answered.
    (admitted() == Some(runtime))
        .then_some(result)
        .ok_or(MetadataAccessError::Unauthorized)
}

fn map_patch_error(error: AgentPatchError) -> MetadataAccessError {
    match error {
        AgentPatchError::Conflict => MetadataAccessError::Conflict,
        AgentPatchError::BadRequest => MetadataAccessError::BadRequest,
        AgentPatchError::Unauthorized => MetadataAccessError::Unauthorized,
        AgentPatchError::Io(error) => {
            tracing::error!(error = %error, "session metadata transaction failed");
            MetadataAccessError::Internal
        }
    }
}
