//! Writes that follow live session state: attention, prompts, input and labels.
//!
//! A write joins its session's lane when it is submitted, so writes keep the
//! order of their submission and callers never wait for the store. Once it owns
//! the lane it reads live state, which by then shows every earlier write, and
//! chooses its intent. It checks again when the store is ready to run, and
//! publishes only to the runtime it was submitted for.
//!
//! A write that needs the saved record, files or Git reads them once it owns the
//! lane, and is refused if the record changed since. A write that belongs to the
//! session rather than to one runtime (a title, a chosen plan) works the same
//! way for a session that has ended.
use super::*;
use crate::metadata::internal_mutations::Disposition;
use crate::metadata::session_storage::SessionStorage;
use crate::metadata::session_transactions::{MetadataRevision, RevisionedSession};
use crate::runtime::session_runtime::RuntimeIdentity;
use crate::session_store::{ExecutionGrant, ExecutionRequest, InternalCompletion};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Waiting writes across all sessions. The store has its own limit, but a write
/// reaches it only after it owns its lane.
const MAX_WAITING: usize = 256;
static WAITING: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(MAX_WAITING)));
/// Longer than two slow writes in a row, each with its reads and its store
/// deadline, so they do not fail the next one.
const LANE_WAIT: Duration = Duration::from_secs(12);
/// Much shorter than `LANE_WAIT`, so files or Git that stall do not fail the next
/// write.
const RESOLVE_WAIT: Duration = Duration::from_secs(3);

/// Sessions whose files or Git are being read. A read that ran out of time stays
/// here until it returns, and until then the session's other such writes fail at
/// once: they would only hold up the lane and another thread.
static RESOLVING: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashSet<(usize, String)>>,
> = std::sync::LazyLock::new(Default::default);
/// Keeps the store alive, so its address stays unique.
struct Resolving(Arc<SessionStore>, String);
impl Resolving {
    fn begin(store: &Arc<SessionStore>, id: &str) -> Option<Self> {
        let key = Self::key(store, id);
        let begun = RESOLVING.lock().unwrap().insert(key);
        begun.then(|| Self(store.clone(), id.to_owned()))
    }
    fn key(store: &Arc<SessionStore>, id: &str) -> (usize, String) {
        (Arc::as_ptr(store) as usize, id.to_owned())
    }
}
impl Drop for Resolving {
    fn drop(&mut self) {
        RESOLVING
            .lock()
            .unwrap()
            .remove(&Self::key(&self.0, &self.1));
    }
}

/// The current session, under the projection, transition, label, workspace and
/// session guards. No file or store work is allowed here.
pub(crate) struct View<'a> {
    pub(crate) state: &'a Arc<AppState>,
    pub(crate) organization: &'a Arc<crate::session_archive::OrganizationStore>,
    pub(crate) handle: &'a mut crate::SessionHandle,
    pub(crate) label_epoch: u64,
}

