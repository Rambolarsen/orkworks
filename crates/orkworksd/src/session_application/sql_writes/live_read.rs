//! Live reads validate the workspace binding and exact runtime identities at
//! capture and delivery. The upstream inventory owns complete membership.

use super::SessionWrites;
use crate::{
    runtime::session_runtime::RuntimeIdentity,
    session_archive::is_valid_session_id,
    session_store::{LiveResponseBytes, StoreError, Summary, LIVE_RESPONSE_MAX_ROWS},
    SessionHandle,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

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
    runtime: RuntimeIdentity,
}

impl LiveSession {
    fn is_current(&self, handles: &HashMap<String, SessionHandle>) -> bool {
        handles.get(&self.id).is_some_and(|handle| {
            handle.info.id == self.id
                && handle.info.created_at == self.created_at
                && LivePhase::of(handle) == Some(self.phase)
                && handle.runtime.identity() == self.runtime
        })
    }
}

impl SessionWrites {
    pub(crate) async fn encode_live(
        &self,
        ids: &[String],
        encode: impl FnOnce(Vec<Summary>, &[LiveSession]) -> Result<Vec<u8>, StoreError>,
    ) -> Result<LiveResponseBytes, StoreError> {
        if ids.len() > LIVE_RESPONSE_MAX_ROWS {
            return Err(StoreError::TooLarge);
        }
        let mut unique_ids = HashSet::new();
        for id in ids {
            if !is_valid_session_id(id) || !unique_ids.insert(id.as_str()) {
                return Err(StoreError::Conflict);
            }
        }
        let captured = self.with_live_handles(|handles| {
            ids.iter()
                .map(|id| {
                    let handle = handles
                        .get(id)
                        .filter(|handle| &handle.info.id == id)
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

        let body = self
            .store
            .encode_live(ids.to_vec(), |summaries| encode(summaries, &captured))
            .await?;

        self.with_live_handles(|handles| {
            if captured.iter().all(|session| session.is_current(handles)) {
                Ok(())
            } else {
                Err(StoreError::Conflict)
            }
        })?;
        Ok(body)
    }

    fn with_live_handles<T>(
        &self,
        check: impl FnOnce(&HashMap<String, SessionHandle>) -> Result<T, StoreError>,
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
        let handles = self
            .state
            .sessions
            .try_lock()
            .map_err(|_| StoreError::Unavailable)?;
        check(&handles)
    }
}
