//! The SQL side of starting and ending a session.
//!
//! A session is saved before its tool starts. Once a tool runs or has exited,
//! that is a fact the store cannot refuse: the live session shows it, and the
//! save follows and is tried again. An end waits briefly for the session's lane
//! first, so lines accepted before it are still saved.
use super::sql_attention::{retry_until_saved, RETRY_FIRST, RETRY_LAST};
use super::sql_writes::live_write::{
    Afterwards, LaneGuard, SessionIntent, SessionWrite, Step, Ticket, View, Write,
};
use super::sql_writes::SessionWrites;
use super::*;
use crate::metadata::internal_mutations::InternalMutation;
use crate::metadata::lifecycle_mutations::LifecycleMutation;
use crate::metadata::session_transactions::RevisionedSession;
use crate::runtime::observed_status::{
    mirror_committed_lifecycle, mirror_current_summary, mirror_ended_lifecycle,
};
use crate::runtime::session_runtime::{RuntimeGeneration, RuntimeIdentity};
use crate::session_store::{RuntimeWriteResources, StoreError};
use std::time::Duration;

/// About one slow save. The tool has exited, so nothing else waits for this.
const END_TURN: Duration = Duration::from_millis(2500);
/// The exit path gives up on the status change after this long.
pub(crate) const EXIT_GRACE: Duration = Duration::from_millis(3000);

/// How often to leave the end to its own status save, which carries the reason
/// for a failed start.
const PATIENCE: usize = 4;

const READ_FAILED: SessionError = SessionError::Internal("Cannot read the session. Please retry.");
const SAVE_FAILED: SessionError = SessionError::Internal("resume metadata write failed");

/// The new session's record, and the lane that every later write waits for.
pub(super) struct PendingCreation {
    writes: Arc<SessionWrites>,
    lane: LaneGuard,
    lease: Option<Arc<WorkspaceLease>>,
    record: metadata::SessionMetadata,
}

impl PendingCreation {
    /// Call before the session is registered, so that nothing gets ahead of it.
    pub(super) fn begin(
        writes: Arc<SessionWrites>,
        ws: &WorkspaceState,
        record: metadata::SessionMetadata,
    ) -> Option<Self> {
        let lane = writes.try_turn(&record.id)?;
        Some(Self {
            writes,
            lane,
            lease: ws.lease.clone(),
            record,
        })
    }

    pub(super) async fn save(
        self,
        worktree: Option<crate::session_archive::ManagedWorktreeRecord>,
    ) -> Result<(), StoreError> {
        let Self {
            writes,
            lane,
            lease,
            record,
        } = self;
        writes.create_record(&record, worktree).await?;
        drop((lane, lease));
        Ok(())
    }
}

/// What a resume needs from the store, read before any guard is taken.
pub(super) struct SavedSession {
    pub(super) record: RevisionedSession,
    pub(super) archived: bool,
    pub(super) transfer_blocked: bool,
    pub(super) worktree: Option<crate::session_archive::ManagedWorktreeRecord>,
    writes: Arc<SessionWrites>,
}

impl SavedSession {
    pub(super) async fn read(writes: &Arc<SessionWrites>, id: &str) -> Result<Self, SessionError> {
        let failed = |error| match error {
            StoreError::Missing => SessionError::NotFound,
            error => {
                tracing::warn!(session_id = %id, %error, "saved session could not be read");
                READ_FAILED
            }
        };
        let record = writes.read_record(id).await.map_err(failed)?;
        let created = &record.metadata.created_at;
        let organization = writes
            .organization(id, created, false)
            .await
            .map_err(failed)?;
        Ok(Self {
            archived: organization.effective_state
                == crate::session_archive::SessionState::Archived,
            transfer_blocked: organization.transfer_blocked,
            worktree: organization.managed_worktree_custody,
            record,
            writes: writes.clone(),
        })
    }

    pub(super) fn belongs_to(&self, ws: &WorkspaceState) -> bool {
        self.writes.owns(ws)
    }
}

