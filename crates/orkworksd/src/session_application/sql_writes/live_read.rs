//! Live reads validate the workspace binding and complete runtime inventory at
//! capture and delivery.

use super::SessionWrites;
use crate::{
    runtime::session_runtime::RuntimeIdentity,
    session_archive::is_valid_session_id,
    session_registry::SessionRegistry,
    session_store::{LiveResponseBytes, StoreError, Summary, LIVE_RESPONSE_MAX_ROWS},
    workspace_runtime::WorkspaceLease,
    SessionHandle,
};
use serde::Serialize;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LivePhase {
    Creating,
    Active,
    Ending,
}

impl LivePhase {
    fn of(handle: &SessionHandle) -> Option<Self> {
        match handle.info.lifecycle_phase.as_str() {
            "creating" => Some(Self::Creating),
            "active" => Some(Self::Active),
            "ending" => Some(Self::Ending),
            _ => None,
        }
    }
}

pub(crate) struct LiveSession {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) phase: LivePhase,
    pub(crate) runtime: RuntimeIdentity,
}

impl LiveSession {
    fn is_current(&self, handles: &SessionRegistry, lease: &Arc<WorkspaceLease>) -> bool {
        handles.live_ids().contains(&self.id)
            && handles.get(&self.id).is_some_and(|handle| {
                handle.info.id == self.id
                    && handle.info.created_at == self.created_at
                    && handle.info.has_live_runtime()
                    && LivePhase::of(handle) == Some(self.phase)
                    && handle.runtime.matches_identity(&self.runtime)
                    && handle.runtime.matches_workspace_lease(lease)
            })
    }
}

impl SessionWrites {
    pub(crate) async fn encode_live<'a>(
        &self,
        previous_ids: impl IntoIterator<Item = &'a str>,
        encode: impl FnOnce(Vec<Summary>, &[LiveSession], i64) -> Result<Vec<u8>, StoreError>,
    ) -> Result<LiveResponseBytes, StoreError> {
        let captured = self.with_live_handles(|handles, lease| {
            let ids = handles.live_ids();
            if ids.len() > LIVE_RESPONSE_MAX_ROWS {
                return Err(StoreError::TooLarge);
            }
            ids.iter()
                .map(|id| {
                    let handle = handles
                        .get(id)
                        .filter(|handle| {
                            is_valid_session_id(id)
                                && &handle.info.id == id
                                && handle.info.has_live_runtime()
                                && handle.runtime.matches_workspace_lease(lease)
                        })
                        .ok_or(StoreError::Conflict)?;
                    Ok(LiveSession {
                        id: id.clone(),
                        created_at: handle.info.created_at.clone(),
                        phase: LivePhase::of(handle).ok_or(StoreError::Conflict)?,
                        runtime: handle.runtime.identity(),
                    })
                })
                .collect::<Result<Vec<_>, StoreError>>()
        })?;

        // Capture follows the sorted inventory. Reserve removal bytes only
        // for IDs absent from this very read, after releasing the registry lock.
        let removal_bytes = previous_ids
            .into_iter()
            .filter(|id| {
                captured
                    .binary_search_by(|session| session.id.as_str().cmp(id))
                    .is_err()
            })
            .map(|id| id.len() + 3) // ASCII ID, JSON quotes and separator
            .sum();
        let ids = captured.iter().map(|session| session.id.clone()).collect();
        let body = self
            .store
            .encode_live(ids, removal_bytes, |summaries, history_generation| {
                encode(summaries, &captured, history_generation)
            })
            .await?;

        self.with_live_handles(|handles, lease| {
            if captured.len() == handles.live_ids().len()
                && captured
                    .iter()
                    .all(|session| session.is_current(handles, lease))
            {
                Ok(())
            } else {
                Err(StoreError::Conflict)
            }
        })?;
        Ok(body)
    }

    pub(crate) fn validate_live_subscription(&self, workspace: &str) -> Result<(), StoreError> {
        if workspace != self.store.location().1 {
            return Err(StoreError::Conflict);
        }
        self.with_live_workspace(|_| Ok(()))
    }

    fn with_live_workspace<T>(
        &self,
        check: impl FnOnce(&crate::WorkspaceState) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let workspace = self
            .state
            .workspace
            .try_lock()
            .map_err(|_| StoreError::Unavailable)?;
        let ws = workspace.as_ref().ok_or(StoreError::Conflict)?;
        if !self.workspace.matches(ws) || !Arc::ptr_eq(&self.reader, &ws.metadata.session_reader())
        {
            return Err(StoreError::Conflict);
        }
        check(ws)
    }

    fn with_live_handles<T>(
        &self,
        check: impl FnOnce(&SessionRegistry, &Arc<WorkspaceLease>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.with_live_workspace(|ws| {
            let lease = ws.lease.as_ref().ok_or(StoreError::Conflict)?;
            let handles = self
                .state
                .sessions
                .try_lock()
                .map_err(|_| StoreError::Unavailable)?;
            check(&handles, lease)
        })
    }
}
