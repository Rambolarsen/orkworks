//! Trusted capture decisions; callers supply only the selected session and slot ID.
use super::{CaptureId, Error, Scope, Status, Unavailable};
use crate::{
    privacy_authority::{self, Revision},
    providers::{PeonPrivacySelection, PeonPrivacyTransport},
    runtime::peon_runtime::with_capture_live_session,
    AppState,
};

fn unavailable() -> Error {
    Error::Unavailable(Unavailable::DispatchUnavailable)
}

fn with_live_scope<T>(
    state: &AppState,
    session_id: &str,
    workspace_instance: u64,
    grant: Revision,
    selection: &PeonPrivacySelection,
    operation: impl FnOnce(Scope, u64) -> T,
) -> Result<T, Error> {
    let selected_effort = match &selection.transport {
        PeonPrivacyTransport::Ollama { .. } => None,
        PeonPrivacyTransport::Cli {
            reasoning_effort, ..
        } => reasoning_effort.clone(),
    };
    with_capture_live_session(
        state,
        session_id,
        workspace_instance,
        |created_at, runtime, after_attempt| {
            let scope = Scope {
                workspace_instance,
                session_id: session_id.into(),
                session_created_at: created_at.into(),
                runtime,
                grant_revision: grant,
                connection_revision: selection.connection_revision,
                selected_provider: selection.provider.clone(),
                selected_model: selection.explicit_model.clone(),
                selected_effort,
            };
            operation(scope, after_attempt)
        },
    )
}

pub(crate) fn reserve(state: &AppState, session_id: &str) -> Result<CaptureId, Error> {
    privacy_authority::with_peon_capture_grant(state, None, |instance, grant, selection| {
        with_live_scope(state, session_id, instance, grant, selection, |scope, _| {
            state.peon.evaluation_capture.reserve(scope)
        })?
    })
    .map_err(|_| unavailable())?
}

fn access<T>(
    state: &AppState,
    session_id: &str,
    id: CaptureId,
    operation: impl FnOnce(&Scope, u64) -> Result<T, Error>,
) -> Result<T, Error> {
    let owner = &state.peon.evaluation_capture;
    let stored = owner.scope_for_id(session_id, id)?;
    let current = privacy_authority::with_peon_capture_grant(
        state,
        Some(stored.grant_revision),
        |instance, grant, selection| {
            with_live_scope(
                state,
                session_id,
                instance,
                grant,
                selection,
                |scope, after_attempt| (scope == stored).then(|| operation(&scope, after_attempt)),
            )
        },
    );
    match current {
        Ok(Ok(Some(result))) => result,
        // A busy application owner is not evidence of a scope change.
        // Deny this request without consuming or revoking the slot.
        Ok(Err(Error::Busy)) => Err(Error::Busy),
        _ => {
            // ID-specific removal cannot revoke a replacement slot.
            let _ = owner.revoke(id);
            Err(unavailable())
        }
    }
}

pub(crate) fn arm(state: &AppState, session_id: &str, id: CaptureId) -> Result<(), Error> {
    access(state, session_id, id, |scope, after_attempt| {
        state
            .peon
            .evaluation_capture
            .arm_reserved(scope, id, after_attempt)
    })
}

pub(crate) fn renew(
    state: &AppState,
    session_id: &str,
    id: CaptureId,
    sequence: u64,
) -> Result<(), Error> {
    access(state, session_id, id, |scope, _| {
        state.peon.evaluation_capture.renew(scope, id, sequence)
    })
}

pub(crate) fn status(state: &AppState, session_id: &str, id: CaptureId) -> Result<Status, Error> {
    access(state, session_id, id, |scope, _| {
        state.peon.evaluation_capture.status(scope, id)
    })
}
pub(crate) fn preview(state: &AppState, session_id: &str, id: CaptureId) -> Result<Vec<u8>, Error> {
    access(state, session_id, id, |scope, _| {
        state.peon.evaluation_capture.preview(scope, id)
    })
}
pub(crate) fn consume_for_export(
    state: &AppState,
    session_id: &str,
    id: CaptureId,
) -> Result<Vec<u8>, Error> {
    access(state, session_id, id, |scope, _| {
        state.peon.evaluation_capture.consume_for_export(scope, id)
    })
}
pub(crate) fn revoke(state: &AppState, session_id: &str, id: CaptureId) -> Result<(), Error> {
    state.peon.evaluation_capture.scope_for_id(session_id, id)?;
    state.peon.evaluation_capture.revoke(id)?;
    Ok(())
}

pub(crate) fn maintain(state: &AppState) {
    if let Ok(Some((id, scope))) = state.peon.evaluation_capture.active_scope() {
        let _ = status(state, &scope.session_id, id);
    }
}