/// Installs the new run and saves it before its tool may start. Until the save
/// the previous state is untouched, so a failure only takes the new run back out.
pub(super) async fn admit_resume(
    state: &Arc<AppState>,
    planned: &SavedSession,
    now: &str,
    prepared: &PreparedResumeLaunch,
    replacement: SessionHandle,
    expected_generation: Option<RuntimeGeneration>,
) -> Result<ResumeAdmission, SessionError> {
    let writes = &planned.writes;
    let id = planned.record.metadata.id.as_str();
    // Archive and delete reserve the session too, so neither can come between
    // the check and the save.
    let (reservation, lease) = writes
        .with_workspace(|ws| {
            let reservation = ws.metadata.organization.reserve(id);
            reservation.map(|reservation| (reservation, ws.lease.clone()))
        })
        .map_err(|_| SessionError::Conflict)?
        .ok_or(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_ACTION_PENDING,
        ))?;
    let lane = tokio::time::timeout(END_TURN, writes.turn(id)).await;
    let lane = lane.map_err(|_| READ_FAILED)?.map_err(|_| READ_FAILED)?;
    let saved = SavedSession::read(writes, id).await?;
    if saved.transfer_blocked {
        return Err(SessionError::ConflictWithMessage(
            "Worktree transferred or launch interrupted. Check the successor before recovery.",
        ));
    }
    let (current, planned) = (&saved.record.metadata, &prepared.meta);
    if saved.archived
        || current.lifecycle_phase != "ended"
        || current.created_at != planned.created_at
        || current.harness != planned.harness
        || current.cwd != planned.cwd
        || current.resume != planned.resume
    {
        return Err(SessionError::ConflictWithMessage(
            crate::resume_diagnostics::REASON_SESSION_CHANGED,
        ));
    }
    let intent = LifecycleMutation::Resume {
        exact: prepared.strategy == harness::ResumeStrategy::Exact,
        resume: replacement.info.resume.clone(),
        resume_options: replacement.info.resume_options.clone(),
        resumed_from: planned.resumed_from.clone(),
        timestamp: now.to_owned(),
    };
    let (install_state, session) = (state.clone(), id.to_owned());
    let admission = tokio::task::spawn_blocking({
        let writes = writes.clone();
        move || {
            install_resume_handle(
                &install_state,
                &session,
                replacement,
                expected_generation,
                |ws| writes.owns(ws),
            )
        }
    })
    .await
    .map_err(|_| SAVE_FAILED)?
    .map_err(|()| SessionError::Conflict)?;
    let resources = RuntimeWriteResources::new(lane, lease).with_organization(reservation);
    let completion = writes
        .save_in_turn(
            &saved.record,
            InternalMutation::Lifecycle(intent),
            resources,
        )
        .await
        .map_err(|error| {
            tracing::warn!(session_id = %id, %error, "resumed session could not be saved");
            SAVE_FAILED
        })?;
    // The earlier run's grid does not fit what the new run prints.
    let files = writes.events();
    let (state, session, generation) = (state.clone(), id.to_owned(), admission.generation());
    let shown = tokio::task::spawn_blocking(move || {
        files.clear_terminal_size(&session);
        let stored = completion.outcome.document.clone();
        let stored = stored.map(serde_json::from_value::<metadata::SessionMetadata>);
        let mut sessions = state.sessions.lock().unwrap();
        let handle = sessions
            .get_mut(&session)
            .filter(|handle| handle.runtime.run_generation() == generation);
        if let (Some(Ok(stored)), Some(handle)) = (stored, handle) {
            // New input retires only a summary whose source it knows.
            mirror_current_summary(&mut handle.info, &stored);
            handle.info.provenance = stored.provenance;
            handle.info.label = stored.label;
        }
        drop(sessions);
        drop(completion);
    });
    shown.await.map_err(|_| SAVE_FAILED)?;
    Ok(admission)
}

impl SessionApplication {
    /// Whether the live session took the status. The change happens even if the
    /// caller stops waiting. The workspace lock is never awaited on a Tokio worker.
    pub(super) async fn change_status(
        &self,
        id: &str,
        generation: Option<RuntimeGeneration>,
        status: TransitionStatus,
        failure: Option<crate::startup_failure::StartupFailure>,
    ) -> Result<bool, tokio::task::JoinError> {
        enum Change {
            Done(bool),
            Sql(tokio::task::JoinHandle<bool>),
        }
        let (state, id) = (self.state.clone(), id.to_owned());
        let change = tokio::task::spawn_blocking(move || {
            if failure.is_some() {
                // Exact-generation revocation retains existing authority cleanup ordering.
                crate::runtime::session_runtime::close_runtime_generation(&state, &id, generation);
            }
            let application = SessionApplication::new(state.clone());
            let writes = is_saved_in_sql(&state, &id).then(|| application.sql_writes());
            let Some(writes) = writes.flatten() else {
                let changed = transition_status_blocking(state, id, status, generation, failure);
                return Change::Done(changed);
            };
            let Some(generation) = generation else {
                return Change::Done(false);
            };
            let change = change_status_sql(state, writes, id, generation, status, failure);
            Change::Sql(tokio::runtime::Handle::current().spawn(change))
        });
        match change.await? {
            Change::Done(changed) => Ok(changed),
            Change::Sql(change) => change.await,
        }
    }

