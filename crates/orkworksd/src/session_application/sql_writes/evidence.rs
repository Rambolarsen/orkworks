//! Workflow evidence of a running session, and the evidence saved for any session.
//!
//! The files are used only while the workspace's observation owner has admitted one
//! operation. Another session's operation makes this one wait, within its deadline.
//! Everything here is for a blocking thread that holds no application guard.
use super::observation_opening::{try_observation_lock, validate_root_lease};
use super::*;
use crate::session_registry::SessionRegistry;
use crate::workflow_observations::{
    sql_origin::{ScanRequest, WriteError},
    FileClaim, ObservationCandidate, ObservationOrigin, RecordOutcome, SqlCandidate, SqlWriter,
    WorkflowObservation, WorkflowObservationStore,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_millis(2);
/// Files that cannot be read in this time are too large, not busy.
const FAIR_READ: Duration = Duration::from_secs(1);

pub(crate) struct Evidence {
    pub(crate) origin: ObservationOrigin,
    pub(crate) key: String,
    pub(crate) candidate: ObservationCandidate,
}

fn while_busy<T>(
    pending: impl Fn() -> Result<(), StoreError>,
    mut attempt: impl FnMut() -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    loop {
        pending()?;
        match attempt() {
            Err(StoreError::Busy) => std::thread::sleep(RETRY),
            result => return result,
        }
    }
}

/// The evidence files, once no other operation of the workspace uses them.
pub(super) fn files_when_free(
    workflow: &WorkflowObservationStore,
    lease: &WorkspaceLease,
    pending: impl Fn() -> Result<(), StoreError>,
) -> Result<SqlCandidate, StoreError> {
    while_busy(pending, || workflow.sql_candidate(lease))
}

/// One bounded use of the evidence files, from the first wait to the last byte.
struct Operation<'a> {
    writes: &'a SessionWrites,
    runtime: tokio::runtime::Handle,
    claim: FileClaim,
}

impl Operation<'_> {
    fn wait<T>(
        &self,
        work: impl std::future::Future<Output = Result<T, StoreError>>,
    ) -> Result<T, StoreError> {
        self.runtime
            .block_on(async { tokio::time::timeout_at(self.claim.deadline.into(), work).await })
            .map_err(|_| StoreError::Expired)?
    }

    fn time_left(&self) -> Duration {
        let deadline = self.claim.deadline;
        deadline.saturating_duration_since(Instant::now())
    }

    fn pending(&self) -> Result<(), StoreError> {
        Ok(self.claim.pending()?)
    }

    /// Runs memory-only work while this is still the open workspace.
    fn while_open<T>(
        &self,
        mut work: impl FnMut(&WorkspaceState, &SessionRegistry) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        while_busy(
            || self.pending(),
            || {
                let workspace = try_observation_lock(&self.writes.state.workspace)?;
                let ws = workspace.as_ref().ok_or(StoreError::Conflict)?;
                if !self.writes.owns(ws) {
                    return Err(StoreError::Conflict);
                }
                let sessions = try_observation_lock(&self.writes.state.sessions)?;
                work(ws, &sessions)
            },
        )
    }

    /// The files, once free and with `validate` still true. Not yet admitted.
    fn files(
        &self,
        validate: impl std::future::Future<Output = Result<(), StoreError>>,
        workflow: &WorkflowObservationStore,
        lease: &WorkspaceLease,
    ) -> Result<SqlCandidate, StoreError> {
        let store = &self.writes.store;
        let root = store.observation_root_identity()?;
        validate_root_lease(&root, lease)?;
        let files = files_when_free(workflow, lease, || self.pending())?;
        self.wait(validate)?;
        validate_root_lease(&root, lease)?;
        files.revalidate(root.canonical_path(), lease)?;
        Ok(files)
    }

    /// The files, admitted for reading every session, and the store's epoch.
    fn workspace_files(
        &self,
        workflow: &WorkflowObservationStore,
        lease: &WorkspaceLease,
    ) -> Result<(SqlCandidate, String), StoreError> {
        let store = &self.writes.store;
        let opening = self.wait(store.validate_observation_opening())?;
        let still_open = async { store.validate_observation_opening().await.map(|_| ()) };
        let mut files = self.files(still_open, workflow, lease)?;
        self.while_open(|_, _| {
            files.admit(ObservationOpenAdmission { _private: () }, &self.claim)
        })?;
        Ok((files, opening.epoch().to_owned()))
    }

    /// Permission to change the evidence of a session whose lane the caller holds,
    /// with what `may_write` answered in the open workspace.
    fn writer<T>(
        &self,
        id: &str,
        created: &str,
        (workflow, lease): (WorkflowObservationStore, Arc<WorkspaceLease>),
        may_write: impl Fn(&WorkspaceState, &SessionRegistry) -> Result<T, StoreError>,
    ) -> Result<(SqlWriter, T), StoreError> {
        let store = &self.writes.store;
        let (id, created) = (id.to_owned(), created.to_owned());
        let source = self.wait(store.capture_observation_source(id.clone(), created.clone()))?;
        let revocation = workflow.capture_sql_revocation(id, created);
        let mut files = Some(self.files(
            store.validate_observation_source(source.clone()),
            &workflow,
            &lease,
        )?);
        self.while_open(|ws, sessions| {
            let answer = may_write(ws, sessions)?;
            let admission = ObservationWriteAdmission {
                source: source.clone(),
                revocation: revocation.clone(),
            };
            let files = files.take().ok_or(StoreError::Conflict)?;
            Ok((files.admit_write(admission, &self.claim)?, answer))
        })
    }
}

