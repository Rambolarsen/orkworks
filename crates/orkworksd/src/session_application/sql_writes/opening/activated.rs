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
use crate::session_store::{
    InternalInventoryFilter, InternalInventoryQuery, InternalSessionState,
    RETAINED_MEMBERSHIP_MAX_IDS,
};
use crate::workflow_observations::{FileClaim, SqlCandidate, WorkflowObservationStore};
use std::collections::{BTreeMap, HashSet};

const CANDIDATE_PAGE: usize = 256;
const READ_ATTEMPTS: usize = 8;
/// Other opens queue behind these reads, so a stalled disk ends them early.
const READ_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Minted only after the current-workspace checks in `recover_recommendations`.
pub(crate) struct RecommendationRecoveryAdmission {
    _private: (),
}

/// A session recorded as running, at the revision that says so.
#[derive(Clone, Debug)]
pub(crate) struct OrphanCandidate {
    id: String,
    created_at: String,
    revision: MetadataRevision,
}

impl OrphanCandidate {
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}

/// One activated open at a time, plus each workspace's recovery task. JSON
/// opens queue on the projection fence, but a SQL open takes its lease before
/// that fence, so without this a repeated request would meet its own sidecar's
/// lease and report a foreign owner.
static OPENING: tokio::sync::Mutex<Recoveries> = tokio::sync::Mutex::const_new(BTreeMap::new());
type Recoveries = BTreeMap<PathBuf, tokio::task::JoinHandle<()>>;
const RECOVERY_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Covers a slow disk; other opens queue behind this one.
const PREPARE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) type Opening = tokio::sync::MutexGuard<'static, Recoveries>;

/// Recovery holds the lease and file claims of the workspace it works on, so a
/// new open of that workspace lets it finish first, for a bounded time.
pub(crate) async fn begin_opening(path: &Path) -> Opening {
    let mut opening = OPENING.lock().await;
    opening.retain(|_, recovery| !recovery.is_finished());
    if let Some(recovery) = opening.get_mut(path) {
        if tokio::time::timeout(RECOVERY_WAIT, recovery).await.is_ok() {
            opening.remove(path);
        }
    }
    opening
}

/// Runs after any recovery of this workspace that is still going, never beside
/// it. Another workspace's recovery shares nothing with it.
pub(crate) fn start_recovery(
    opening: &mut Opening,
    path: PathBuf,
    state: Arc<AppState>,
    store: Arc<SessionStore>,
    unsettled: Vec<OrphanCandidate>,
) {
    let previous = opening.remove(&path);
    let recovery = tokio::spawn(async move {
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        finish_startup(state, store, unsettled).await;
    });
    opening.insert(path, recovery);
}

pub(crate) fn is_current(state: &AppState, store: &Arc<SessionStore>) -> bool {
    let workspace = state.workspace.lock().unwrap();
    workspace
        .as_ref()
        .and_then(|ws| ws.metadata.sql_store())
        .is_some_and(|current| Arc::ptr_eq(current, store))
}

/// `None` leaves the workspace to the JSON open path, which repeats the
/// evidence check under its lease. Nothing here changes the current workspace,
/// so any error keeps it open.
pub(crate) async fn prepare(
    state: &Arc<AppState>,
    identity: &WorkspaceIdentity,
    root: &Path,
) -> Result<Option<ActivatedStorage>, SessionError> {
    prepare_within(PREPARE_WAIT, state, identity, root).await
}

/// Giving up drops the new store, which then closes itself. Sessions already
/// ended stay ended, so a retry has less to do.
async fn prepare_within(
    limit: std::time::Duration,
    state: &Arc<AppState>,
    identity: &WorkspaceIdentity,
    root: &Path,
) -> Result<Option<ActivatedStorage>, SessionError> {
    tokio::time::timeout(limit, prepare_owners(state, identity, root))
        .await
        .unwrap_or_else(|_| Err(refused(root, StoreError::Expired)))
}

