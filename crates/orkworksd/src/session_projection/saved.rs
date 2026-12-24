//! The live sessions' records in a workspace that keeps its sessions in SQLite. Such
//! a workspace lists its live sessions only; ended ones are read as bounded pages.
use super::ProjectionError;
use crate::metadata::SessionMetadata;
use crate::session_application::session_actions::runtime_closed;
use crate::session_application::sql_writes::SessionWrites;
use crate::session_application::SessionApplication;
use crate::session_store::{EffectiveOrganizationView, StoreError};
use crate::session_types::SessionInfo;
use crate::{AppState, WorkspaceState};
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;

pub(super) struct SavedSessions {
    writes: Arc<SessionWrites>,
    asked: HashSet<String>,
    records: HashMap<String, SessionMetadata>,
    organizations: HashMap<String, EffectiveOrganizationView>,
}

impl SavedSessions {
    /// `None` when the open workspace keeps its sessions in JSON files. Only for a
    /// blocking thread that holds no application guard.
    pub(super) fn read(state: &Arc<AppState>) -> io::Result<Option<Self>> {
        let Some(writes) = SessionApplication::new(state.clone()).sql_writes() else {
            return Ok(None);
        };
        let live: Vec<(String, bool)> = {
            let sessions = state.sessions.lock().unwrap();
            let pids = state.session_pids.lock().unwrap();
            sessions
                .live_ids()
                .iter()
                .map(|id| {
                    let is_closed = runtime_closed(sessions.get(id), pids.contains_key(id));
                    (id.clone(), !is_closed)
                })
                .collect()
        };
        let observed: Vec<String> = {
            let diagnostics = state.peon.diagnostics.read().unwrap();
            let ids = live.iter().map(|(id, _)| id);
            ids.filter(|id| diagnostics.contains_key(*id))
                .cloned()
                .collect()
        };
        let mut saved = Self {
            writes,
            asked: live.iter().map(|(id, _)| id.clone()).collect(),
            records: HashMap::new(),
            organizations: HashMap::new(),
        };
        let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
        runtime
            .block_on(saved.load(&live))
            .map_err(io::Error::other)?;
        saved.writes.refresh_evidence_counts(&observed);
        Ok(Some(saved))
    }

    async fn load(&mut self, live: &[(String, bool)]) -> Result<(), StoreError> {
        for (id, is_active) in live {
            // A session that is not saved is shown from its runtime, as in JSON.
            let metadata = match self.writes.read_record(id).await {
                Err(StoreError::Missing) => continue,
                record => record?.metadata,
            };
            let organization = self
                .writes
                .organization(id, &metadata.created_at, *is_active)
                .await;
            match organization {
                Ok(organization) => {
                    self.organizations.insert(id.clone(), organization);
                }
                Err(StoreError::Missing) => continue,
                Err(error) if error.is_temporary() => return Err(error),
                // Shown as unavailable on this row, as in JSON.
                Err(error) => {
                    tracing::warn!(session_id = %id, %error, "unreadable session organization");
                }
            }
            self.records.insert(id.clone(), metadata);
        }
        Ok(())
    }

    /// Whether this still describes the open workspace.
    pub(super) fn matches(&self, ws: &WorkspaceState) -> bool {
        self.writes.owns(ws)
    }

    pub(super) fn record(&self, id: &str) -> Option<&SessionMetadata> {
        self.records.get(id)
    }

    /// Refused if a session started after the read: showing it without its record
    /// would look like damage.
    pub(super) fn records_of(
        &self,
        sessions: &[SessionInfo],
    ) -> Result<HashMap<String, SessionMetadata>, ProjectionError> {
        let live = sessions.iter().filter(|info| info.has_live_runtime());
        let mut records = HashMap::new();
        for info in live {
            if !self.asked.contains(&info.id) {
                return Err(ProjectionError::SessionLocationChanged);
            }
            if let Some(record) = self.records.get(&info.id) {
                records.insert(info.id.clone(), record.clone());
            }
        }
        Ok(records)
    }

    pub(super) fn organization(&self, info: &SessionInfo) -> Option<&EffectiveOrganizationView> {
        let organization = self.organizations.get(&info.id);
        organization.filter(|_| {
            let record = self.records.get(&info.id);
            record.is_some_and(|record| record.created_at == info.created_at)
        })
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "saved_tests.rs"]
mod tests;