fn open_files(
    ws: &WorkspaceState,
) -> Result<(WorkflowObservationStore, Arc<WorkspaceLease>), StoreError> {
    let lease = ws.lease.clone().ok_or(StoreError::Conflict)?;
    Ok((ws.workflow_observations.clone(), lease))
}

impl SessionWrites {
    /// Whether these writes belong to the workspace at `path`.
    pub(crate) fn is_at(&self, path: Option<&Path>) -> bool {
        path.is_some_and(|path| path == self.workspace.path)
    }

    fn runtime(&self) -> Result<tokio::runtime::Handle, StoreError> {
        tokio::runtime::Handle::try_current().map_err(|_| StoreError::Unavailable)
    }

    fn evidence_operation(&self) -> Result<Operation<'_>, StoreError> {
        Ok(Operation {
            writes: self,
            runtime: self.runtime()?,
            claim: FileClaim::new(),
        })
    }

    /// Saves what a running session showed or reported, one result for each item.
    /// `Missing` means that `may_record` no longer accepts the session.
    pub(crate) fn record_evidence(
        &self,
        id: &str,
        evidence: Vec<Evidence>,
        may_record: impl Fn(&SessionHandle) -> bool,
    ) -> Result<Vec<Result<RecordOutcome, WriteError>>, StoreError> {
        let operation = self.evidence_operation()?;
        let scan = ScanRequest::capture(operation.claim.deadline)?;
        let current = |sessions: &SessionRegistry| {
            let handle = sessions.get(id).filter(|handle| may_record(handle));
            Ok::<_, StoreError>(handle.ok_or(StoreError::Missing)?.info.created_at.clone())
        };
        let (created, files) =
            operation.while_open(|ws, sessions| Ok((current(sessions)?, open_files(ws)?)))?;
        // A deletion takes the same lane, so it cannot start in between.
        let _lane = operation.wait(self.turn(id))?;
        let (mut writer, ()) = operation.writer(id, &created, files, |_, sessions| {
            if current(sessions)? != created {
                return Err(StoreError::Missing);
            }
            Ok(())
        })?;
        let evidence = evidence
            .into_iter()
            .map(|item| (item.origin, item.key, item.candidate))
            .collect();
        let time_left = operation.time_left();
        let settled = |error: WriteError| match error {
            WriteError::Storage(StoreError::Expired) if time_left >= FAIR_READ => {
                WriteError::Storage(StoreError::TooLarge)
            }
            error => error,
        };
        match writer.persist_reported(scan, evidence) {
            Ok(saved) => Ok(saved
                .into_iter()
                .map(|saved| saved.map_err(settled))
                .collect()),
            Err(error) => Err(match settled(error) {
                WriteError::Storage(error) => error,
                WriteError::Candidate(_) => StoreError::Invalid("invalid evidence".into()),
            }),
        }
    }

    /// The accepted evidence of one session, running or ended, oldest first.
    pub(crate) fn read_evidence(&self, id: &str) -> Result<Vec<WorkflowObservation>, StoreError> {
        let operation = self.evidence_operation()?;
        let scan = ScanRequest::capture(operation.claim.deadline)?;
        let created = operation.wait(self.read_record(id))?.metadata.created_at;
        let (workflow, lease) = operation.while_open(|ws, _| open_files(ws))?;
        let source = operation.wait(
            self.store
                .capture_observation_source(id.to_owned(), created),
        )?;
        let mut files = operation.files(
            self.store.validate_observation_source(source.clone()),
            &workflow,
            &lease,
        )?;
        operation.while_open(|_, _| {
            files.admit(ObservationOpenAdmission { _private: () }, &operation.claim)
        })?;
        let time_left = operation.time_left();
        files
            .read_session(scan, &source)
            .map_err(|error| match error {
                StoreError::Expired if time_left >= FAIR_READ => StoreError::TooLarge,
                error => error,
            })
    }

    /// Counts again the evidence of these sessions, if any evidence changed since.
    pub(crate) fn refresh_evidence_counts(&self, ids: &[String]) {
        let workflow = {
            let workspace = self.state.workspace.lock().unwrap();
            let ws = workspace.as_ref().filter(|ws| self.owns(ws));
            ws.map(|ws| ws.workflow_observations.clone())
        };
        let Some(workflow) = workflow else { return };
        if ids.iter().all(|id| workflow.sql_count_is_current(id)) {
            return;
        }
        let Ok(change) = workflow.sql_change() else {
            return;
        };
        let mut counts = Vec::new();
        for id in ids {
            let count = match self.read_evidence(id) {
                Ok(evidence) => Some(evidence.len()),
                Err(StoreError::Missing) => Some(0),
                // For example, another operation uses the files. The counts stay as they
                // were, and the next call tries again. One wait is enough for this one.
                Err(error) if error.is_temporary() => break,
                Err(error) => {
                    tracing::debug!(session_id = %id, %error, "evidence could not be counted");
                    None
                }
            };
            counts.push((id.clone(), count));
        }
        workflow.set_sql_counts(ids, change, counts);
    }

    /// Removes repeated Peon hits, except those that `protected` names, one session at a
    /// time. Returns the removed IDs. A session that cannot be trimmed now is left for
    /// the next call.
    pub(crate) fn trim_evidence(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        protected: impl Fn(&WorkspaceState) -> Result<HashSet<String>, StoreError>,
    ) -> Result<Vec<String>, StoreError> {
        let mut removed = Vec::new();
        for id in self.redundant_sessions(&protected)? {
            match self.trim_session(&id, now, &protected) {
                Ok(ids) => removed.extend(ids),
                // Its session was deleted since, or the evidence never had one.
                Err(StoreError::Missing) => {}
                Err(error) => {
                    tracing::warn!(session_id = %id, %error, "repeated evidence was not trimmed");
                }
            }
        }
        Ok(removed)
    }

    fn redundant_sessions(
        &self,
        protected: impl Fn(&WorkspaceState) -> Result<HashSet<String>, StoreError>,
    ) -> Result<Vec<String>, StoreError> {
        let operation = self.evidence_operation()?;
        let scan = ScanRequest::capture(operation.claim.deadline)?;
        let ((workflow, lease), protected) =
            operation.while_open(|ws, _| Ok((open_files(ws)?, protected(ws)?)))?;
        let (files, epoch) = operation.workspace_files(&workflow, &lease)?;
        files.redundant_sessions(scan, &epoch, &self.workspace_hash(), &protected)
    }

    fn trim_session(
        &self,
        id: &str,
        now: chrono::DateTime<chrono::Utc>,
        protected: impl Fn(&WorkspaceState) -> Result<HashSet<String>, StoreError>,
    ) -> Result<Vec<String>, StoreError> {
        let operation = self.evidence_operation()?;
        let scan = ScanRequest::capture(operation.claim.deadline)?;
        let files = operation.while_open(|ws, _| open_files(ws))?;
        let _lane = operation.wait(self.turn(id))?;
        let created = operation.wait(self.read_record(id))?.metadata.created_at;
        // Asked again here: a recommendation accepted since the scan counts too.
        let (writer, protected) = operation.writer(id, &created, files, |ws, _| protected(ws))?;
        writer.trim(scan, &protected, now)
    }

    fn workspace_hash(&self) -> String {
        hex::encode(Sha256::digest(self.store.location().1.as_bytes()))
    }

    /// The workspace's newest evidence of sessions that still exist, oldest first.
    pub(crate) fn read_workspace_evidence(&self) -> Result<WorkspaceEvidence, StoreError> {
        let operation = self.evidence_operation()?;
        let scan = ScanRequest::capture(operation.claim.deadline)?;
        let (workflow, lease) = operation.while_open(|ws, _| open_files(ws))?;
        let removals = workflow.sql_removals()?;
        let (files, epoch) = operation.workspace_files(&workflow, &lease)?;
        let mut observations = files.read_workspace(scan, &epoch, &self.workspace_hash())?;
        drop(files);
        let ids: std::collections::BTreeSet<_> =
            observations.iter().map(|o| o.session_id.clone()).collect();
        let ids: Vec<_> = ids.into_iter().collect();
        let gone = self
            .runtime()?
            .block_on(missing_sessions(&self.store, &ids))?;
        observations.retain(|observation| !gone.contains(&observation.session_id));
        Ok(WorkspaceEvidence {
            observations,
            removals,
        })
    }
}

/// Evidence read without any application guard.
pub(crate) struct WorkspaceEvidence {
    pub(crate) observations: Vec<WorkflowObservation>,
    removals: u64,
}

impl WorkspaceEvidence {
    /// For a caller that holds the open workspace: whether no session's evidence was
    /// removed since. What cites it is then written before that session's deletion
    /// looks for citations.
    pub(crate) fn is_complete_for(&self, ws: &WorkspaceState) -> bool {
        matches!(ws.workflow_observations.sql_removals(), Ok(now) if now == self.removals)
    }
}
