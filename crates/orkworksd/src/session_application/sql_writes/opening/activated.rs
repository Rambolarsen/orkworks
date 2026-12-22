//! Opens a workspace already switched to SQLite and recovers what an earlier
//! process left behind. Compiled only for tests and the `sqlite-activation`
//! feature; packaged builds keep refusing such a workspace.
use super::*;
use crate::metadata::{
    internal_mutations::InternalMutation, lifecycle_mutations::LifecycleMutation,
    session_transactions::MetadataRevision,
};
use crate::session_application::{
    storage_unavailable, ActivatedStorage, WORKSPACE_OPEN_INTERRUPTED,
};
use crate::workflow_observations::{FileClaim, SqlCandidate, WorkflowObservationStore};
use std::collections::HashSet;

const CANDIDATE_PAGE: usize = 256;

/// Minted only after the current-workspace checks in `scrub_recommendations`.
pub(crate) struct RecommendationScrubAdmission {
    _private: (),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct OrphanRecovery {
    pub(crate) ended: usize,
    pub(crate) failed: usize,
}

/// `None` leaves the workspace to the JSON open path, which repeats the
/// evidence check under its lease. Nothing here changes the current workspace,
/// so any error keeps it open.
pub(crate) async fn prepare(
    state: &Arc<AppState>,
    identity: &WorkspaceIdentity,
    root: &Path,
) -> Result<Option<ActivatedStorage>, SessionError> {
    let path = identity.canonical_path().to_path_buf();
    if let Some(open) = already_open(state, &path) {
        return Ok(Some(open));
    }
    let evidence_root = root.to_path_buf();
    let format_1 =
        blocking(move || crate::session_store::require_no_cutover_evidence(&evidence_root).is_ok())
            .await?;
    if format_1 {
        return Ok(None);
    }
    let lease =
        SessionApplication::new(state.clone()).acquire_workspace_lease(identity, &path, root)?;
    let store = SessionStore::open_activated_workspace(
        root.to_path_buf(),
        path.to_string_lossy().into_owned(),
        lease.clone(),
    )
    .await
    .map(Arc::new)
    .map_err(|error| storage_unavailable(root, &error))?;
    match recover(state, &path, root, &lease, &store).await {
        Ok((workflow_observations, recommendation_store)) => Ok(Some(ActivatedStorage {
            store,
            workflow_observations,
            recommendation_store,
            lease,
            reused: false,
        })),
        Err(error) => {
            // Settle the worker so a retry can take the lease again.
            let _ = store.close().await;
            Err(error)
        }
    }
}

/// A second store would split the per-session write lanes, so reopening the
/// current workspace keeps its owners. Nothing can have been orphaned since.
fn already_open(state: &AppState, path: &Path) -> Option<ActivatedStorage> {
    let workspace = state.workspace.lock().unwrap();
    let ws = workspace.as_ref().filter(|ws| ws.path == path)?;
    Some(ActivatedStorage {
        store: ws.metadata.sql_store()?.clone(),
        workflow_observations: ws.workflow_observations.clone(),
        recommendation_store: ws.recommendation_store.clone(),
        lease: ws.lease.clone()?,
        reused: true,
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, SessionError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| WORKSPACE_OPEN_INTERRUPTED)
}

async fn recover(
    state: &Arc<AppState>,
    path: &Path,
    root: &Path,
    lease: &Arc<WorkspaceLease>,
    store: &Arc<SessionStore>,
) -> Result<(WorkflowObservationStore, RecommendationStore), SessionError> {
    let (check_root, workspace) = (root.to_path_buf(), path.to_string_lossy().into_owned());
    blocking(move || report_legacy_writes(&check_root, &workspace)).await?;

    let (owner_state, owner_path, owner_root, owner_lease) = (
        state.clone(),
        path.to_path_buf(),
        root.to_path_buf(),
        lease.clone(),
    );
    let owners = blocking(move || admit_files(&owner_state, &owner_path, &owner_root, owner_lease))
        .await?
        .map_err(|error| match error {
            StoreError::Busy | StoreError::Conflict => SessionError::Conflict,
            error => storage_unavailable(root, &error),
        })?;

    let orphans = end_orphaned_sessions(state, store)
        .await
        .map_err(|error| storage_unavailable(root, &error))?;
    if orphans != OrphanRecovery::default() {
        tracing::info!(
            ended = orphans.ended,
            failed = orphans.failed,
            "ended sessions left running by an earlier process"
        );
    }
    recover_images(root, store).await?;
    Ok(owners)
}

/// Changed JSON is never merged. It means something still writes the old files.
fn report_legacy_writes(root: &Path, workspace: &str) {
    match crate::session_store::detect_unexpected_legacy_writes(root, workspace) {
        Ok(found) if found.is_clean() => {}
        Ok(found) => tracing::warn!(
            path = %root.display(),
            changed = found.changed_or_added_paths.len(),
            missing = found.missing_paths.len(),
            first = ?found.changed_or_added_paths.first().or(found.missing_paths.first()),
            "old JSON session files changed after the switch to SQLite; the changes are ignored"
        ),
        Err(error) => tracing::warn!(
            path = %root.display(),
            ?error,
            "old JSON session files could not be checked for changes after the switch to SQLite"
        ),
    }
}

/// Takes the external files over from every legacy owner in this process.
fn admit_files(
    state: &AppState,
    path: &Path,
    root: &Path,
    lease: Arc<WorkspaceLease>,
) -> Result<(WorkflowObservationStore, RecommendationStore), StoreError> {
    std::fs::create_dir_all(root.join("workflow-observations"))?;
    let recommendations = RecommendationStore::bind_cleanup_recovery(root.into(), lease.clone())
        .and_then(|binding| binding.claim_sql_open())
        .map_err(opening_error)?;
    let mut observations = SqlCandidate::bind(root, &lease)?;
    observations.revalidate(root, &lease)?;
    let recommendations = {
        let _projection = state.projection_lock.lock().unwrap();
        let workspace = state.workspace.lock().unwrap();
        if workspace.as_ref().is_some_and(|ws| ws.path == path)
            || !recommendation_deliveries_in_flight_for_workspace(path).is_empty()
        {
            return Err(StoreError::Conflict);
        }
        observations.admit(ObservationOpenAdmission { _private: () }, &FileClaim::new())?;
        recommendations.admit_open(RecommendationOpenAdmission { _private: () })
    };
    Ok((observations.into_store(root)?, recommendations))
}

/// Ends sessions whose process is gone. The workspace is not current yet, so no
/// session can start in it between the read and the write; one that is still
/// running from an earlier visit is in the live map. A failed read is an error,
/// never "no sessions".
async fn end_orphaned_sessions(
    state: &AppState,
    store: &SessionStore,
) -> Result<OrphanRecovery, StoreError> {
    let mut candidates = Vec::new();
    let mut cursor = None;
    loop {
        let page = store
            .unresolved_lifecycle_candidates(cursor, CANDIDATE_PAGE)
            .await?;
        candidates.extend(
            page.candidates
                .into_iter()
                .filter(|candidate| metadata::is_orphan_candidate(&candidate.status)),
        );
        cursor = page.cursor;
        if !page.has_more {
            break;
        }
    }
    let live: HashSet<String> = state
        .sessions
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, handle)| handle.info.has_live_runtime())
        .map(|(id, _)| id.clone())
        .collect();
    let timestamp = iso_now();
    let mut recovery = OrphanRecovery::default();
    for candidate in candidates {
        if live.contains(&candidate.id) {
            continue;
        }
        let revision =
            MetadataRevision::try_from(candidate.revision).map_err(|_| StoreError::Corrupt)?;
        let ended = store
            .mutate_internal(
                candidate.id.clone(),
                candidate.created_at,
                Some(revision),
                InternalMutation::Lifecycle(LifecycleMutation::ReconcileOrphan {
                    timestamp: timestamp.clone(),
                }),
            )
            .await;
        match ended {
            Ok(_) => recovery.ended += 1,
            // As in the JSON path, one bad record does not block the workspace.
            Err(error) => {
                recovery.failed += 1;
                tracing::warn!(session_id = %candidate.id, %error, "session from an earlier process could not be ended");
            }
        }
    }
    Ok(recovery)
}