async fn prepare_owners(
    state: &Arc<AppState>,
    identity: &WorkspaceIdentity,
    root: &Path,
) -> Result<Option<ActivatedStorage>, SessionError> {
    let path = identity.canonical_path().to_path_buf();
    if let Some(open) = already_open(state, &path).await? {
        return Ok(Some(open));
    }
    let evidence_root = root.to_path_buf();
    let format_1 =
        blocking(move || crate::session_store::require_no_cutover_evidence(&evidence_root).is_ok())
            .await?;
    if format_1 {
        return Ok(None);
    }
    let (opening_state, opening_path) = (state.clone(), path.clone());
    let given = root.to_path_buf();
    let (root, lease) = blocking(move || {
        // File cleanup refuses a directory reached through a link, so resolve
        // one before any owner captures the path.
        let root =
            std::fs::canonicalize(&given).map_err(|error| storage_unavailable(&given, &error))?;
        // Adoption revalidates the identity this open was requested with.
        let identity = WorkspaceIdentity::resolve(&opening_path)
            .map_err(|_| SessionError::BadRequest("workspace identity changed before adoption"))?;
        let lease = SessionApplication::new(opening_state).acquire_workspace_lease(
            &identity,
            &opening_path,
            &root,
        )?;
        Ok::<_, SessionError>((root, lease))
    })
    .await??;
    let root = root.as_path();
    let store = SessionStore::open_activated_workspace(
        root.to_path_buf(),
        path.to_string_lossy().into_owned(),
        lease.clone(),
    )
    .await
    .map(Arc::new)
    .map_err(|error| refused(root, error))?;
    match recover(state, &path, root, &lease, &store).await {
        Ok((workflow_observations, recommendation_store, unsettled)) => {
            // Hashes every old record, but only to log. Nothing waits for it.
            let (root, workspace) = store.location();
            let (root, workspace) = (root.to_path_buf(), workspace.to_owned());
            tokio::task::spawn_blocking(move || report_legacy_writes(&root, &workspace));
            Ok(Some(ActivatedStorage {
                store,
                workflow_observations,
                recommendation_store,
                lease,
                unsettled: Arc::new(std::sync::Mutex::new(unsettled)),
                reused: false,
            }))
        }
        Err(error) => {
            // Settle the worker so a retry can take the lease again.
            let _ = store.close_briefly().await;
            Err(error)
        }
    }
}

/// A second store would split the per-session write lanes, so reopening the
/// current workspace keeps its owners unless its store has stopped.
async fn already_open(
    state: &AppState,
    path: &Path,
) -> Result<Option<ActivatedStorage>, SessionError> {
    let mut open = {
        let workspace = state.workspace.lock().unwrap();
        let Some(ws) = workspace.as_ref().filter(|ws| ws.path == path) else {
            return Ok(None);
        };
        let (Some(store), Some(lease)) = (ws.metadata.sql_store(), &ws.lease) else {
            return Ok(None);
        };
        ActivatedStorage {
            store: store.clone(),
            workflow_observations: ws.workflow_observations.reissued(),
            recommendation_store: ws.recommendation_store.clone(),
            lease: lease.clone(),
            unsettled: Default::default(),
            reused: true,
        }
    };
    match orphan_candidates(&open.store).await {
        Ok(candidates) => open.unsettled = Arc::new(std::sync::Mutex::new(candidates)),
        Err(_) if open.store.is_closed() => {
            // Let the worker let go of the database before a new one takes over.
            if matches!(open.store.close_briefly().await, Err(StoreError::Busy)) {
                return Err(SessionError::Conflict);
            }
            return Ok(None);
        }
        Err(error) => tracing::warn!(%error, "orphaned sessions could not be read on reopen"),
    }
    Ok(Some(open))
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
) -> Result<
    (
        WorkflowObservationStore,
        RecommendationStore,
        Vec<OrphanCandidate>,
    ),
    SessionError,
> {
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
            error => refused(root, error),
        })?;

    // Not current yet, so no session can start here. One still running from an
    // earlier visit waits for adoption, which knows whether it is still alive.
    let live = live_sessions(state);
    let (mut unsettled, orphans): (Vec<_>, Vec<_>) = orphan_candidates(store)
        .await
        .map_err(|error| refused(root, error))?
        .into_iter()
        .partition(|candidate| live.contains(&candidate.id));
    unsettled.extend(end_orphans(store, orphans).await);
    recover_images(root, store).await?;
    Ok((owners.0, owners.1, unsettled))
}