    /// Ends the session even if its final scan could not finish.
    pub(crate) async fn settle_ending_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        generation: RuntimeGeneration,
        fallback_status: &str,
    ) {
        let mut delay = RETRY_FIRST;
        let mut attempt = 0;
        while let Some(runtime) = self.ending_runtime(&writes, id, generation).await {
            attempt += 1;
            let settled = self
                .settle_once(&writes, id, runtime, fallback_status, attempt > PATIENCE)
                .await;
            if let Err(error) = settled {
                tracing::warn!(session_id = %id, %error, "session end is not saved yet");
            }
            if self.ending_runtime(&writes, id, generation).await.is_none() {
                return;
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_LAST);
        }
    }

    /// The runtime, while its session is ending in this workspace.
    async fn ending_runtime(
        &self,
        writes: &Arc<SessionWrites>,
        id: &str,
        generation: RuntimeGeneration,
    ) -> Option<RuntimeIdentity> {
        let (state, writes, id) = (self.state.clone(), writes.clone(), id.to_owned());
        let runtime = tokio::task::spawn_blocking(move || {
            let runtime = writes.with_workspace(|_| {
                let sessions = state.sessions.lock().unwrap();
                let handle = sessions.get(&id)?;
                (handle.runtime.run_generation() == generation
                    && handle.info.lifecycle_phase == "ending")
                    .then(|| handle.runtime.identity())
            });
            runtime.ok().flatten()
        });
        runtime.await.ok().flatten()
    }

    async fn settle_once(
        &self,
        writes: &Arc<SessionWrites>,
        id: &str,
        runtime: RuntimeIdentity,
        fallback_status: &str,
        insist: bool,
    ) -> Result<(), StoreError> {
        let stored = match writes.read_record(id).await {
            Ok(record)
                if !insist && !matches!(&*record.metadata.lifecycle_phase, "ending" | "ended") =>
            {
                return Ok(());
            }
            Ok(record) if !matches!(&*record.metadata.lifecycle_phase, "ending" | "ended") => {
                // Its own save never came. The next attempt then ends it.
                let failure = {
                    let sessions = self.state.sessions.lock().unwrap();
                    let handle = sessions.get(id);
                    handle.and_then(|handle| handle.info.startup_failure.clone())
                };
                let status =
                    TerminalStatus::parse(fallback_status).unwrap_or(TerminalStatus::Ended);
                let status = TransitionStatus::Terminal(status);
                save_status(
                    &self.state,
                    writes.clone(),
                    id.to_owned(),
                    runtime,
                    status,
                    true,
                    failure,
                );
                return Ok(());
            }
            Ok(record) if record.metadata.lifecycle_phase == "ending" => {
                let now = iso_now();
                let snapshot = crate::runtime::terminal_runtime::fallback_final_snapshot(
                    &record.metadata,
                    &now,
                );
                let ending = writes.capture_ending_history(&self.state, id.to_owned(), runtime);
                let ending = ending.await?;
                ending
                    .complete(snapshot, fallback_status.to_owned())
                    .await?;
                return Ok(());
            }
            Ok(record) => Some(record.metadata),
            Err(StoreError::Missing) => None,
            Err(error) => return Err(error),
        };
        // The record has already ended or is gone, so only the live session is
        // left to end.
        let (state, writes) = (self.state.clone(), writes.clone());
        let (id, fallback_status) = (id.to_owned(), fallback_status.to_owned());
        let shown = tokio::task::spawn_blocking(move || {
            let _ = writes.with_workspace(|_| {
                let mut sessions = state.sessions.lock().unwrap();
                let Some(handle) = sessions.get_mut(&id).filter(|handle| {
                    handle.runtime.identity() == runtime && handle.info.lifecycle_phase == "ending"
                }) else {
                    return;
                };
                match stored {
                    Some(stored) => mirror_committed_lifecycle(handle, &stored, true),
                    None => mirror_ended_lifecycle(handle, &fallback_status, None, iso_now()),
                }
                sessions.refresh_live_membership(&id);
            });
        });
        shown.await.map_err(|_| StoreError::Unavailable)?;
        self.state.updates.sessions_changed();
        Ok(())
    }
}

