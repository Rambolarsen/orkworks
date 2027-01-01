//! The SQL side of titles, plan paths, provider context and agent patches.
//!
//! Paths and Git are read in the session's lane, against the saved record, so the
//! store only ever applies a finished change to exactly that record.
use super::plan_paths::{
    printed_document, publish_saved_plan, publish_selected_plan, report_root, reported_event,
    reported_plan, selected_event, selected_plan, PlanChange, PlanLocation,
};
use super::sql_attention::{RETRY_FIRST, RETRY_LAST};
use super::sql_writes::live_write::{
    DocumentTurn, Resolved, SessionIntent, SessionWrite, Step, View, WriteFailure,
};
use super::sql_writes::SessionWrites;
use super::*;
use crate::metadata::agent_patch::{AgentPatchEnvelope, AgentPatchError};
use crate::metadata::internal_mutations::InternalMutation;
use crate::metadata::session_transactions::RevisionedSession;
use crate::runtime::session_runtime::{PlanMarks, PrintedPlan, PrintedPlans, RuntimeIdentity};
use crate::session_store::StoreError;
use std::sync::mpsc;

impl SessionWrites {
    /// The documents of the open workspace, which change when it is reopened.
    fn branch_documents(&self) -> Option<Arc<crate::branch_documents_store::Store>> {
        self.with_workspace(|ws| ws.metadata.branch_documents.clone())
            .ok()
    }

    /// The worktree a live session works in, unless OrkWorks removed it.
    fn followed_worktree(
        &self,
        info: &SessionInfo,
        state: &AppState,
    ) -> Result<Option<PathBuf>, SessionError> {
        use crate::session_archive::ManagedWorktreeCleanupStatus::Removed;
        let managed = self
            .managed_worktree(&info.id, &info.created_at)
            .map_err(WriteFailure::from)?;
        if managed.is_some_and(|worktree| worktree.cleanup_status == Removed) {
            return Ok(None);
        }
        let worktree = crate::session_location::worktree_of(state, info);
        Ok(worktree.map(|(root, _)| root).ok())
    }

    /// Whether a patch must leave the worktree alone (active managed worktree
    /// or transfer fence). Unknown counts as yes.
    fn protects_worktree(&self, record: &RevisionedSession) -> bool {
        let meta = &record.metadata;
        self.organization_blocking(&meta.id, &meta.created_at)
            .map_or(true, |view| {
                view.transfer_blocked
                    || view
                        .managed_worktree_custody
                        .is_some_and(|worktree| worktree.cleanup_status.protects_from_deletion())
            })
    }

    /// Whether both existing and target worktree roots are permitted for `id`
    /// under cross-workspace root ownership claims.
    fn worktree_binding_allowed(
        &self,
        id: &str,
        existing: Option<&crate::session_location::WorktreeBinding>,
        target: Option<&crate::session_location::WorktreeBinding>,
    ) -> bool {
        self.with_workspace(|ws| {
            let org = &ws.metadata.organization;
            existing.is_none_or(|binding| org.permits_root(&binding.root, id))
                && target.is_none_or(|binding| org.permits_root(&binding.root, id))
        })
        .unwrap_or(false)
    }
}

/// Adds a document for a runtime that is still its session's live one. Runs after
/// the write, so a file system that stalls holds up no other write.
fn publish_live_document(
    writes: &SessionWrites,
    id: &str,
    runtime: &RuntimeIdentity,
    reference: &metadata::PlanReference,
) -> Result<(), SessionError> {
    if !writes.is_live(id, runtime) {
        return Err(SessionError::Conflict);
    }
    publish_document(writes, reference)
}

/// The agent named or cleared the plan. Runs for every saved change, even if its
/// session has just ended.
fn mark_named_plan(printed: &Mutex<PrintedPlans>) {
    let marks = &mut printed.lock().unwrap().marks;
    marks.decided += 1;
    marks.reported += 1;
}

fn in_turn<R>(
    turn: Result<DocumentTurn, StoreError>,
    write: impl FnOnce() -> Result<R, SessionError>,
) -> Result<R, SessionError> {
    turn.and_then(|turn| turn.run(write))
        .map_err(WriteFailure::from)?
}

fn publish_document(
    writes: &SessionWrites,
    reference: &metadata::PlanReference,
) -> Result<(), SessionError> {
    let documents = writes.branch_documents().ok_or(SessionError::Conflict)?;
    crate::branch_documents::publish(&documents, reference)
        .map_err(|_| SessionError::Internal("application operation failed"))
}

