//! One session's saved record, for readers of a workspace that keeps its sessions
//! in SQLite.
//!
//! The store is read before any guard is taken. A reader that acts on what it read
//! (sends a prompt, changes a choice) holds the session's lane from the read until
//! it has acted, so no write can change the record in between.
use super::sql_writes::live_write::LaneGuard;
use super::sql_writes::SessionWrites;
use super::{SessionApplication, SessionError};
use crate::metadata::SessionMetadata;
use crate::session_archive::ManagedWorktreeCleanupStatus::Removed;
use crate::session_archive::ManagedWorktreeRecord;
use crate::session_store::StoreError;
use crate::session_types::SessionInfo;
use crate::{AppState, WorkspaceState};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long to wait for the session's earlier writes.
const TURN: Duration = Duration::from_millis(2500);
/// How long a prompt may keep the lane while its terminal takes no input.
const LEND: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadFailure {
    Missing,
    /// The store could not answer. This says nothing about the session.
    Unavailable,
}

impl ReadFailure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Missing => "Session unavailable.",
            Self::Unavailable => "Session storage is not responding. Try again.",
        }
    }
}

impl From<StoreError> for ReadFailure {
    fn from(error: StoreError) -> Self {
        if matches!(error, StoreError::Missing) {
            return Self::Missing;
        }
        tracing::warn!(%error, "saved session could not be read");
        Self::Unavailable
    }
}

impl From<ReadFailure> for String {
    fn from(failure: ReadFailure) -> Self {
        failure.message().into()
    }
}

impl From<ReadFailure> for SessionError {
    fn from(failure: ReadFailure) -> Self {
        match failure {
            ReadFailure::Missing => Self::NotFound,
            ReadFailure::Unavailable => Self::Internal(failure.message()),
        }
    }
}

pub(crate) struct SavedRecord {
    pub(crate) metadata: SessionMetadata,
    worktree: Option<ManagedWorktreeRecord>,
    writes: Arc<SessionWrites>,
    /// Held by a reader that acts on the record.
    _lane: Option<LaneGuard>,
}

impl SavedRecord {
    async fn load(
        writes: Arc<SessionWrites>,
        id: &str,
        lane: Option<LaneGuard>,
    ) -> Result<Self, ReadFailure> {
        let metadata = writes.read_record(id).await?.metadata;
        let organization = writes.organization(id, &metadata.created_at, false).await?;
        Ok(Self {
            metadata,
            worktree: organization.managed_worktree_custody,
            writes,
            _lane: lane,
        })
    }

    /// `None` when the open workspace keeps its sessions in JSON files. The caller
    /// must hold no application guard.
    pub(crate) async fn find(state: &Arc<AppState>, id: &str) -> Result<Option<Self>, ReadFailure> {
        match SessionApplication::new(state.clone()).sql_writes() {
            Some(writes) => Self::load(writes, id, None).await.map(Some),
            None => Ok(None),
        }
    }

    /// As `find`, and keeps the record unchanged until this value is dropped.
    pub(crate) async fn hold(state: &Arc<AppState>, id: &str) -> Result<Option<Self>, ReadFailure> {
        let Some(writes) = SessionApplication::new(state.clone()).sql_writes() else {
            return Ok(None);
        };
        let lane = tokio::time::timeout(TURN, writes.turn(id)).await;
        let lane = lane.map_err(|_| ReadFailure::Unavailable)??;
        Self::load(writes, id, Some(lane)).await.map(Some)
    }

    /// `find` for a blocking thread.
    pub(crate) fn read(state: &Arc<AppState>, id: &str) -> Result<Option<Self>, ReadFailure> {
        blocking(state, Self::find(state, id))
    }

    /// `hold` for a blocking thread.
    pub(crate) fn hold_blocking(
        state: &Arc<AppState>,
        id: &str,
    ) -> Result<Option<Self>, ReadFailure> {
        blocking(state, Self::hold(state, id))
    }

    pub(crate) fn info(&self) -> SessionInfo {
        SessionInfo::baseline_from_metadata(&self.metadata)
    }

    /// The managed worktree, if OrkWorks removed it.
    pub(crate) fn removed_worktree(&self) -> Option<&ManagedWorktreeRecord> {
        let worktree = self.worktree.as_ref();
        worktree.filter(|worktree| worktree.cleanup_status == Removed)
    }
}

/// JSON workspaces are also read outside a runtime, which only the store needs.
fn blocking(
    state: &Arc<AppState>,
    read: impl std::future::Future<Output = Result<Option<SavedRecord>, ReadFailure>>,
) -> Result<Option<SavedRecord>, ReadFailure> {
    let is_sql = {
        let workspace = state.workspace.lock().unwrap();
        workspace
            .as_ref()
            .is_some_and(|ws| ws.metadata.sql_store().is_some())
    };
    if !is_sql {
        return Ok(None);
    }
    tokio::runtime::Handle::try_current()
        .map_err(|_| ReadFailure::Unavailable)?
        .block_on(read)
}

/// The session's record while the caller holds the workspace: the one already read
/// from the store, if this is still its workspace, or else the JSON file.
pub(crate) fn record_in(
    ws: &WorkspaceState,
    saved: Option<&SavedRecord>,
    id: &str,
) -> Option<SessionMetadata> {
    match saved {
        Some(saved) => saved.writes.owns(ws).then(|| saved.metadata.clone()),
        None => ws.metadata.read_session(id),
    }
}

/// A held record on its way to a terminal. If the terminal does not take the prompt
/// in time, the record is given up, so the session's other writes go on, and the
/// prompt is refused.
pub(crate) struct Lent(Arc<Mutex<Option<Option<SavedRecord>>>>);

impl Lent {
    pub(crate) fn new(saved: Option<SavedRecord>) -> Self {
        let is_held = saved.is_some();
        let slot = Arc::new(Mutex::new(Some(saved)));
        if is_held {
            let expired = Arc::downgrade(&slot);
            tokio::spawn(async move {
                tokio::time::sleep(LEND).await;
                if let Some(slot) = expired.upgrade() {
                    slot.lock().unwrap().take();
                }
            });
        }
        Self(slot)
    }

    pub(crate) fn take(&self) -> Result<Option<SavedRecord>, ()> {
        self.0.lock().unwrap().take().ok_or(())
    }
}

#[cfg(test)]
#[path = "saved_record_tests.rs"]
mod tests;