type Recheck<T> = Box<dyn FnOnce(&mut View<'_>) -> Result<(), T> + Send>;
type Publish<T> =
    Box<dyn FnOnce(&mut View<'_>, Option<&metadata::SessionMetadata>, &Disposition) -> T + Send>;
pub(crate) type Afterwards =
    Box<dyn FnOnce(&Arc<AppState>, &metadata::MetadataStore, &Saved<'_>) + Send>;

type Resolve<T> = Box<dyn FnOnce(&RevisionedSession) -> Result<InternalMutation, T> + Send>;

pub(crate) struct Saved<'a> {
    pub(crate) record: &'a metadata::SessionMetadata,
    pub(crate) revision: &'a MetadataRevision,
    pub(crate) disposition: &'a Disposition,
    pub(crate) published: bool,
}

pub(crate) struct Write<T> {
    pub(crate) intent: InternalMutation,
    /// A check that takes locks or reads files of its own. Runs without guards
    /// once the lane is reached, and before the store so it cannot stall it.
    pub(crate) admitted: Option<Box<dyn FnOnce() -> Result<(), T> + Send>>,
    /// Runs when the store is ready. An error withdraws the write.
    pub(crate) recheck: Recheck<T>,
    /// Gets `None` when the rule left the record unchanged.
    pub(crate) publish: Publish<T>,
    /// Runs after a saved record, without guards but still in the lane.
    pub(crate) afterwards: Option<Afterwards>,
}

/// A live write whose intent depends on the saved record.
pub(crate) struct Resolved<T> {
    /// Runs without guards and may read files and Git, for at most
    /// `RESOLVE_WAIT`. An error ends the write. It must change nothing itself,
    /// because it may finish after its write has failed.
    pub(crate) intent: Resolve<T>,
    pub(crate) recheck: Recheck<T>,
    pub(crate) publish: Publish<T>,
    pub(crate) afterwards: Option<Afterwards>,
}

pub(crate) enum Step<T> {
    Done(T),
    Write(Write<T>),
    Resolved(Resolved<T>),
}

/// The open workspace while a session write is shown, whether or not the session
/// is live.
pub(crate) struct SessionView<'a> {
    pub(crate) state: &'a Arc<AppState>,
    pub(crate) label_epoch: u64,
    pub(crate) handle: Option<&'a mut crate::SessionHandle>,
}

pub(crate) enum SessionIntent<T> {
    Ready(InternalMutation),
    /// As in `Resolved`.
    Resolve(Resolve<T>),
}

/// A write that belongs to the session, not to its current runtime.
pub(crate) struct SessionWrite<T> {
    pub(crate) intent: SessionIntent<T>,
    pub(crate) publish: Box<
        dyn FnOnce(&mut SessionView<'_>, Option<&metadata::SessionMetadata>, &Disposition) -> T
            + Send,
    >,
    pub(crate) afterwards: Option<Afterwards>,
}

enum Choice<T> {
    Ready(
        InternalMutation,
        Option<Box<dyn FnOnce() -> Result<(), T> + Send>>,
    ),
    Resolve(Resolve<T>),
}
type Granted<T> = Result<Result<ExecutionGrant, StoreError>, T>;
/// One write, with its guards bound to a runtime or to the session.
struct Planned<T> {
    choice: Choice<T>,
    /// The creation time of the live session, if the write needs one.
    created: Option<String>,
    lease: Option<Arc<WorkspaceLease>>,
    grant: Box<
        dyn FnOnce(&SessionWrites, Instant, ExecutionRequest) -> Result<Granted<T>, WriteFailure>
            + Send,
    >,
    show: Box<
        dyn FnOnce(
                &SessionWrites,
                Option<&metadata::SessionMetadata>,
                &Disposition,
            ) -> Result<T, WriteFailure>
            + Send,
    >,
    afterwards: Option<Afterwards>,
}

#[derive(Debug)]
pub(crate) enum WriteFailure {
    /// The workspace, or the runtime of a live write, was replaced first.
    /// Nothing was saved.
    Superseded,
    /// Saved, but the session it belongs to is no longer live.
    Detached,
    Store(StoreError),
}
impl From<StoreError> for WriteFailure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Dropping a ticket withdraws a write the store has not started.
#[must_use]
pub(crate) struct Ticket<T> {
    result: oneshot::Receiver<Result<T, WriteFailure>>,
    detached: Arc<AtomicBool>,
}
impl<T> Ticket<T> {
    /// Lets the write finish on its own. Failures are logged by the owner.
    pub(crate) fn detach(self) {
        self.detached.store(true, Ordering::Release);
    }
    /// For a write that turned out not to be needed.
    pub(crate) fn settled(value: T) -> Self {
        let (result, received) = oneshot::channel();
        let _ = result.send(Ok(value));
        Self {
            result: received,
            detached: Arc::new(AtomicBool::new(false)),
        }
    }
    pub(crate) async fn finish(self) -> Result<T, WriteFailure> {
        self.result
            .await
            .unwrap_or(Err(WriteFailure::Store(StoreError::Unavailable)))
    }
    /// Only for a blocking thread that holds no application guard.
    pub(crate) fn wait(self) -> Result<T, WriteFailure> {
        self.result
            .blocking_recv()
            .unwrap_or(Err(WriteFailure::Store(StoreError::Unavailable)))
    }
}

pub(crate) type LaneGuard = tokio::sync::OwnedMutexGuard<()>;
enum Place {
    Owned(LaneGuard),
    Queued(std::pin::Pin<Box<dyn Future<Output = LaneGuard> + Send>>),
}

/// A place in the order in which a session's branch documents are written. Taken
/// in the lane, so documents follow the order of their records, and used after
/// the lane is free, so files that stall hold up only other documents.
pub(crate) struct DocumentTurn(Place);
impl DocumentTurn {
    /// Only for a blocking thread that holds no application guard.
    pub(crate) fn run<R>(self, write: impl FnOnce() -> R) -> Result<R, StoreError> {
        let _turn = match self.0 {
            Place::Owned(turn) => turn,
            Place::Queued(queued) => tokio::runtime::Handle::try_current()
                .map_err(|_| StoreError::Unavailable)?
                .block_on(queued),
        };
        Ok(write())
    }
}

struct Submission<T> {
    owner: Arc<SessionWrites>,
    id: String,
    result: oneshot::Sender<Result<T, WriteFailure>>,
    detached: Arc<AtomicBool>,
}

impl SessionWrites {
    /// `None` unless this workspace keeps its sessions in SQLite.
    pub(crate) fn for_workspace(state: &Arc<AppState>, ws: &WorkspaceState) -> Option<Arc<Self>> {
        let store = ws.metadata.sql_store()?.clone();
        Self::from_workspace(state.clone(), ws, store).ok()
    }

    /// The session's lane, once every write accepted before this call is done.
    pub(crate) async fn turn(&self, id: &str) -> Result<LaneGuard, StoreError> {
        Ok(match take_place(self.store.session_lane(id)?) {
            Place::Owned(lane) => lane,
            Place::Queued(queued) => queued.await,
        })
    }

    /// The lane, if no other write holds it.
    pub(crate) fn try_turn(&self, id: &str) -> Option<LaneGuard> {
        self.store.session_lane(id).ok()?.try_lock_owned().ok()
    }

    /// Saves one change for a caller that owns the session's lane. The resources
    /// stay held until the completion is dropped.
    pub(crate) async fn save_in_turn(
        &self,
        record: &RevisionedSession,
        intent: InternalMutation,
        resources: RuntimeWriteResources,
    ) -> Result<InternalCompletion, StoreError> {
        let prepared = self.store.prepare_internal_owned(
            record.metadata.id.clone(),
            record.metadata.created_at.clone(),
            Some(record.revision.clone()),
            None,
            intent,
        )?;
        let (ticket, ready) = prepared.enqueue(resources)?;
        let mut finished = Box::pin(ticket.finish());
        tokio::select! {
            biased;
            completion = &mut finished => return completion,
            request = ready => {
                if let Ok(grant) = request.map_err(|_| StoreError::Expired).and_then(|r| r.grant()) {
                    let _ = grant.execute();
                }
            }
        }
        finished.await
    }

    /// Only while the caller owns the session's lane.
    pub(crate) fn document_turn(&self, id: &str) -> Result<DocumentTurn, StoreError> {
        // No session ID contains a colon.
        let lane = self.store.session_lane(&format!("documents:{id}"))?;
        Ok(DocumentTurn(take_place(lane)))
    }

    /// Whether an earlier write still owns or waits for this session's lane.
    pub(crate) fn is_writing(&self, id: &str) -> bool {
        self.store
            .session_lane(id)
            .is_ok_and(|lane| lane.try_lock().is_err())
    }

    /// Keystrokes that probably change nothing use only half of the places, so
    /// they cannot crowd out submitted lines and tool reports.
    pub(crate) fn has_spare_places(&self) -> bool {
        WAITING.available_permits() > MAX_WAITING / 2
    }

    pub(crate) fn submit<T: Send + 'static>(
        self: &Arc<Self>,
        id: &str,
        runtime: RuntimeIdentity,
        build: impl FnOnce(&mut View<'_>) -> Step<T> + Send + 'static,
    ) -> Ticket<T> {
        self.enqueue(id, move |owner, id, until| {
            owner.plan_live(id, runtime, until, build)
        })
    }

    pub(crate) fn submit_for_session<T: Send + 'static>(
        self: &Arc<Self>,
        id: &str,
        write: SessionWrite<T>,
    ) -> Ticket<T> {
        self.enqueue(id, move |owner, id, _| {
            owner.plan_for_session(id, write).map(Ok)
        })
    }

    fn plan_live<T: Send + 'static>(
        &self,
        id: &str,
        runtime: RuntimeIdentity,
        until: Instant,
        build: impl FnOnce(&mut View<'_>) -> Step<T>,
    ) -> Result<Result<Planned<T>, T>, WriteFailure> {
        let (step, created, lease) = self.live_view(id, &runtime, Some(until), |ws, view| {
            (
                build(view),
                view.handle.info.created_at.clone(),
                ws.lease.clone(),
            )
        })?;
        let (choice, recheck, publish, afterwards) = match step {
            Step::Done(value) => return Ok(Err(value)),
            Step::Write(write) => (
                Choice::Ready(write.intent, write.admitted),
                write.recheck,
                write.publish,
                write.afterwards,
            ),
            Step::Resolved(write) => (
                Choice::Resolve(write.intent),
                write.recheck,
                write.publish,
                write.afterwards,
            ),
        };
        let (checked, shown) = ((id.to_owned(), runtime.clone()), (id.to_owned(), runtime));
        Ok(Ok(Planned {
            choice,
            created: Some(created),
            lease,
            grant: Box::new(move |owner, deadline, request| {
                let (id, runtime) = checked;
                owner.live_view(&id, &runtime, Some(deadline), |_, view| {
                    recheck(view).map(|()| request.grant())
                })
            }),
            show: Box::new(move |owner, record, disposition| {
                let (id, runtime) = shown;
                owner.live_view(&id, &runtime, None, |_, view| {
                    publish(view, record, disposition)
                })
            }),
            afterwards,
        }))
    }

    fn plan_for_session<T: Send + 'static>(
        &self,
        id: &str,
        write: SessionWrite<T>,
    ) -> Result<Planned<T>, WriteFailure> {
        let lease = self.with_workspace(|ws| ws.lease.clone())?;
        let (id, publish) = (id.to_owned(), write.publish);
        Ok(Planned {
            choice: match write.intent {
                SessionIntent::Ready(intent) => Choice::Ready(intent, None),
                SessionIntent::Resolve(resolve) => Choice::Resolve(resolve),
            },
            created: None,
            lease,
            grant: Box::new(|owner, _, request| owner.with_workspace(|_| Ok(request.grant()))),
            show: Box::new(move |owner, record, disposition| {
                // Delayed label work holds these epochs before the workspace.
                let label_epochs = owner.state.peon.label_epochs.read().unwrap();
                let label_epoch = label_epochs.get(&id).copied().unwrap_or(0);
                owner.with_workspace(|_| {
                    let mut sessions = owner.state.sessions.lock().unwrap();
                    publish(
                        &mut SessionView {
                            state: &owner.state,
                            label_epoch,
                            handle: sessions.get_mut(&id),
                        },
                        record,
                        disposition,
                    )
                })
            }),
            afterwards: write.afterwards,
        })
    }

    /// Runs only while the workspace these writes belong to is still open.
    pub(crate) fn with_workspace<R>(
        &self,
        apply: impl FnOnce(&WorkspaceState) -> R,
    ) -> Result<R, WriteFailure> {
        let workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().ok_or(WriteFailure::Superseded)?;
        if !self.owns_workspace(ws) {
            return Err(WriteFailure::Superseded);
        }
        Ok(apply(ws))
    }

    /// Whether this runtime is still its session's running one.
    pub(crate) fn is_live(&self, id: &str, runtime: &RuntimeIdentity) -> bool {
        self.with_workspace(|_| {
            let sessions = self.state.sessions.lock().unwrap();
            sessions.get(id).is_some_and(|handle| {
                handle.runtime.identity() == *runtime && handle.info.lifecycle == "alive"
            })
        })
        .unwrap_or(false)
    }

    /// Reopening the same workspace replaces its metadata object but keeps the
    /// store, the lease and the live sessions.
    fn owns_workspace(&self, ws: &WorkspaceState) -> bool {
        let store = ws.metadata.sql_store();
        store.is_some_and(|store| Arc::ptr_eq(store, &self.store)) && self.workspace.matches(ws)
    }

    /// The saved record, normalized as every rule sees it.
    pub(crate) async fn read_record(&self, id: &str) -> Result<RevisionedSession, StoreError> {
        let document = self.store.get(id.to_owned()).await?;
        let mut record: RevisionedSession =
            serde_json::from_value(document.ok_or(StoreError::Missing)?)?;
        record.metadata = metadata::normalize_session_metadata(record.metadata);
        Ok(record)
    }

    /// The event files of this workspace, which stay files in SQL.
    pub(crate) fn events(&self) -> metadata::MetadataStore {
        metadata::MetadataStore::with_storage(self.store.location().0, SessionStorage::ActivatedSql)
    }

    /// Only for a blocking thread that holds no application guard.
    pub(crate) fn record(&self, id: &str) -> Result<RevisionedSession, StoreError> {
        tokio::runtime::Handle::try_current()
            .map_err(|_| StoreError::Unavailable)?
            .block_on(self.read_record(id))
    }

    pub(crate) async fn create_record(
        &self,
        record: &metadata::SessionMetadata,
        worktree: Option<crate::session_archive::ManagedWorktreeRecord>,
    ) -> Result<(), StoreError> {
        let record = serde_json::to_value(record)?;
        match worktree {
            Some(worktree) => self.store.create_with_worktree(record, worktree).await,
            None => self.store.create(record).await,
        }
    }

    pub(crate) async fn organization(
        &self,
        id: &str,
        created: &str,
        runtime_active: bool,
    ) -> Result<crate::session_store::EffectiveOrganizationView, StoreError> {
        let lookup =
            self.store
                .effective_organization(id.to_owned(), created.to_owned(), runtime_active);
        match lookup.await? {
            crate::session_store::EffectiveOrganizationLookup::Known(view) => Ok(view),
            crate::session_store::EffectiveOrganizationLookup::SessionMissing => {
                Err(StoreError::Missing)
            }
        }
    }

    /// Records what became of an owned worktree.
    pub(crate) async fn record_worktree_cleanup(
        &self,
        id: &str,
        created: &str,
        cleanup_status: crate::session_archive::ManagedWorktreeCleanupStatus,
        cleanup_note: Option<String>,
    ) -> Result<(), StoreError> {
        let expected_revision = self.organization(id, created, false).await?.revision;
        let change = crate::session_store::OrganizationMutation {
            id: id.to_owned(),
            created_at: created.to_owned(),
            expected_revision,
            now: iso_now(),
            intent:
                crate::session_store::OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                    cleanup_status,
                    cleanup_note,
                },
        };
        self.store.apply_organization_mutation(change).await?;
        Ok(())
    }

    /// Persists reconciled harness hook notes/files for a managed worktree,
    /// including while a transferred successor holds its startup fence.
    pub(crate) async fn update_managed_worktree_hooks(
        &self,
        id: &str,
        created_at: &str,
        worktree: crate::session_archive::ManagedWorktreeRecord,
    ) -> Result<(), StoreError> {
        let expected_revision = self.organization(id, created_at, true).await?.revision;
        let change = crate::session_store::OrganizationMutation {
            id: id.to_owned(),
            created_at: created_at.to_owned(),
            expected_revision,
            now: iso_now(),
            intent: crate::session_store::OrganizationMutationIntent::UpdateManagedWorktreeHooks {
                worktree,
            },
        };
        self.store.apply_organization_mutation(change).await?;
        Ok(())
    }

    /// Checks whether another session in this SQLite workspace owns a protected
    /// managed worktree at `canonical_root`.
    pub(crate) async fn has_competing_managed_worktree(
        &self,
        exclude_session_id: &str,
        canonical_root: &std::path::Path,
    ) -> Result<bool, StoreError> {
        self.store
            .has_competing_managed_worktree(exclude_session_id, canonical_root)
            .await
    }

    /// Atomically admits a SQLite worktree transfer using the worker's
    /// `ExecutionRequest`/`ExecutionGrant` handshake so runtime currentness is
    /// rechecked under short locks without holding locks across `.await`.
    pub(crate) async fn admit_worktree_transfer<F>(
        &self,
        params: crate::session_store::SqlWorktreeTransferAdmission,
        resources: RuntimeWriteResources,
        authorize: F,
    ) -> Result<(), StoreError>
    where
        F: FnOnce(ExecutionRequest) -> Result<ExecutionGrant, StoreError> + Send + 'static,
    {
        let prepared = self.store.prepare_worktree_transfer(params)?;
        let _cancellation = prepared.cancellation();
        let (ticket, ready) = prepared.enqueue(resources)?;
        let mut finished = Box::pin(ticket.finish());
        let request = tokio::select! {
            biased;
            completion = &mut finished => return completion,
            request = ready => request.map_err(|_| StoreError::Unavailable)?,
        };
        // Execute the grant immediately inside the same blocking closure once
        // `authorize` returns (after dropping all local lock guards) so there
        // is no `.await` cancellation window between `grant()` and `execute()`.
        let mut granting = Box::pin(tokio::task::spawn_blocking(move || {
            let grant = authorize(request)?;
            grant.execute()
        }));
        let executed = tokio::select! {
            biased;
            completion = &mut finished => {
                let _ = granting.await;
                return completion;
            }
            granted = &mut granting => match granted {
                Ok(result) => result,
                Err(_) => {
                    let _ = finished.await;
                    return Err(StoreError::Unavailable);
                }
            },
        };
        match executed {
            Ok(()) => finished.await,
            Err(err) => {
                // Wait for the worker to process the rejection and release
                // `RuntimeWriteResources` before returning control to the caller.
                let _ = finished.await;
                Err(err)
            }
        }
    }

    /// Removes only the successor's startup fence after confirmed PTY launch.
    pub(crate) async fn finish_worktree_transfer(
        &self,
        successor_id: &str,
    ) -> Result<(), StoreError> {
        self.store.finish_worktree_transfer(successor_id).await
    }

    /// Whether this is still the open workspace's store.
    pub(crate) fn is_open(&self) -> bool {
        let workspace = self.state.workspace.lock().unwrap();
        workspace.as_ref().is_some_and(|ws| self.owns(ws))
    }

    pub(crate) fn owns(&self, ws: &WorkspaceState) -> bool {
        self.owns_workspace(ws)
    }

    /// The effective organization view for a session. Only for a blocking
    /// thread that holds no application guard.
    pub(crate) fn organization_blocking(
        &self,
        id: &str,
        created: &str,
    ) -> Result<crate::session_store::EffectiveOrganizationView, StoreError> {
        let lookup = self
            .store
            .effective_organization(id.to_owned(), created.to_owned(), true);
        let lookup = tokio::runtime::Handle::try_current()
            .map_err(|_| StoreError::Unavailable)?
            .block_on(lookup)?;
        match lookup {
            crate::session_store::EffectiveOrganizationLookup::Known(view) => Ok(view),
            crate::session_store::EffectiveOrganizationLookup::SessionMissing => {
                Err(StoreError::Missing)
            }
        }
    }

    /// The managed worktree OrkWorks created for a session. Only for a blocking
    /// thread that holds no application guard.
    pub(crate) fn managed_worktree(
        &self,
        id: &str,
        created: &str,
    ) -> Result<Option<crate::session_archive::ManagedWorktreeRecord>, StoreError> {
        Ok(self
            .organization_blocking(id, created)?
            .managed_worktree_custody)
    }

    fn enqueue<T: Send + 'static>(
        self: &Arc<Self>,
        id: &str,
        plan: impl FnOnce(&SessionWrites, &str, Instant) -> Result<Result<Planned<T>, T>, WriteFailure>
            + Send
            + 'static,
    ) -> Ticket<T> {
        let (result, received) = oneshot::channel();
        let detached = Arc::new(AtomicBool::new(false));
        let ticket = Ticket {
            result: received,
            detached: detached.clone(),
        };
        let admitted = (|| {
            let tasks =
                tokio::runtime::Handle::try_current().map_err(|_| StoreError::Unavailable)?;
            let slot = WAITING
                .clone()
                .try_acquire_owned()
                .map_err(|_| StoreError::QueueFull)?;
            Ok::<_, StoreError>((tasks, slot, take_place(self.store.session_lane(id)?)))
        })();
        let (tasks, slot, place) = match admitted {
            Ok(admitted) => admitted,
            Err(error) => {
                tracing::warn!(session_id = %id, %error, "session write was not accepted");
                let _ = result.send(Err(error.into()));
                return ticket;
            }
        };
        let submission = Submission {
            owner: self.clone(),
            id: id.to_owned(),
            result,
            detached,
        };
        tasks.spawn(async move {
            let _slot = slot;
            submission.run(place, plan).await;
        });
        ticket
    }

    fn live_view<R>(
        &self,
        id: &str,
        runtime: &RuntimeIdentity,
        until: Option<Instant>,
        apply: impl FnOnce(&WorkspaceState, &mut View<'_>) -> R,
    ) -> Result<R, WriteFailure> {
        // Prompt writers hold the transition lock while they wait for others, so
        // it is never waited for while holding the projection.
        let (_projection, _transition) = loop {
            let projection = self.state.projection_lock.lock().unwrap();
            match self.state.prompt_transition_lock.try_lock() {
                Ok(transition) => break (projection, transition),
                Err(std::sync::TryLockError::Poisoned(error)) => panic!("{error}"),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            drop(projection);
            if until.is_some_and(|until| Instant::now() >= until) {
                return Err(StoreError::Expired.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let epochs = self.state.peon.label_epochs.read().unwrap();
        let label_epoch = epochs.get(id).copied().unwrap_or(0);
        let workspace = self.state.workspace.lock().unwrap();
        let ws = workspace.as_ref().ok_or(WriteFailure::Superseded)?;
        if !self.owns_workspace(ws) {
            return Err(WriteFailure::Superseded);
        }
        let mut sessions = self.state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).ok_or(WriteFailure::Superseded)?;
        // A line can be accepted while the tool still starts.
        let running = matches!(handle.info.lifecycle.as_str(), "alive" | "creating");
        if *runtime != handle.runtime.identity() || !running {
            return Err(WriteFailure::Superseded);
        }
        let result = apply(
            ws,
            &mut View {
                state: &self.state,
                organization: &ws.metadata.organization,
                handle,
                label_epoch,
            },
        );
        sessions.refresh_live_membership(id);
        Ok(result)
    }
}

/// Joins the lane's queue now. A spawned task would join whenever it first ran,
/// and two inputs could swap.
fn take_place(lane: Arc<tokio::sync::Mutex<()>>) -> Place {
    // Tokio's task budget could make a first poll return without queueing.
    let mut queued = Box::pin(tokio::task::unconstrained(lane.lock_owned()));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match queued.as_mut().poll(&mut context) {
        std::task::Poll::Ready(guard) => Place::Owned(guard),
        std::task::Poll::Pending => Place::Queued(queued),
    }
}

async fn blocking<R: Send + 'static>(
    work: impl FnOnce() -> R + Send + 'static,
) -> Result<R, WriteFailure> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| StoreError::Unavailable.into())
}