impl SessionApplication {
    pub(super) fn report_plan_path_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        reported_path: &str,
    ) -> Result<(), SessionError> {
        let Some(runtime) = self.live_runtime(id) else {
            return Err(match writes.record(id) {
                Ok(_) => SessionError::Conflict,
                Err(error) => WriteFailure::from(error).into(),
            });
        };
        let path = reported_path.to_owned();
        let (keep, saved) = mpsc::channel();
        let (owner, finisher) = (writes.clone(), writes.clone());
        let ticket = writes.submit(id, runtime.clone(), move |view| {
            let (state, info) = (view.state.clone(), view.handle.info.clone());
            let printed = view.handle.runtime.printed_plans.clone();
            Step::Resolved(Resolved {
                intent: Box::new(move |record| {
                    let meta = &record.metadata;
                    let workspace = owner
                        .with_workspace(|ws| ws.path.clone())
                        .map_err(|failure| Err(failure.into()))?;
                    let follow = || owner.followed_worktree(&info, &state);
                    let root = report_root(meta, follow, workspace).map_err(Err)?;
                    let branch = crate::branch_documents::identity(&root).ok();
                    let change = reported_plan(meta, &root, &path)
                        .map_err(|error| Err(metadata_transaction_error(error.into())))?;
                    if crate::branch_documents::identity(&root).ok() != branch {
                        return Err(Err(SessionError::Conflict));
                    }
                    match change {
                        PlanChange::Set(reference) => Ok(InternalMutation::PlanPath(reference)),
                        PlanChange::DocumentOnly(reference) => {
                            Err(Ok(Some((reference, owner.document_turn(&meta.id)))))
                        }
                        PlanChange::Keep => Err(Ok(None)),
                    }
                }),
                recheck: Box::new(|_| Ok(())),
                publish: Box::new(|_, _, _| Ok(None)),
                afterwards: Some(Box::new(move |_, files, saved| {
                    // In the lane, so it cannot follow the session's deletion.
                    files.append_event(&saved.record.id, &reported_event(saved.record));
                    mark_named_plan(&printed);
                    let _ = keep.send((
                        saved.record.clone(),
                        finisher.document_turn(&saved.record.id),
                    ));
                })),
            })
        });
        let outcome: Result<Result<_, SessionError>, WriteFailure> = ticket.wait();
        // Documents are written once the lane is free again.
        if let Ok((record, turn)) = saved.try_recv() {
            return in_turn(turn, || {
                let documents = writes.branch_documents().ok_or(SessionError::Conflict)?;
                publish_saved_plan(&documents, &record)
            });
        }
        match outcome.map_err(SessionError::from)?? {
            Some((reference, turn)) => in_turn(turn, || {
                publish_live_document(&writes, id, &runtime, &reference)
            }),
            None => Ok(()),
        }
    }

    /// Resolves the path at once, as JSON does, because the tool may move on or
    /// exit. Never waits for the store: this is called while a terminal's output
    /// is being read. One task per runtime saves the plans in order, and tries
    /// again after a store failure, because a tool may print its plan only once.
    pub(super) fn persist_printed_plan_fallback_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        printed_path: &str,
        home: Option<&Path>,
    ) {
        let Ok(tasks) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (info, plans) = {
            let sessions = self.state.sessions.lock().unwrap();
            let Some(handle) = sessions.get(id) else {
                return;
            };
            (handle.info.clone(), handle.runtime.printed_plans.clone())
        };
        let Ok(location) = PlanLocation::of(&self.state, &info) else {
            return;
        };
        let bound = info.worktree_binding.is_some();
        let document = printed_document(bound, &location.directory, printed_path, home);
        let Some(document) = document else {
            return;
        };
        let root = document.worktree_root.as_deref().map(Path::new);
        let branch = root.and_then(|root| crate::branch_documents::identity(root).ok());
        if PlanLocation::of(&self.state, &info).ok() != Some(location) {
            return;
        }
        {
            let mut plans = plans.lock().unwrap();
            plans.printed(PrintedPlan {
                document,
                branch,
                cwd: info.cwd,
                binding: info.worktree_binding,
            });
            if std::mem::replace(&mut plans.saving, true) {
                return;
            }
        }
        let id = id.to_owned();
        tasks.spawn(async move {
            let mut delay = RETRY_FIRST;
            loop {
                if writes.with_workspace(|_| ()).is_err() {
                    // Another workspace is open; a later print starts afresh.
                    plans.lock().unwrap().stop();
                    return;
                }
                let Some(plan) = plans.lock().unwrap().next() else {
                    return;
                };
                let outcome = if writes.has_spare_places() {
                    let (writes, id) = (writes.clone(), id.clone());
                    let (plans, plan) = (plans.clone(), plan.clone());
                    let save = move || save_printed_plan(&writes, &id, plans, plan);
                    let saved = tokio::task::spawn_blocking(save).await;
                    saved.unwrap_or(Err(StoreError::Unavailable.into()))
                } else {
                    Err(StoreError::QueueFull.into())
                };
                match outcome {
                    Err(WriteFailure::Store(error)) if error.is_temporary() => {
                        // Its runtime is gone, and this task holds the last queue.
                        if delay == RETRY_LAST && Arc::strong_count(&plans) == 1 {
                            tracing::warn!(session_id = %id, "gave up saving printed plan paths");
                            return;
                        }
                        plans.lock().unwrap().failed(plan);
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(RETRY_LAST);
                    }
                    _ => delay = RETRY_FIRST,
                }
            }
        });
    }

    /// A chosen plan belongs to the session, so an ended one can have it too.
    pub(super) fn select_plan_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        printed_path: String,
        home: Option<PathBuf>,
    ) -> Result<PlanSelectionResult, SessionError> {
        let state = self.state.clone();
        let (keep, saved) = mpsc::channel();
        let finisher = writes.clone();
        let ticket = writes.submit_for_session(
            id,
            SessionWrite {
                intent: SessionIntent::Resolve(Box::new(move |record| {
                    let meta = &record.metadata;
                    let location = PlanLocation::capture(&state, meta)
                        .map_err(|_| Err(SessionError::Conflict))?;
                    let reference =
                        selected_plan(meta, &location.directory, &printed_path, home.as_deref())
                            .map_err(|error| Err(metadata_transaction_error(error.into())))?;
                    if !location.matches(&state, meta) {
                        return Err(Err(SessionError::Conflict));
                    }
                    Ok(InternalMutation::PlanPath(reference))
                })),
                publish: Box::new(|_, _, _| Ok(())),
                afterwards: Some(Box::new(move |_, files, saved| {
                    // In the lane, so it cannot follow the session's deletion.
                    files.append_event(&saved.record.id, &selected_event(saved.record));
                    let _ = keep.send((
                        saved.record.clone(),
                        finisher.document_turn(&saved.record.id),
                    ));
                })),
            },
        );
        let outcome: Result<Result<(), SessionError>, WriteFailure> = ticket.wait();
        if let Ok((record, turn)) = saved.try_recv() {
            return in_turn(turn, || {
                let documents = writes.branch_documents().ok_or(SessionError::Conflict)?;
                publish_selected_plan(&documents, &record)
            });
        }
        outcome.map_err(SessionError::from)??;
        Err(SessionError::Internal("application operation failed"))
    }
}