fn append_event(id: String, event: metadata::Event) -> Afterwards {
    Box::new(move |_, files, _| files.append_event(&id, &event))
}

/// Whether the live session is saved in SQLite, without the workspace lock.
pub(crate) fn is_saved_in_sql(state: &AppState, id: &str) -> bool {
    let sessions = state.sessions.lock().unwrap();
    let handle = sessions.get(id);
    handle.is_some_and(|handle| handle.runtime.is_saved_in_sql())
}

async fn change_status_sql(
    state: Arc<AppState>,
    writes: Arc<SessionWrites>,
    id: String,
    generation: RuntimeGeneration,
    status: TransitionStatus,
    failure: Option<crate::startup_failure::StartupFailure>,
) -> bool {
    let turn = if status.is_terminal() {
        tokio::time::timeout(END_TURN, writes.turn(&id)).await.ok()
    } else {
        None
    };
    let changed = tokio::task::spawn_blocking(move || {
        change_and_save(&state, writes, id, generation, status, failure)
    });
    let changed = changed.await;
    drop(turn);
    match changed {
        Ok(changed) => changed,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => false,
    }
}

fn change_and_save(
    state: &Arc<AppState>,
    writes: Arc<SessionWrites>,
    id: String,
    generation: RuntimeGeneration,
    status: TransitionStatus,
    failure: Option<crate::startup_failure::StartupFailure>,
) -> bool {
    let _transition = state.prompt_transition_lock.lock().unwrap();
    let Some(change) =
        apply_status_to_handle(state, &id, status, Some(generation), failure.as_ref())
    else {
        return false;
    };
    let runtime = {
        let sessions = state.sessions.lock().unwrap();
        let handle = sessions.get(&id);
        let Some(handle) = handle.filter(|h| h.runtime.run_generation() == generation) else {
            return true;
        };
        handle.runtime.identity()
    };
    let already_ending = change.already_ending;
    save_status(state, writes, id, runtime, status, already_ending, failure);
    true
}

fn save_status(
    state: &Arc<AppState>,
    writes: Arc<SessionWrites>,
    id: String,
    runtime: RuntimeIdentity,
    status: TransitionStatus,
    already_ending: bool,
    failure: Option<crate::startup_failure::StartupFailure>,
) {
    let now = iso_now();
    let terminal = status.is_terminal();
    // Every change to the resume memory has its own save.
    let intent = LifecycleMutation::Transition {
        status: status.as_str().into(),
        had_live_handle: true,
        already_ending,
        live_phase: Some(if terminal { "ending" } else { "active" }.into()),
        resume: None,
        resumed_from: None,
        timestamp: now.clone(),
        startup_failure: failure,
    };
    let event = metadata::Event {
        event_type: "session.status".into(),
        timestamp: now,
        status: status.as_str().into(),
        observed_status: None,
        confidence: None,
        summary: None,
        source: None,
        recommendation_id: None,
    };
    let owner = state.clone();
    let submit = move || {
        let intent = InternalMutation::Lifecycle(intent.clone());
        let afterwards = append_event(id.clone(), event.clone());
        if !terminal {
            let active = |view: &View<'_>| view.handle.info.lifecycle_phase == "active";
            return writes.submit(&id, runtime.clone(), move |view| {
                if !active(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent,
                    admitted: None,
                    recheck: Box::new(move |view| active(view).then_some(()).ok_or(())),
                    publish: Box::new(|_, _, _| ()),
                    afterwards: Some(afterwards),
                })
            });
        }
        // Checked and queued under one guard: a resume needs both this guard and
        // a later place in the lane, so an old end never reaches the new run.
        let sessions = owner.sessions.lock().unwrap();
        let ending = sessions.get(&id).is_some_and(|handle| {
            handle.runtime.identity() == runtime && handle.info.lifecycle_phase == "ending"
        });
        if !ending {
            return Ticket::settled(());
        }
        writes.submit_for_session(
            &id,
            SessionWrite {
                intent: SessionIntent::Ready(intent),
                publish: Box::new(|_, _, _| ()),
                afterwards: Some(afterwards),
            },
        )
    };
    retry_until_saved(submit(), submit);
}

#[cfg(test)]
#[path = "sql_lifecycle_tests.rs"]
mod tests;