/// Changed JSON is never merged. It means something still writes the old files.
fn report_legacy_writes(root: &Path, workspace: &str) {
    match crate::session_store::detect_unexpected_legacy_writes_while_open(root, workspace) {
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
        let still_in_use = workspace.as_ref().is_some_and(|ws| {
            ws.path == path
                && !ws
                    .metadata
                    .sql_store()
                    .is_some_and(|store| store.is_closed())
        });
        if still_in_use || !recommendation_deliveries_in_flight_for_workspace(path).is_empty() {
            return Err(StoreError::Conflict);
        }
        observations.admit(ObservationOpenAdmission { _private: () }, &FileClaim::new())?;
        recommendations.admit_open(RecommendationOpenAdmission { _private: () })
    };
    Ok((observations.into_store(root)?, recommendations))
}

/// Healthy storage that could not answer in time. `Conflict` is not listed: at
/// open it means the marker and the database disagree.
fn is_busy(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Busy | StoreError::QueueFull | StoreError::Expired
    )
}

/// A slow disk must not read as damage that needs recovery.
fn refused(root: &Path, error: StoreError) -> SessionError {
    if !is_busy(&error) {
        return storage_unavailable(root, &error);
    }
    tracing::warn!(path = %root.display(), %error, "workspace storage is busy");
    SessionError::Internal("workspace storage is busy; try again")
}

/// Multi-page reads refuse with `Conflict` when anything is written between two
/// pages. Live sessions write often, so start such a read over a few times.
async fn undisturbed<T, F: std::future::Future<Output = Result<T, StoreError>>>(
    mut read: impl FnMut() -> F,
) -> Result<T, StoreError> {
    let started = tokio::time::Instant::now();
    let mut pause = std::time::Duration::from_millis(10);
    for _ in 1..READ_ATTEMPTS {
        match read().await {
            Err(error)
                if (is_busy(&error) || matches!(error, StoreError::Conflict))
                    && started.elapsed() < READ_WAIT => {}
            settled => return settled,
        }
        // A full queue refuses at once, so give the worker time to drain it.
        tokio::time::sleep(pause).await;
        pause *= 2;
    }
    read().await
}

/// Every session recorded as running. A failed read is an error, never "no
/// sessions".
async fn orphan_candidates(store: &SessionStore) -> Result<Vec<OrphanCandidate>, StoreError> {
    undisturbed(|| scan_orphan_candidates(store)).await
}

async fn scan_orphan_candidates(store: &SessionStore) -> Result<Vec<OrphanCandidate>, StoreError> {
    let mut found = Vec::new();
    let mut add = |id, created_at, revision: String, status: &str| {
        if metadata::is_orphan_candidate(status) {
            found.push(OrphanCandidate {
                id,
                created_at,
                revision: revision.try_into().map_err(|_| StoreError::Corrupt)?,
            });
        }
        Ok::<_, StoreError>(())
    };
    let mut cursor = None;
    loop {
        let page = store
            .unresolved_lifecycle_candidates(cursor, CANDIDATE_PAGE)
            .await?;
        for row in page.candidates {
            add(row.id, row.created_at, row.revision, &row.status)?;
        }
        cursor = page.cursor;
        if !page.has_more {
            break;
        }
    }
    // An archived choice outlives a lifecycle that regressed to running, and
    // the unresolved query leaves archived rows out.
    let mut cursor = None;
    loop {
        let page = store
            .internal_inventory_page(InternalInventoryQuery {
                filter: InternalInventoryFilter::State(InternalSessionState::Archived),
                limit: CANDIDATE_PAGE,
                cursor,
            })
            .await?;
        for row in page.rows {
            add(row.id, row.created_at, row.revision, &row.status)?;
        }
        cursor = page.cursor;
        if !page.has_more {
            break;
        }
    }
    Ok(found)
}

fn live_sessions(state: &AppState) -> HashSet<String> {
    state
        .sessions
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, handle)| handle.info.has_live_runtime())
        .map(|(id, _)| id.clone())
        .collect()
}

