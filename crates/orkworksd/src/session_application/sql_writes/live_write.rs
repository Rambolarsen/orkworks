//! Writes that follow live session state: attention, prompts, input and labels.
//!
//! A write joins its session's lane when it is submitted, so writes keep the
//! order of their submission and callers never wait for the store. Once it owns
//! the lane it reads live state, which by then shows every earlier write, and
//! chooses its intent. It checks again when the store is ready to run, and
//! publishes only to the runtime it was submitted for.
use super::*;
use crate::metadata::internal_mutations::Disposition;
use crate::metadata::session_storage::SessionStorage;
use crate::runtime::session_runtime::RuntimeIdentity;
use crate::session_store::InternalCompletion;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Waiting writes across all sessions. The store has its own limit, but a write
/// reaches it only after it owns its lane.
const MAX_WAITING: usize = 256;
static WAITING: std::sync::LazyLock<Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(MAX_WAITING)));
/// Longer than one store deadline, so one stalled write does not fail the next.
const LANE_WAIT: Duration = Duration::from_secs(5);

/// The current session, under the projection, transition, label, workspace and
/// session guards. No file or store work is allowed here.
pub(crate) struct View<'a> {
    pub(crate) state: &'a Arc<AppState>,
    pub(crate) handle: &'a mut crate::SessionHandle,
    pub(crate) label_epoch: u64,
}

type Recheck<T> = Box<dyn FnOnce(&mut View<'_>) -> Result<(), T> + Send>;
type Publish<T> =
    Box<dyn FnOnce(&mut View<'_>, Option<&metadata::SessionMetadata>, &Disposition) -> T + Send>;
type Afterwards = Box<dyn FnOnce(&Arc<AppState>, &metadata::MetadataStore, &Saved<'_>) + Send>;

pub(crate) struct Saved<'a> {
    pub(crate) record: &'a metadata::SessionMetadata,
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

pub(crate) enum Step<T> {
    Done(T),
    Write(Write<T>),
}

#[derive(Debug)]
pub(crate) enum WriteFailure {
    /// The workspace or runtime was replaced first. Nothing was saved.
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

type LaneGuard = tokio::sync::OwnedMutexGuard<()>;
enum Place {
    Owned(LaneGuard),
    Queued(std::pin::Pin<Box<dyn Future<Output = LaneGuard> + Send>>),
}

struct Submission<T> {
    owner: Arc<SessionWrites>,
    id: String,
    runtime: RuntimeIdentity,
    result: oneshot::Sender<Result<T, WriteFailure>>,
    detached: Arc<AtomicBool>,
}

impl SessionWrites {
    /// `None` unless this workspace keeps its sessions in SQLite.
    pub(crate) fn for_workspace(state: &Arc<AppState>, ws: &WorkspaceState) -> Option<Arc<Self>> {
        let store = ws.metadata.sql_store()?.clone();
        Self::from_workspace(state.clone(), ws, store).ok()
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
            runtime,
            result,
            detached,
        };
        tasks.spawn(async move {
            let _slot = slot;
            submission.run(place, build).await;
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
        // Reopening the same workspace replaces its metadata object but keeps the
        // store, the lease and the live sessions.
        let same_store = ws
            .metadata
            .sql_store()
            .is_some_and(|store| Arc::ptr_eq(store, &self.store));
        if !same_store || !self.workspace.matches(ws) {
            return Err(WriteFailure::Superseded);
        }
        let mut sessions = self.state.sessions.lock().unwrap();
        let handle = sessions.get_mut(id).ok_or(WriteFailure::Superseded)?;
        if *runtime != handle.runtime.identity() || handle.info.lifecycle != "alive" {
            return Err(WriteFailure::Superseded);
        }
        let result = apply(
            ws,
            &mut View {
                state: &self.state,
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
        build: impl FnOnce(&mut View<'_>) -> Step<T> + Send + 'static,
    ) {
        let outcome = self.execute(place, build).await;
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
        build: impl FnOnce(&mut View<'_>) -> Step<T> + Send + 'static,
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
        let (owner, id, runtime) = (self.owner.clone(), self.id.clone(), self.runtime.clone());
        let built = blocking(move || {
            owner.live_view(&id, &runtime, Some(until), |ws, view| {
                (
                    build(view),
                    view.handle.info.created_at.clone(),
                    ws.lease.clone(),
                )
            })
        })
        .await?;
        let (step, created, lease) = built?;
        let write = match step {
            Step::Done(value) => return Ok(value),
            Step::Write(write) => write,
        };
        if let Some(admitted) = write.admitted {
            if let Err(value) = blocking(admitted).await? {
                return Ok(value);
            }
        }
        let prepared = self
            .owner
            .store
            .prepare_internal(self.id.clone(), created, write.intent)?;
        let deadline = prepared.deadline();
        let _cancellation = prepared.cancellation();
        let (ticket, ready) = prepared.enqueue(RuntimeWriteResources::new(lane, lease))?;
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
            let (owner, id, runtime) = (self.owner.clone(), self.id.clone(), self.runtime.clone());
            let recheck = write.recheck;
            let mut granting = Box::pin(blocking(move || {
                owner.live_view(&id, &runtime, Some(deadline), |_, view| {
                    recheck(view).map(|()| request.grant())
                })
            }));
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
        self.publish(completion, write.publish, write.afterwards)
            .await
    }

    /// The completion keeps the lane, lease and byte budget until the end.
    async fn publish(
        &self,
        completion: Arc<InternalCompletion>,
        publish: Publish<T>,
        afterwards: Option<Afterwards>,
    ) -> Result<T, WriteFailure> {
        let record = completion
            .outcome
            .document
            .clone()
            .map(serde_json::from_value::<metadata::SessionMetadata>)
            .transpose()
            .map_err(|error| {
                tracing::warn!(session_id = %self.id, %error, "saved session cannot be shown");
                WriteFailure::Detached
            })?
            .map(Arc::new);
        let (owner, id, runtime) = (self.owner.clone(), self.id.clone(), self.runtime.clone());
        blocking(move || {
            let disposition = &completion.outcome.decision.disposition;
            let published = owner.live_view(&id, &runtime, None, |_, view| {
                publish(view, record.as_deref(), disposition)
            });
            if let Some(record) = record.as_deref() {
                if published.is_ok() {
                    owner.state.updates.sessions_changed();
                }
                if let Some(afterwards) = afterwards {
                    let files = metadata::MetadataStore::with_storage(
                        owner.store.location().0,
                        SessionStorage::ActivatedSql,
                    );
                    afterwards(
                        &owner.state,
                        &files,
                        &Saved {
                            record,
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

#[cfg(test)]
pub(crate) fn waiting_slots() -> &'static Arc<tokio::sync::Semaphore> {
    &WAITING
}