/// Waits for the record and then writes the branch document.
fn save_printed_plan(
    writes: &Arc<SessionWrites>,
    id: &str,
    plans: Arc<Mutex<PrintedPlans>>,
    (plan, then): (PrintedPlan, PlanMarks),
) -> Result<(), WriteFailure> {
    let (keep, saved) = mpsc::channel();
    let (owner, finisher) = (writes.clone(), writes.clone());
    let (branch, plans_now) = (plan.branch.clone(), plans.clone());
    let ticket = writes.submit_for_session(
        id,
        SessionWrite {
            intent: SessionIntent::Resolve(Box::new(move |record| {
                let meta = &record.metadata;
                if meta.cwd != plan.cwd
                    || meta.worktree_binding != plan.binding
                    || owner.events().plan_path_is_explicitly_cleared(&meta.id)
                {
                    return Err(None);
                }
                let now = plans_now.lock().unwrap().marks;
                if meta.plan_path.is_some() || now.decided != then.decided {
                    let kind = crate::branch_documents::kind_for_path;
                    let named = meta
                        .plan_path
                        .as_ref()
                        .filter(|_| now.reported != then.reported);
                    if named.is_some_and(|named| {
                        kind(&named.relative_path) == kind(&plan.document.relative_path)
                    }) {
                        return Err(None);
                    }
                    return Err(Some((plan.document, owner.document_turn(&meta.id))));
                }
                Ok(InternalMutation::PlanPath(plan.document))
            })),
            publish: Box::new(|_, _, _| None),
            afterwards: Some(Box::new(move |_, _, saved| {
                plans.lock().unwrap().marks.decided += 1;
                if let Some(reference) = &saved.record.plan_path {
                    let turn = finisher.document_turn(&saved.record.id);
                    let _ = keep.send((reference.clone(), turn));
                }
            })),
        },
    );
    let outcome = ticket.wait();
    let document = match saved.try_recv() {
        Ok(document) => Some(document),
        Err(_) => outcome?,
    };
    if let Some((reference, turn)) = document {
        if let Err(error) = in_turn(turn, || {
            let root = reference.worktree_root.as_deref().map(Path::new);
            let now = root.and_then(|root| crate::branch_documents::identity(root).ok());
            if now != branch {
                tracing::debug!(
                    session_id = id,
                    "printed plan's branch is no longer checked out"
                );
                return Ok(());
            }
            publish_document(writes, &reference)
        }) {
            tracing::warn!(
                session_id = id,
                ?error,
                "printed plan did not reach its branch"
            );
        }
    }
    Ok(())
}