impl<T: Send + 'static> Submission<T> {
    async fn run(
        mut self,
        place: Place,
        plan: impl FnOnce(&SessionWrites, &str, Instant) -> Result<Result<Planned<T>, T>, WriteFailure>
            + Send
            + 'static,
    ) {
        let outcome = self.execute(place, plan).await;
        if let Err(error) = &outcome {
            match error {
                WriteFailure::Superseded => {
                    tracing::debug!(session_id = %self.id, "session write was superseded")
                }
                error => tracing::warn!(session_id = %self.id, ?error, "session write failed"),
            }
        }
        let _ = self.result.send(outcome);
    }

    fn is_abandoned(&self) -> bool {
        self.result.is_closed() && !self.detached.load(Ordering::Acquire)
    }

    async fn abandoned(&mut self) {
        self.result.closed().await;
        if !self.is_abandoned() {
            std::future::pending::<()>().await;
        }
    }

    async fn execute(
        &mut self,
        place: Place,
        plan: impl FnOnce(&SessionWrites, &str, Instant) -> Result<Result<Planned<T>, T>, WriteFailure>
            + Send
            + 'static,
    ) -> Result<T, WriteFailure> {
        let until = Instant::now() + LANE_WAIT;
        let lane = match place {
            Place::Owned(lane) => lane,
            Place::Queued(queued) => tokio::select! {
                biased;
                _ = self.abandoned() => return Err(StoreError::Cancelled.into()),
                lane = tokio::time::timeout_at(until.into(), queued) =>
                    lane.map_err(|_| StoreError::Expired)?,
            },
        };
        let (owner, id) = (self.owner.clone(), self.id.clone());
        let planned = match blocking(move || plan(&owner, &id, until)).await?? {
            Ok(planned) => planned,
            Err(value) => return Ok(value),
        };
        let (intent, created, expected) = match planned.choice {
            Choice::Ready(intent, admitted) => {
                if let Some(admitted) = admitted {
                    if let Err(value) = blocking(admitted).await? {
                        return Ok(value);
                    }
                }
                let created = match planned.created {
                    Some(created) => created,
                    None => self.owner.read_record(&self.id).await?.metadata.created_at,
                };
                (intent, Some(created), None)
            }
            Choice::Resolve(resolve) => {
                let record = self.owner.read_record(&self.id).await?;
                let created = record.metadata.created_at.clone();
                let expected = record.revision.clone();
                let resolving = Resolving::begin(&self.owner.store, &self.id);
                let resolving = resolving.ok_or(StoreError::Expired)?;
                let resolved = blocking(move || {
                    let _resolving = resolving;
                    resolve(&record)
                });
                let resolved = tokio::time::timeout(RESOLVE_WAIT, resolved)
                    .await
                    .map_err(|_| StoreError::Expired)?;
                match resolved? {
                    Ok(intent) => (intent, planned.created.or(Some(created)), Some(expected)),
                    Err(value) => return Ok(value),
                }
            }
        };
        let prepared = self.owner.store.prepare_internal_owned(
            self.id.clone(),
            created.ok_or(StoreError::Unavailable)?,
            expected,
            None,
            intent,
        )?;
        let deadline = prepared.deadline();
        let _cancellation = prepared.cancellation();
        let (ticket, ready) = prepared.enqueue(RuntimeWriteResources::new(lane, planned.lease))?;
        let mut finished = Box::pin(ticket.finish());
        let mut delivered = None;
        let request = tokio::select! {
            biased;
            _ = self.abandoned() => return Err(StoreError::Cancelled.into()),
            completion = &mut finished => { delivered = Some(completion); None }
            ready = ready => ready.ok(),
        };
        if let Some(request) = request {
            // One poll can miss a drop and still see the store become ready.
            if self.is_abandoned() {
                return Err(StoreError::Cancelled.into());
            }
            let (owner, grant) = (self.owner.clone(), planned.grant);
            let mut granting = Box::pin(blocking(move || grant(&owner, deadline, request)));
            // The store may expire the write while the check waits for a guard.
            // Its answer is final, so take whichever comes first.
            tokio::select! {
                biased;
                completion = &mut finished => delivered = Some(completion),
                granted = &mut granting => match granted? {
                    Err(failure) => return Err(failure),
                    Ok(Err(value)) => return Ok(value),
                    Ok(Ok(Ok(grant))) => { let _ = grant.execute(); }
                    Ok(Ok(Err(_))) => {}
                },
            }
        }
        let completion = Arc::new(match delivered {
            Some(completion) => completion?,
            None => finished.await?,
        });
        self.publish(completion, planned.show, planned.afterwards)
            .await
    }

    /// The completion keeps the lane, lease and byte budget until the end.
    async fn publish(
        &self,
        completion: Arc<InternalCompletion>,
        show: impl FnOnce(
                &SessionWrites,
                Option<&metadata::SessionMetadata>,
                &Disposition,
            ) -> Result<T, WriteFailure>
            + Send
            + 'static,
        afterwards: Option<Afterwards>,
    ) -> Result<T, WriteFailure> {
        let record = completion
            .outcome
            .document
            .clone()
            .map(serde_json::from_value::<RevisionedSession>)
            .transpose()
            .map_err(|error| {
                tracing::warn!(session_id = %self.id, %error, "saved session cannot be shown");
                WriteFailure::Detached
            })?;
        let owner = self.owner.clone();
        blocking(move || {
            let disposition = &completion.outcome.decision.disposition;
            let shown = record.as_ref().map(|record| &record.metadata);
            let published = show(&owner, shown, disposition);
            if let Some(record) = &record {
                if published.is_ok() {
                    owner.state.updates.sessions_changed();
                }
                if let Some(afterwards) = afterwards {
                    afterwards(
                        &owner.state,
                        &owner.events(),
                        &Saved {
                            record: &record.metadata,
                            revision: &record.revision,
                            disposition,
                            published: published.is_ok(),
                        },
                    );
                }
            }
            match (published, record) {
                (Ok(value), _) => Ok(value),
                (Err(_), Some(_)) => Err(WriteFailure::Detached),
                (Err(failure), None) => Err(failure),
            }
        })
        .await?
    }
}