/// Ends sessions whose process is gone and returns those it could not end. The
/// revision check drops a candidate that anything has written to since.
async fn end_orphans(store: &SessionStore, orphans: Vec<OrphanCandidate>) -> Vec<OrphanCandidate> {
    let timestamp = iso_now();
    let mut failed = Vec::new();
    let mut orphans = orphans.into_iter();
    while let Some(orphan) = orphans.next() {
        let ended = store
            .mutate_internal(
                orphan.id.clone(),
                orphan.created_at.clone(),
                Some(orphan.revision.clone()),
                InternalMutation::Lifecycle(LifecycleMutation::ReconcileOrphan {
                    timestamp: timestamp.clone(),
                }),
            )
            .await;
        // As in the JSON path, one bad record does not block the workspace.
        if let Err(error) = ended {
            tracing::warn!(session_id = %orphan.id, %error, "session from an earlier process could not be ended");
            failed.push(orphan);
            // Each further write would wait just as long.
            if is_busy(&error) {
                failed.extend(orphans);
                break;
            }
        }
    }
    failed
}

async fn recover_images(root: &Path, store: &Arc<SessionStore>) -> Result<(), SessionError> {
    #[cfg(unix)]
    {
        let (root, store) = (root.to_path_buf(), store.clone());
        let handle = tokio::runtime::Handle::current();
        // An abandoned open must let go of the store and its lease.
        let wanted = Arc::new(());
        let still_wanted = Arc::downgrade(&wanted);
        let recovered = blocking(move || {
            crate::image_context::recover_with(&root, |id| {
                if still_wanted.strong_count() == 0 {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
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

/// After adoption: end the sessions that died while the workspace was opening,
/// finish interrupted deletions, then recover recommendations. A deletion
/// journal and an ordinary one each block the other owner, so deletions get a
/// second turn afterwards. Anything unfinished stays pending for the next open.
async fn finish_startup(
    state: Arc<AppState>,
    store: Arc<SessionStore>,
    unsettled: Vec<OrphanCandidate>,
) {
    if !unsettled.is_empty() {
        end_orphans(&store, unsettled).await;
        state.updates.sessions_changed();
    }
    let writes = match SessionWrites::bind(state.clone(), store) {
        Ok(writes) => writes,
        Err(error) => {
            tracing::warn!(%error, "workspace changed before startup cleanup");
            return;
        }
    };
    let mut deletions = writes.resume_pending_deletions().await;
    match writes.recover_recommendations().await {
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
        Err(error) => tracing::warn!(%error, "recommendation recovery deferred"),
    }
    // The open has already answered, so clients may hold the older rows.
    state.updates.sessions_changed();
    state.updates.recommendations_changed();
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
    pub(crate) async fn recover_recommendations(self: &Arc<Self>) -> Result<usize, StoreError> {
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
            let (admission, live, in_flight) = {
                let _projection = owner.state.projection_lock.lock().unwrap();
                let workspace = owner.state.workspace.lock().unwrap();
                let current = workspace.as_ref().is_some_and(|ws| {
                    owner.workspace.matches(ws)
                        && recommendations.same_owner(&ws.recommendation_store)
                });
                if !current {
                    return Err(StoreError::Conflict);
                }
                (
                    RecommendationRecoveryAdmission { _private: () },
                    live_sessions(&owner.state),
                    recommendation_deliveries_in_flight_for_workspace(&owner.workspace.path),
                )
            };
            claim
                .recover_after_restart(admission, &live, &in_flight, iso_now(), |ids| {
                    // An id that could never name a session is missing, and must
                    // not fail the lookup for the others.
                    let (valid, malformed): (Vec<_>, Vec<_>) = ids
                        .into_iter()
                        .partition(|id| crate::session_store::valid_session_id(id));
                    let mut missing = HashSet::from_iter(malformed);
                    for ids in valid.chunks(RETAINED_MEMBERSHIP_MAX_IDS) {
                        let found = handle
                            .block_on(undisturbed(|| {
                                owner.store.retained_membership(ids.to_vec())
                            }))
                            .map_err(|error| {
                                RecommendationError::Io(std::io::Error::other(error))
                            })?;
                        missing.extend(found.missing_ids);
                    }
                    Ok(missing)
                })
                .map_err(|error| {
                    tracing::debug!(?error, "recommendation recovery refused");
                    opening_error(error)
                })
        })
        .await
        .map_err(|_| StoreError::Unavailable)?
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests;