/// The provider that answered a Peon attempt. The caller has checked the attempt,
/// which ends without waiting for this write, so only newer input withdraws it.
pub(super) fn persist_provider_context(
    writes: &Arc<SessionWrites>,
    context: &AttemptContextView,
    capture: &PeonOutputCaptureIdentity,
    provider: &crate::providers::ProviderObservation,
) {
    let runtime = context.attempt().runtime_identity.clone();
    let (capture, provider) = (capture.clone(), provider.clone());
    let current = move |view: &View<'_>| {
        let runtime = &view.handle.runtime;
        capture.is_current_for(runtime)
    };
    writes
        .submit(context.session_id(), runtime, move |view| {
            if !current(view) {
                return Step::Done(());
            }
            Step::Resolved(Resolved {
                // The same answer again must not move the revision that agents
                // hold for their patches.
                intent: Box::new(move |record| {
                    let meta = &record.metadata;
                    let known = meta.provider_id.as_ref() == Some(&provider.provider_id)
                        && meta.provider_label.as_ref() == Some(&provider.provider_label)
                        && meta.provider_model == provider.provider_model
                        && meta.provider_state.as_ref() == Some(&provider.provider_state);
                    if known {
                        return Err(());
                    }
                    Ok(InternalMutation::ProviderContext(provider))
                }),
                recheck: Box::new(move |view| current(view).then_some(()).ok_or(())),
                // JSON does not show the provider on the live session either.
                publish: Box::new(|_, _, _| ()),
                afterwards: None,
            })
        })
        .detach();
}