async fn recover_images(root: &Path, store: &Arc<SessionStore>) -> Result<(), SessionError> {
    #[cfg(unix)]
    {
        let (root, store) = (root.to_path_buf(), store.clone());
        let handle = tokio::runtime::Handle::current();
        let recovered = blocking(move || {
            crate::image_context::recover_with(&root, |id| {
                handle
                    .block_on(store.membership_batch(vec![id.into()], None))
                    .map(|found| !found.existing_ids.is_empty())
                    .map_err(std::io::Error::other)
            })
        })
        .await?;
        if let Err(error) = recovered {
            tracing::warn!(%error, "Image context recovery deferred");
        }
    }
    #[cfg(not(unix))]
    let _ = (root, store);
    Ok(())
}

/// After adoption: finish interrupted deletions, then drop recommendations that
/// cite sessions SQL no longer holds. A deletion journal and an ordinary one
/// each block the other owner, so deletions get a second turn after the scrub.
/// Anything unfinished stays pending for the next open.
pub(crate) async fn finish_startup(state: Arc<AppState>, store: Arc<SessionStore>) {
    let writes = match SessionWrites::bind(state, store) {
        Ok(writes) => writes,
        Err(error) => {
            tracing::warn!(%error, "workspace changed before startup cleanup");
            return;
        }
    };
    let mut deletions = writes.resume_pending_deletions().await;
    match writes.scrub_recommendations().await {
        Ok(removed) => {
            if removed > 0 {
                tracing::info!(removed, "removed recommendations citing deleted sessions");
            }
            if deletions.pending > 0 {
                let retried = writes.resume_pending_deletions().await;
                deletions.completed += retried.completed;
                deletions.pending = retried.pending;
                deletions
                    .preserved_worktrees
                    .extend(retried.preserved_worktrees);
                deletions.stopped = retried.stopped;
            }
        }
        Err(error) => tracing::warn!(%error, "recommendation cleanup deferred"),
    }
    // The deleted record was the only other place that named the kept worktree.
    for worktree in &deletions.preserved_worktrees {
        tracing::warn!(?worktree, "a deleted session's worktree was kept");
    }
    if deletions.completed + deletions.pending > 0 || deletions.stopped.is_some() {
        tracing::info!(
            completed = deletions.completed,
            pending = deletions.pending,
            stopped = ?deletions.stopped,
            "resumed interrupted session deletions"
        );
    }
}

