//! Captured close-first organization of one saved session. The caller checks the
//! action token against the capture; every step refuses if anything moved since.
use super::*;
use crate::managed_worktree::CleanupOutcome;
use crate::metadata::session_transactions::RevisionedSession;
use crate::runtime::session_runtime::{RuntimeCommand, RuntimeIdentity};
use crate::session_application::session_actions::{self, PreservedWorktreeNotice, SessionAction};
use crate::session_archive::{
    ManagedWorktreeCleanupStatus, ManagedWorktreeRecord, OrganizationProjection, OrganizationStore,
    Reservation, SessionState,
};
use crate::session_store::{
    archive_age_origin, delete_age_origin, EffectiveOrganizationView, ManualDeleteRequest,
    ManualDeleteWorktreeOutcome, OrganizationChange, OrganizationCompletion, OrganizationMutation,
    OrganizationMutationIntent, OrganizationRecord, RetentionQuery, RetentionRow, RetentionStage,
};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::time::{Duration, Instant};

type Control = tokio::sync::mpsc::Sender<RuntimeCommand>;
struct Runtime {
    identity: RuntimeIdentity,
    control: Control,
    created: String,
}
struct Memory {
    organization: Arc<OrganizationStore>,
    _lease: Option<Arc<WorkspaceLease>>,
    runtime: Option<Runtime>,
    key: String,
    has_pid: bool,
    closed: bool,
}
impl Memory {
    fn capture(ws: &WorkspaceState, h: Option<&crate::SessionHandle>, has_pid: bool) -> Self {
        Self {
            organization: ws.metadata.organization.clone(),
            _lease: ws.lease.clone(),
            runtime: h.map(|h| Runtime {
                identity: h.runtime.identity(),
                control: h.runtime.control_tx.clone(),
                created: h.info.created_at.clone(),
            }),
            key: session_actions::runtime_key(h),
            has_pid,
            closed: session_actions::runtime_closed(h, has_pid),
        }
    }
    fn matches(
        &self,
        ws: &WorkspaceState,
        h: Option<&crate::SessionHandle>,
        has_pid: bool,
        exact: bool,
    ) -> bool {
        Arc::ptr_eq(&self.organization, &ws.metadata.organization)
            && match (&self.runtime, h) {
                (None, None) => true,
                (Some(r), Some(h)) => {
                    r.identity == h.runtime.identity()
                        && r.control.same_channel(&h.runtime.control_tx)
                        && r.created == h.info.created_at
                }
                _ => false,
            }
            && (!exact
                || (self.key == session_actions::runtime_key(h)
                    && self.has_pid == has_pid
                    && self.closed == session_actions::runtime_closed(h, has_pid)))
    }
}
pub(crate) struct CapturedOrganization {
    owner: Arc<SessionWrites>,
    id: String,
    memory: Arc<Memory>,
    record: OrganizationRecord,
    created: String,
    view: EffectiveOrganizationView,
}
#[derive(Debug)]
pub(crate) struct OrganizationWrite {
    pub(crate) revision: String,
    pub(crate) outcome: Outcome,
}

/// The tombstone, its job and the worktree outcome committed. External cleanup
/// remains pending and this receipt carries no lease or authority to remove
/// payloads/evidence. A preserved worktree is still on disk and must be shown.
#[derive(Debug)]
pub(crate) struct DeletionAdmission {
    pub(crate) id: String,
    pub(crate) created_at: String,
    pub(crate) outcome: Outcome,
    pub(crate) preserved_worktree: Option<PreservedWorktreeNotice>,
}
struct ActionWrite {
    change: OrganizationChange,
    outcome: Outcome,
    preserved_worktree: Option<PreservedWorktreeNotice>,
}
/// Custody result of the clean-only removal, not yet recorded in SQL.
struct SettledWorktree {
    root: String,
    outcome: CleanupOutcome,
}
impl SettledWorktree {
    fn notice(&self) -> Option<PreservedWorktreeNotice> {
        self.outcome.note().map(|reason| PreservedWorktreeNotice {
            preserved_worktree_path: self.root.clone(),
            reason,
        })
    }
    fn recorded(&self) -> ManualDeleteWorktreeOutcome {
        let preserved_root = self.root.clone();
        match self.outcome.clone() {
            CleanupOutcome::Removed => ManualDeleteWorktreeOutcome::RemovedClean,
            CleanupOutcome::RetainedDirty { note } => ManualDeleteWorktreeOutcome::PreservedDirty {
                preserved_root,
                notice: note,
            },
            CleanupOutcome::RemovalFailed { note } => {
                ManualDeleteWorktreeOutcome::PreservedRemovalFailed {
                    preserved_root,
                    notice: note,
                }
            }
        }
    }
}