/// Saves an agent's patch. `admit` holds the caller's live checks.
pub(super) fn apply_agent_patch_sql(
    writes: &Arc<SessionWrites>,
    id: &str,
    runtime: RuntimeIdentity,
    envelope: AgentPatchEnvelope,
    admit: impl Fn(&SessionHandle) -> bool + Send + Sync + 'static,
    accepts: impl FnOnce(&RevisionedSession) -> bool + Send + 'static,
) -> Result<RevisionedSession, AgentPatchError> {
    let AgentPatchEnvelope {
        metadata_revision,
        patch,
    } = envelope;
    let patch = Box::new(patch);
    let (scope, updates_summary) = (patch.scope(), patch.updates_summary());
    let changes_plan = patch.changes_plan();
    let (saved_record, saved) = mpsc::channel();
    let (owner, finisher) = (writes.clone(), writes.clone());
    let (paths, documented) = mpsc::channel();
    let checked_roots = Arc::new(std::sync::Mutex::new(
        None::<(Option<String>, Option<String>)>,
    ));
    let intent_roots = checked_roots.clone();
    let recheck_roots = checked_roots;
    let ticket = writes.submit(id, runtime, move |view| {
        if !admit(view.handle) {
            return Step::Done(Err(AgentPatchError::Unauthorized));
        }
        let printed = view.handle.runtime.printed_plans.clone();
        Step::Resolved(Resolved {
            intent: Box::new(move |record| {
                if !accepts(record) {
                    return Err(Err(AgentPatchError::Unauthorized));
                }
                let documents = owner
                    .branch_documents()
                    .ok_or(Err(AgentPatchError::Unauthorized))?;
                let managed = || owner.protects_worktree(record);
                let resolved = patch
                    .resolve(record, &metadata_revision, managed, &documents)
                    .map_err(Err)?;
                if patch.touches_worktree_binding() {
                    if !owner.worktree_binding_allowed(
                        &record.metadata.id,
                        record.metadata.worktree_binding.as_ref(),
                        resolved.worktree_binding(),
                    ) {
                        return Err(Err(AgentPatchError::Conflict));
                    }
                    *intent_roots.lock().unwrap() = Some((
                        record
                            .metadata
                            .worktree_binding
                            .as_ref()
                            .map(|b| b.root.clone()),
                        resolved.worktree_binding().map(|b| b.root.clone()),
                    ));
                }
                let _ = paths.send(resolved.clone());
                Ok(InternalMutation::AgentPatch {
                    patch,
                    paths: resolved,
                })
            }),
            recheck: Box::new(move |view| {
                if !admit(view.handle) {
                    return Err(Err(AgentPatchError::Unauthorized));
                }
                if let Some((existing_root, target_root)) = recheck_roots.lock().unwrap().as_ref() {
                    let id = view.handle.info.id.as_str();
                    if existing_root
                        .as_deref()
                        .is_some_and(|root| !view.organization.permits_root(root, id))
                        || target_root
                            .as_deref()
                            .is_some_and(|root| !view.organization.permits_root(root, id))
                    {
                        return Err(Err(AgentPatchError::Conflict));
                    }
                }
                Ok(())
            }),
            publish: Box::new(move |view, stored, _| {
                if let Some(stored) = stored {
                    crate::runtime::observed_status::mirror_agent_metadata_patch(
                        view.handle,
                        stored,
                        scope,
                        updates_summary,
                    );
                }
                Ok(())
            }),
            afterwards: Some(Box::new(move |_, _, saved| {
                let record = RevisionedSession {
                    metadata: saved.record.clone(),
                    revision: saved.revision.clone(),
                };
                if changes_plan {
                    mark_named_plan(&printed);
                }
                let turn = finisher.document_turn(&record.metadata.id);
                let _ = saved_record.send((record, turn));
            })),
        })
    });
    let outcome: Result<Result<(), AgentPatchError>, WriteFailure> = ticket.wait();
    // A saved patch is acknowledged even if its session ended meanwhile.
    if let Ok((record, turn)) = saved.try_recv() {
        let paths = documented.try_recv().ok().filter(|paths| paths.sets_plan());
        if let (Some(paths), Some(documents)) = (paths, writes.branch_documents()) {
            if let Err(error) = in_turn(turn, || Ok(paths.publish_plan(id, &documents))) {
                tracing::warn!(
                    session_id = id,
                    ?error,
                    "patched plan did not reach its branch"
                );
            }
        }
        return Ok(record);
    }
    match outcome {
        Ok(Err(error)) => Err(error),
        Err(WriteFailure::Superseded) => Err(AgentPatchError::Unauthorized),
        Err(WriteFailure::Store(StoreError::Conflict)) => Err(AgentPatchError::Conflict),
        Ok(Ok(())) | Err(_) => Err(AgentPatchError::Io(std::io::Error::other(
            "session store did not save the patch",
        ))),
    }
}

/// Checks a patch without saving it.
pub(super) fn validate_agent_patch_sql(
    writes: &SessionWrites,
    record: &RevisionedSession,
    envelope: &AgentPatchEnvelope,
) -> Result<(), AgentPatchError> {
    let documents = writes
        .branch_documents()
        .ok_or(AgentPatchError::Unauthorized)?;
    let managed = || writes.protects_worktree(record);
    envelope
        .patch
        .validate_record(record, &envelope.metadata_revision, managed, &documents)?;
    if envelope.patch.touches_worktree_binding() {
        let target = envelope.patch.target_worktree_binding(&record.metadata)?;
        if !writes.worktree_binding_allowed(
            &record.metadata.id,
            record.metadata.worktree_binding.as_ref(),
            target.as_ref(),
        ) {
            return Err(AgentPatchError::Conflict);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "sql_descriptive_tests.rs"]
pub(super) mod tests;