impl SessionWrites {
    pub(crate) async fn scrub_recommendations(self: &Arc<Self>) -> Result<usize, StoreError> {
        let owner = self.clone();
        let handle = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let (recommendations, lease) = {
                let workspace = owner.state.workspace.lock().unwrap();
                let ws = workspace
                    .as_ref()
                    .filter(|ws| owner.workspace.matches(ws))
                    .ok_or(StoreError::Conflict)?;
                (
                    ws.recommendation_store.clone(),
                    ws.lease.clone().ok_or(StoreError::Conflict)?,
                )
            };
            let claim = recommendations
                .capture_cleanup()
                .bind(lease)
                .and_then(|binding| binding.claim_sql_open())
                .map_err(opening_error)?;
            let admission = {
                let _projection = owner.state.projection_lock.lock().unwrap();
                let workspace = owner.state.workspace.lock().unwrap();
                let current = workspace.as_ref().is_some_and(|ws| {
                    owner.workspace.matches(ws)
                        && recommendations.same_owner(&ws.recommendation_store)
                        && recommendation_deliveries_in_flight_for_workspace(&ws.path).is_empty()
                });
                if !current {
                    return Err(StoreError::Conflict);
                }
                RecommendationScrubAdmission { _private: () }
            };
            claim
                .scrub_missing_sessions(admission, |ids| {
                    handle
                        .block_on(owner.store.retained_membership(ids))
                        .map(|found| found.missing_ids)
                        .map_err(|error| RecommendationError::Io(std::io::Error::other(error)))
                })
                .map_err(|error| {
                    tracing::debug!(?error, "recommendation scrub refused");
                    opening_error(error)
                })
        })
        .await
        .map_err(|_| StoreError::Unavailable)?
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