impl SessionWrites {
    fn organization_current<T>(
        &self,
        id: &str,
        captured: Option<&Memory>,
        exact: bool,
        apply: impl FnOnce(&WorkspaceState, Option<&mut crate::SessionHandle>, bool) -> T,
    ) -> Option<T> {
        self.organization_sessions(id, captured, exact, |ws, sessions, pids| {
            apply(ws, sessions.get_mut(id), pids.contains_key(id))
        })
    }
    /// The same original-owner check, for decisions that need the other live
    /// sessions or the map itself.
    fn organization_sessions<T>(
        &self,
        id: &str,
        captured: Option<&Memory>,
        exact: bool,
        apply: impl FnOnce(
            &WorkspaceState,
            &mut crate::session_registry::SessionRegistry,
            &HashMap<String, u32>,
        ) -> T,
    ) -> Option<T> {
        let _projection = self.state.projection_lock.lock().unwrap();
        let workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_ref()?;
        if !self.workspace.matches(ws) || !Arc::ptr_eq(&self.reader, &ws.metadata.session_reader())
        {
            return None;
        }
        let mut sessions = self.state.sessions.lock().unwrap();
        let h = sessions.get(id);
        let pids = self.state.session_pids.lock().unwrap();
        if h.is_some_and(|h| h.info.id != id)
            || captured.is_some_and(|m| !m.matches(ws, h, pids.contains_key(id), exact))
        {
            return None;
        }
        Some(apply(ws, &mut sessions, &pids))
    }
    /// Workflow admission must release its lane/candidate at the original
    /// deadline even while an application guard remains contended.
    fn organization_try_current<T>(
        &self,
        id: &str,
        captured: Option<&Memory>,
        exact: bool,
        apply: impl FnOnce(&WorkspaceState, Option<&mut crate::SessionHandle>, bool) -> T,
    ) -> Result<Option<T>, StoreError> {
        use super::observation_opening::try_observation_lock;
        let _projection = try_observation_lock(&self.state.projection_lock)?;
        let workspace = try_observation_lock(&self.state.workspace)?;
        let Some(ws) = workspace.as_ref() else {
            return Ok(None);
        };
        if !self.workspace.matches(ws) || !Arc::ptr_eq(&self.reader, &ws.metadata.session_reader())
        {
            return Ok(None);
        }
        let mut sessions = try_observation_lock(&self.state.sessions)?;
        let h = sessions.get_mut(id);
        let pids = try_observation_lock(&self.state.session_pids)?;
        let has_pid = pids.contains_key(id);
        if h.as_ref().is_some_and(|h| h.info.id != id)
            || captured.is_some_and(|m| !m.matches(ws, h.as_deref(), has_pid, exact))
        {
            return Ok(None);
        }
        Ok(Some(apply(ws, h, has_pid)))
    }
    async fn organization_access<T: Send + 'static>(
        self: &Arc<Self>,
        id: String,
        captured: Option<Arc<Memory>>,
        exact: bool,
        completion: Option<OrganizationCompletion>,
        apply: impl FnOnce(&WorkspaceState, Option<&mut crate::SessionHandle>, bool) -> T
            + Send
            + 'static,
    ) -> Result<Option<T>, StoreError> {
        let owner = self.clone();
        tokio::task::spawn_blocking(move || {
            let _completion = completion;
            owner.organization_current(&id, captured.as_deref(), exact, apply)
        })
        .await
        .map_err(|_| StoreError::Unavailable)
    }
    /// One page of sessions that the store thinks have expired: at most 100, after the
    /// row `after`. `CapturedOrganization::is_expired` decides about each.
    pub(crate) async fn retention_page(
        &self,
        stage: RetentionStage,
        cutoff: DateTime<Utc>,
        after: Option<RetentionRow>,
    ) -> Result<Vec<RetentionRow>, StoreError> {
        let query = RetentionQuery {
            stage,
            before: cutoff.timestamp_micros().saturating_add(1),
            after,
            limit: 100,
        };
        self.store.retention(query).await
    }
    pub(crate) async fn capture_organization(
        self: &Arc<Self>,
        id: String,
    ) -> Result<CapturedOrganization, StoreError> {
        let memory = Arc::new(
            self.organization_access(id.clone(), None, true, None, |ws, h, pid| {
                Memory::capture(ws, h.as_deref(), pid)
            })
            .await?
            .ok_or(StoreError::Conflict)?,
        );
        let record = self
            .store
            .organization_state(id.clone())
            .await?
            .ok_or(StoreError::Missing)?;
        let created = record.document["createdAt"]
            .as_str()
            .ok_or(StoreError::Corrupt)?
            .to_owned();
        if memory
            .runtime
            .as_ref()
            .is_some_and(|r| r.created != created)
        {
            return Err(StoreError::Conflict);
        }
        let view = self.organization(&id, &created, !memory.closed).await?;
        if view.revision.to_string() != record.organization_revision {
            return Err(StoreError::Conflict);
        }
        self.organization_access(id.clone(), Some(memory.clone()), true, None, |_, _, _| ())
            .await?
            .ok_or(StoreError::Conflict)?;
        Ok(CapturedOrganization {
            owner: self.clone(),
            id,
            memory,
            record,
            created,
            view,
        })
    }
}
impl CapturedOrganization {
    pub(crate) fn state(&self) -> SessionState {
        self.view.effective_state
    }
    /// The stored record this capture was taken from.
    pub(crate) fn record(&self) -> &OrganizationRecord {
        &self.record
    }
    /// Ended in the saved record and in memory.
    pub(crate) fn is_closed(&self) -> Result<bool, StoreError> {
        Ok(self.memory.closed && self.record.finalized()?)
    }
    pub(crate) fn worktree(&self) -> Option<&ManagedWorktreeRecord> {
        self.view.managed_worktree_custody.as_ref()
    }
    /// Another action or a worktree transfer holds the session.
    pub(crate) fn is_busy(&self) -> bool {
        self.view.transfer_blocked || self.memory.organization.pending(&self.id)
    }
    pub(crate) fn permits(&self, action: SessionAction) -> bool {
        match (action, self.state()) {
            (SessionAction::Favorite, _) => !self.view.favorited,
            (SessionAction::Unfavorite, _) => self.view.favorited,
            (
                SessionAction::Close | SessionAction::Archive | SessionAction::Delete,
                SessionState::Active,
            ) => self.memory.runtime.is_some() && self.record.state != "unknown",
            (SessionAction::Archive, SessionState::Closed)
            | (SessionAction::Restore, SessionState::Archived)
            | (SessionAction::Delete, SessionState::Closed | SessionState::Archived) => true,
            _ => false,
        }
    }
    /// Whether automatic archive or deletion may take this session, `age` after its
    /// time began. Anything unreadable or undecided protects it.
    pub(crate) fn is_expired(
        &self,
        stage: RetentionStage,
        now: DateTime<Utc>,
        age: chrono::Duration,
    ) -> Result<bool, StoreError> {
        if self.is_protected() || !self.is_closed()? {
            return Ok(false);
        }
        let origin = match stage {
            RetentionStage::Archive if self.state() == SessionState::Closed => {
                let last_activity = self.metadata()?.last_activity;
                let restored_at = self.view.restored_at.as_deref();
                archive_age_origin(&last_activity, restored_at, now).map(|(origin, _)| origin)
            }
            RetentionStage::Delete if self.state() == SessionState::Archived => {
                let worktree = self.worktree();
                if worktree.is_some_and(|w| w.cleanup_status.protects_from_deletion()) {
                    return Ok(false);
                }
                delete_age_origin(self.view.stored_archived_at.as_deref(), now)
            }
            _ => None,
        };
        Ok(origin.is_some_and(|origin| now.signed_duration_since(origin) >= age))
    }
    /// A favorite, or a session that something else is changing.
    pub(crate) fn is_protected(&self) -> bool {
        self.view.favorited || self.is_busy()
    }
    pub(crate) fn metadata(&self) -> Result<metadata::SessionMetadata, StoreError> {
        let record: RevisionedSession = serde_json::from_value(self.record.document.clone())?;
        Ok(record.metadata)
    }
    /// Runs memory-only work on the captured runtime, if it still is the session's.
    pub(crate) async fn with_runtime<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut crate::SessionHandle) -> T + Send + 'static,
    ) -> Result<T, StoreError> {
        let (id, memory) = (self.id.clone(), Some(self.memory.clone()));
        let done = self
            .owner
            .organization_access(id, memory, false, None, |_, handle, _| handle.map(work));
        done.await?.flatten().ok_or(StoreError::Conflict)
    }
    /// What the list shows for this capture, with its action token.
    pub(crate) fn projection(&self) -> OrganizationProjection {
        self.project(&self.view)
    }
    fn project(&self, view: &EffectiveOrganizationView) -> OrganizationProjection {
        let key = self.memory.key.clone().into();
        let organization = &self.memory.organization;
        let (mut projection, token) =
            organization.project_saved(&self.id, &self.created, key, Some(view));
        if let Some(token) = token {
            projection.session_action_token = Some(token.settle());
        }
        projection
    }
    /// Marks the session busy if the capture still holds.
    async fn reserve(&self) -> Result<Reservation, StoreError> {
        if self.view.transfer_blocked {
            return Err(StoreError::Conflict);
        }
        let id = self.id.clone();
        self.owner
            .organization_access(
                self.id.clone(),
                Some(self.memory.clone()),
                true,
                None,
                move |ws, _, _| ws.metadata.organization.reserve(&id),
            )
            .await?
            .flatten()
            .ok_or(StoreError::Conflict)
    }
    async fn save(&self, intent: OrganizationMutationIntent) -> Result<(), StoreError> {
        let mutation = self.mutation(intent)?;
        let saved = self.owner.store.apply_organization_mutation(mutation);
        saved.await.map(|_| ())
    }
    /// What the list shows after this capture's own change.
    async fn saved_projection(&self) -> Result<OrganizationProjection, StoreError> {
        let is_active = !self.memory.closed;
        let view = self.owner.organization(&self.id, &self.created, is_active);
        Ok(self.project(&view.await?))
    }
    fn mutation(
        &self,
        intent: OrganizationMutationIntent,
    ) -> Result<OrganizationMutation, StoreError> {
        Ok(OrganizationMutation {
            id: self.id.clone(),
            created_at: self.created.clone(),
            expected_revision: self.organization_revision()?,
            now: crate::workspace_runtime::iso_now(),
            intent,
        })
    }
    pub(crate) async fn set_favorited(
        self,
        favorited: bool,
    ) -> Result<OrganizationProjection, StoreError> {
        let reservation = self.reserve().await?;
        // The write may land after the caller left; the reservation, the lease and
        // the warning must follow it.
        let saved = tokio::spawn(async move {
            let _reservation = reservation;
            let intent = OrganizationMutationIntent::SetFavorited { favorited };
            self.save(intent).await?;
            let (id, memory) = (self.id.clone(), self.memory.clone());
            let published = self.owner.organization_access(
                id,
                Some(memory),
                false,
                None,
                move |_, handle, _| {
                    if let Some(handle) = handle.filter(|_| favorited) {
                        handle.runtime.clear_auto_archive_warning();
                    }
                },
            );
            if published.await?.is_some() {
                self.owner.state.updates.sessions_changed();
            }
            self.saved_projection().await
        });
        saved.await.map_err(|_| StoreError::Unavailable)?
    }
    /// Clean-only removal of a closed session's worktree. `None` leaves it alone
    /// because another session uses it.
    pub(crate) async fn remove_worktree(
        self,
    ) -> Result<Option<OrganizationProjection>, StoreError> {
        let worktree = self.worktree().cloned().ok_or(StoreError::Conflict)?;
        let reservation = self.reserve().await?;
        // Git removal cannot be undone, so its outcome is saved without the caller.
        let removed = tokio::spawn(async move {
            let _reservation = reservation;
            let Some(workspace) = self.free_worktree(&worktree).await? else {
                return Ok(None);
            };
            let outcome =
                crate::managed_worktree::inspect_and_remove_managed_worktree(&workspace, &worktree)
                    .await;
            let intent = OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                cleanup_status: outcome.status(),
                cleanup_note: outcome.note(),
            };
            self.save(intent).await?;
            if outcome == CleanupOutcome::Removed {
                release_root_claim_async(
                    self.memory.organization.clone(),
                    worktree.root.clone(),
                    self.id.clone(),
                )
                .await;
            }
            self.owner.state.updates.sessions_changed();
            self.saved_projection().await.map(Some)
        });
        removed.await.map_err(|_| StoreError::Unavailable)?
    }
    /// Stops the session and waits until its ending is saved.
    pub(crate) async fn close_with_timeout(self, wait: Duration) -> Result<(), StoreError> {
        let closed = self.execute(SessionAction::Close, wait, |_| true).await;
        closed.map(|_| ())
    }
    #[cfg(test)]
    pub(crate) async fn apply(
        self,
        action: SessionAction,
    ) -> Result<OrganizationWrite, StoreError> {
        self.apply_with_timeout(action, Duration::from_secs(15))
            .await
    }
    pub(crate) async fn apply_with_timeout(
        self,
        action: SessionAction,
        wait: Duration,
    ) -> Result<OrganizationWrite, StoreError> {
        if !matches!(action, SessionAction::Archive | SessionAction::Restore) {
            return Err(StoreError::Conflict);
        }
        self.organize(action, wait, |_| true).await
    }
    /// Stops and archives a running session if `may_stop` still holds for it at the
    /// moment of the stop.
    pub(crate) async fn archive_running(
        self,
        wait: Duration,
        may_stop: impl FnOnce(&crate::SessionHandle) -> bool + Send + 'static,
    ) -> Result<OrganizationWrite, StoreError> {
        if self.state() != SessionState::Active {
            return Err(StoreError::Conflict);
        }
        self.organize(SessionAction::Archive, wait, may_stop).await
    }
    async fn organize(
        self,
        action: SessionAction,
        wait: Duration,
        may_stop: impl FnOnce(&crate::SessionHandle) -> bool + Send + 'static,
    ) -> Result<OrganizationWrite, StoreError> {
        let result = self.execute(action, wait, may_stop).await?;
        match result.change {
            OrganizationChange::Revision(revision) => Ok(OrganizationWrite {
                revision,
                outcome: result.outcome,
            }),
            _ => Err(StoreError::Unavailable),
        }
    }
    #[cfg(test)]
    pub(crate) async fn begin_delete(self) -> Result<DeletionAdmission, StoreError> {
        self.begin_delete_with_timeout(Duration::from_secs(15))
            .await
    }
    pub(crate) async fn begin_delete_with_timeout(
        self,
        wait: Duration,
    ) -> Result<DeletionAdmission, StoreError> {
        let id = self.id.clone();
        let created_at = self.created.clone();
        let result = self.execute(SessionAction::Delete, wait, |_| true).await?;
        match result.change {
            OrganizationChange::DeletionAdmitted => Ok(DeletionAdmission {
                id,
                created_at,
                outcome: result.outcome,
                preserved_worktree: result.preserved_worktree,
            }),
            _ => Err(StoreError::Unavailable),
        }
    }
    async fn execute(
        self,
        action: SessionAction,
        wait: Duration,
        may_stop: impl FnOnce(&crate::SessionHandle) -> bool + Send + 'static,
    ) -> Result<ActionWrite, StoreError> {
        if self.view.transfer_blocked || !self.permits(action) {
            return Err(StoreError::Conflict);
        }
        // Re-read SQL outside guards before any stop signal. The original memory
        // snapshot is rechecked afterwards; replacement authority is never adopted.
        let current = self
            .owner
            .store
            .organization_state(self.id.clone())
            .await?
            .ok_or(StoreError::Missing)?;
        if current.document["createdAt"] != self.record.document["createdAt"]
            || current.organization_revision != self.record.organization_revision
            || current.state != self.record.state
        {
            return Err(StoreError::Conflict);
        }
        let active = self.state() == SessionState::Active;
        // Unreadable custody must refuse before the session is stopped.
        if settles_worktree(action) {
            self.worktree_custody().await?;
        }
        let id = self.id.clone();
        let (reservation, lease, stop) = self
            .owner
            .organization_access(
                self.id.clone(),
                Some(self.memory.clone()),
                true,
                None,
                move |ws, h, _| {
                    let lease = ws.lease.clone().ok_or(StoreError::Conflict)?;
                    let reservation = ws
                        .metadata
                        .organization
                        .reserve(&id)
                        .ok_or(StoreError::Conflict)?;
                    let stop = if active {
                        let handle = h.filter(|handle| may_stop(handle));
                        Some(
                            crate::runtime::session_runtime::CapturedRuntimeStop::capture(
                                handle.ok_or(StoreError::Conflict)?,
                            ),
                        )
                    } else {
                        None
                    };
                    Ok::<_, StoreError>((reservation, lease, stop))
                },
            )
            .await?
            .ok_or(StoreError::Conflict)??;
        let (reservation, lease) = if let Some(stop) = stop {
            let owner = self.owner.clone();
            let id = self.id.clone();
            let memory = self.memory.clone();
            tokio::task::spawn_blocking(move || {
                // The exact carrier may wait on its authority latch. Keep this
                // admitted stop and its resources outside every application guard.
                stop.close();
                owner
                    .organization_current(&id, Some(&memory), true, |_, h, _| {
                        stop.signal_current(h.ok_or(StoreError::Conflict)?)
                            .map_err(|_| StoreError::Conflict)
                    })
                    .ok_or(StoreError::Conflict)??;
                Ok::<_, StoreError>((reservation, lease))
            })
            .await
            .map_err(|_| StoreError::Unavailable)??
        } else {
            (reservation, lease)
        };
        let deadline = active.then(|| Instant::now() + wait);
        let (mut sent, received) = oneshot::channel();
        tokio::spawn(async move {
            let mut settled = None;
            let store = self.owner.store.clone();
            let org = self.memory.organization.clone();
            let id = self.id.clone();
            let had_protected_worktree = self
                .worktree()
                .is_some_and(|wt| wt.cleanup_status.protects_from_deletion());
            let (launch_cwd, binding_root) = self
                .metadata()
                .ok()
                .map(|meta| {
                    (
                        Some(meta.cwd),
                        meta.worktree_binding.map(|binding| binding.root),
                    )
                })
                .unwrap_or((None, None));
            let custody = self.mutation(OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                cleanup_status: ManagedWorktreeCleanupStatus::Removed,
                cleanup_note: None,
            });
            let result = self
                .finish(
                    action,
                    reservation,
                    lease,
                    deadline,
                    &mut settled,
                    &mut sent,
                )
                .await;
            let removed = settled
                .as_ref()
                .is_some_and(|settled| settled.outcome == CleanupOutcome::Removed);
            if result.is_ok() {
                if removed {
                    if let Some(settled) = settled.as_ref() {
                        release_root_claim_async(org.clone(), settled.root.clone(), id.clone())
                            .await;
                    }
                } else if action == SessionAction::Delete && !had_protected_worktree {
                    if let Some(cwd) = launch_cwd.as_ref() {
                        release_root_claim_async(org.clone(), cwd.clone(), id.clone()).await;
                    }
                    if let Some(root) = binding_root.as_ref() {
                        if launch_cwd.as_deref() != Some(root.as_str()) {
                            release_root_claim_async(org.clone(), root.clone(), id.clone()).await;
                        }
                    }
                }
            }
            if let (Err(error), true) = (&result, removed) {
                // The session stays, so its custody must not claim a directory
                // that is gone. The CAS refuses if anything else moved first.
                let recorded = match custody {
                    Ok(custody) => store.apply_organization_mutation(custody).await.is_ok(),
                    Err(_) => false,
                };
                if recorded {
                    if let Some(settled) = settled.as_ref() {
                        release_root_claim_async(org.clone(), settled.root.clone(), id.clone())
                            .await;
                    }
                }
                tracing::warn!(session_id=%id,?action,%error,recorded,"action refused after the managed worktree was removed");
            }
            let result = result.map(|write| ActionWrite {
                preserved_worktree: settled.as_ref().and_then(SettledWorktree::notice),
                ..write
            });
            let _ = sent.send(result);
        });
        received.await.map_err(|_| StoreError::Unavailable)?
    }
    async fn finish(
        self,
        action: SessionAction,
        reservation: Reservation,
        lease: Arc<WorkspaceLease>,
        mut close_deadline: Option<Instant>,
        settled: &mut Option<SettledWorktree>,
        sent: &mut oneshot::Sender<Result<ActionWrite, StoreError>>,
    ) -> Result<ActionWrite, StoreError> {
        loop {
            if sent.is_closed() || close_deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(StoreError::Expired);
            }
            let closed = self
                .owner
                .organization_access(
                    self.id.clone(),
                    Some(self.memory.clone()),
                    false,
                    None,
                    move |_, h, pid| session_actions::runtime_closed(h.as_deref(), pid),
                )
                .await?
                .ok_or(StoreError::Conflict)?;
            // Memory can end before its record does; the ending must be saved too.
            if closed && (close_deadline.is_none() || self.is_ending_saved().await?) {
                break;
            }
            let deadline = close_deadline.ok_or(StoreError::Conflict)?;
            tokio::select! { biased; _=sent.closed()=>return Err(StoreError::Expired),
            _=tokio::time::sleep(Duration::from_millis(25).min(deadline.saturating_duration_since(Instant::now())))=>{} }
        }
        if action == SessionAction::Close {
            self.owner.state.updates.sessions_changed();
            return Ok(ActionWrite {
                change: OrganizationChange::Revision(self.record.organization_revision),
                outcome: Outcome::Noop {
                    permanent_hold: false,
                },
                preserved_worktree: None,
            });
        }
        if settles_worktree(action) {
            *settled = self.settle_worktree().await?;
            if settled.is_some() {
                // The close already finished in time; Git time must not turn a
                // removed worktree into a refused delete.
                close_deadline = None;
            }
        }
        let prepared = if action == SessionAction::Delete {
            // Finalization legitimately advanced metadata revision. Capture the
            // latest canonical revision outside guards, preserving the original
            // creation/organization view. Any subsequent write conflicts in SQL.
            let current = self.current().await?;
            if current.organization_revision != self.record.organization_revision {
                return Err(StoreError::Conflict);
            }
            let record: RevisionedSession = serde_json::from_value(current.document)?;
            self.owner.store.prepare_delete(ManualDeleteRequest {
                id: self.id.clone(),
                created_at: self.created.clone(),
                expected_metadata_revision: record.revision.into(),
                expected_organization_revision: self.organization_revision()?,
                // Physical closure is proved again under the execution grant.
                runtime_active: false,
                now: crate::workspace_runtime::iso_now(),
                worktree_outcome: settled.as_ref().map(SettledWorktree::recorded),
            })?
        } else {
            let intent = if action == SessionAction::Archive {
                OrganizationMutationIntent::Archive {
                    cleanup: settled
                        .as_ref()
                        .map(|settled| (settled.outcome.status(), settled.outcome.note())),
                }
            } else {
                OrganizationMutationIntent::Restore
            };
            self.owner
                .store
                .prepare_organization(self.mutation(intent)?)?
        };
        // Git removal cannot be undone, so a lost caller no longer cancels.
        let committed = settled.is_some();
        let cancellation = prepared.cancellation();
        let deadline = close_deadline.map_or(prepared.deadline(), |d| d.min(prepared.deadline()));
        let lane = prepared.lane()?;
        #[cfg(test)]
        if let Some(ready) = self.owner.before_organization_lane.lock().unwrap().take() {
            let _ = ready.send(());
        }

        let lane = tokio::select! { biased; _=sent.closed(), if !committed=>return Err(StoreError::Expired),
        lane=tokio::time::timeout_at(deadline.into(),lane.lock_owned())=>lane.map_err(|_|StoreError::Expired)? };
        let resources =
            RuntimeWriteResources::new(lane, Some(lease)).with_organization(reservation);
        let (ticket, ready) = prepared.enqueue(resources)?;
        let mut finished = Box::pin(ticket.finish());
        let request = tokio::select! { biased; _=sent.closed(), if !committed=>return Err(StoreError::Expired),
        _=tokio::time::sleep_until(deadline.into())=>return Err(StoreError::Expired),
        completion=&mut finished=>return self.publish(completion?).await,
        ready=ready=>ready.map_err(|_|StoreError::Unavailable)? };
        let owner = self.owner.clone();
        let id = self.id.clone();
        let memory = self.memory.clone();
        let validation = async move {
            let grant = owner
                .organization_access(id, Some(memory), false, None, move |_, h, pid| {
                    if Instant::now() >= deadline {
                        return Err(StoreError::Expired);
                    }
                    if !session_actions::runtime_closed(h.as_deref(), pid) {
                        return Err(StoreError::Conflict);
                    }
                    request.grant()
                })
                .await;
            #[cfg(test)]
            if matches!(&grant, Ok(Some(Ok(_)))) {
                let gate = owner.after_organization_grant.lock().unwrap().take();
                if let Some((entered, release)) = gate {
                    let _ = entered.send(());
                    let _ = release.await;
                }
            }
            grant
        };
        let mut validation = Box::pin(validation);
        // Race the same atomic state as grant. Once cancellation/expiry loses,
        // drain validation: dropping its pending successful grant would reject
        // work that is already admitted but not yet delivered to this task.
        let mut observe_cancel = !committed;
        let mut observe_deadline = true;
        let grant = loop {
            tokio::select! { biased;
                completion=&mut finished=>return self.publish(completion?).await,
                grant=&mut validation=>break grant?.ok_or(StoreError::Conflict)??,
                _=sent.closed(), if observe_cancel=>{
                    observe_cancel=false;
                    if cancellation.cancel() { return Err(StoreError::Expired); }
                },
                _=tokio::time::sleep_until(deadline.into()), if observe_deadline=>{
                    observe_deadline=false;
                    if cancellation.cancel() { return Err(StoreError::Expired); }
                },
            }
        };
        // Application guards have been released by the blocking validation job.
        // Caller cancellation after the atomic grant cannot assert rollback.
        grant.execute()?;
        self.publish(finished.await?).await
    }
    async fn publish(self, completion: OrganizationCompletion) -> Result<ActionWrite, StoreError> {
        let change = completion.change.clone();
        let published = self
            .owner
            .organization_access(
                self.id,
                Some(self.memory),
                false,
                Some(completion),
                |_, mut h, pid| {
                    if let Some(h) = h.as_mut() {
                        h.runtime.clear_auto_archive_warning();
                    }
                    session_actions::runtime_closed(h.as_deref(), pid)
                },
            )
            .await
            .is_ok_and(|current| current == Some(true));
        if published {
            self.owner.state.updates.sessions_changed();
        }
        Ok(ActionWrite {
            change,
            outcome: if published {
                Outcome::Committed
            } else {
                Outcome::CommittedDetached
            },
            preserved_worktree: None,
        })
    }
    fn organization_revision(&self) -> Result<u64, StoreError> {
        self.record
            .organization_revision
            .parse()
            .map_err(|_| StoreError::Corrupt)
    }
    /// The session has been stopped, so a store that does not answer is asked again.
    async fn is_ending_saved(&self) -> Result<bool, StoreError> {
        match self.current().await {
            Ok(record) => record.finalized(),
            Err(StoreError::Conflict) => Err(StoreError::Conflict),
            Err(error) if error.is_temporary() => Ok(false),
            Err(error) => Err(error),
        }
    }
    /// The saved record of the captured session as it is now.
    async fn current(&self) -> Result<OrganizationRecord, StoreError> {
        let record = self.owner.store.organization_state(self.id.clone()).await?;
        let record = record.ok_or(StoreError::Missing)?;
        if record.document["createdAt"] != self.created.as_str() {
            return Err(StoreError::Conflict);
        }
        Ok(record)
    }
    /// The captured choice's managed worktree, unless it is already gone.
    async fn worktree_custody(&self) -> Result<Option<ManagedWorktreeRecord>, StoreError> {
        let view = self
            .owner
            .organization(&self.id, &self.created, false)
            .await?;
        if view.revision != self.organization_revision()? {
            return Err(StoreError::Conflict);
        }
        Ok(view
            .managed_worktree_custody
            .filter(|worktree| worktree.cleanup_status.protects_from_deletion()))
    }
    /// Run the existing clean-only removal for a closed session, off every guard
    /// and under the caller's reservation. Dirty or failed directories stay on
    /// disk and are reported; the delete itself continues.
    async fn settle_worktree(&self) -> Result<Option<SettledWorktree>, StoreError> {
        let Some(worktree) = self.worktree_custody().await? else {
            return Ok(None);
        };
        let outcome = match self.free_worktree(&worktree).await? {
            None => CleanupOutcome::RemovalFailed {
                note: "Another active session is currently using this managed worktree.".into(),
            },
            Some(workspace) => {
                crate::managed_worktree::inspect_and_remove_managed_worktree(&workspace, &worktree)
                    .await
            }
        };
        Ok(Some(SettledWorktree {
            root: worktree.root,
            outcome,
        }))
    }
    /// The workspace to remove a closed session's worktree from, or `None` while
    /// the worktree belongs to or is used by another session.
    async fn free_worktree(
        &self,
        worktree: &ManagedWorktreeRecord,
    ) -> Result<Option<PathBuf>, StoreError> {
        // SQL checks this again at admission, but Git removal cannot be undone.
        if !self.current().await?.finalized()?
            || self
                .owner
                .organization(&self.id, &self.created, false)
                .await?
                .transfer_blocked
        {
            return Err(StoreError::Conflict);
        }
        let owner = self.owner.clone();
        let id = self.id.clone();
        let memory = self.memory.clone();
        let root = worktree.root.clone();
        tokio::task::spawn_blocking(move || {
            owner.organization_sessions(&id, Some(&memory), false, |ws, sessions, pids| {
                if !session_actions::runtime_closed(sessions.get(&id), pids.contains_key(&id)) {
                    return Err(StoreError::Conflict);
                }
                let reported_cwds = owner.state.peon.reported_cwd.read().unwrap();
                let is_taken = !ws.metadata.organization.permits_directory(&root, &id)
                    || crate::managed_worktree::other_live_session_uses_worktree(
                        &id,
                        std::path::Path::new(&root),
                        sessions,
                        pids,
                        &reported_cwds,
                    );
                Ok((!is_taken).then(|| ws.path.clone()))
            })
        })
        .await
        .map_err(|_| StoreError::Unavailable)?
        .ok_or(StoreError::Conflict)?
    }
}

fn settles_worktree(action: SessionAction) -> bool {
    matches!(action, SessionAction::Archive | SessionAction::Delete)
}

async fn release_root_claim_async(org: Arc<OrganizationStore>, root: String, id: String) {
    let normalized = crate::session_location::normalize_windows_path(&root);
    let session_id = id.clone();
    let released = tokio::task::spawn_blocking(move || org.release_root(&normalized, &id)).await;
    match released {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(session_id = %session_id, %error, "failed to release worktree root claim");
        }
        Err(error) => {
            tracing::warn!(session_id = %session_id, %error, "worktree root claim release task failed");
        }
    }
}

#[path = "deletion.rs"]
mod deletion;

#[cfg(test)]
pub(crate) use deletion::trusted_cleanup_admission_fixture;
pub(crate) use deletion::{RecommendationCleanupAdmission, WorkflowCleanupAdmission};
