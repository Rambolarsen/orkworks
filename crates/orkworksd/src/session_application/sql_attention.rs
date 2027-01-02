//! The SQL side of the attention, prompt, input and label writers.
//!
//! Each writer shares its rule and its live checks with the JSON path. Records
//! are saved first, so what a session shows never runs ahead of the store.
use super::attention_override::{
    override_change, override_event, override_refusal, publish_override, SessionAttentionOverride,
    NOT_LIVE,
};
use super::sql_writes::live_write::{Step, Ticket, View, Write, WriteFailure};
use super::sql_writes::SessionWrites;
use super::*;
use crate::metadata::attention_mutations::{AgentAttention, PromptStatus, SeenSummary};
use crate::metadata::internal_mutations::{Disposition, InternalMutation};
use crate::runtime::observed_status::{
    can_clear_input_summary, clear_live_attention_tuple, mirror_current_summary,
    AttentionWriteToken,
};
use crate::runtime::prompt_authority::registry;
use crate::runtime::session_runtime::{RuntimeGeneration, RuntimeIdentity};
use crate::session_store::StoreError;

pub(super) const RETRY_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
pub(super) const RETRY_LAST: std::time::Duration = std::time::Duration::from_secs(5);

/// One delivered line, classified by the terminal path.
pub(crate) struct InputTopic {
    pub(crate) line: String,
    pub(crate) label_line: String,
    pub(crate) label_worthy: bool,
    pub(crate) summary: Option<SeenSummary>,
    pub(crate) epoch: u64,
}

impl From<WriteFailure> for SessionError {
    fn from(failure: WriteFailure) -> Self {
        match failure {
            WriteFailure::Superseded | WriteFailure::Store(StoreError::Conflict) => Self::Conflict,
            WriteFailure::Store(StoreError::Missing) => Self::NotFound,
            // Not a conflict: the record may have changed.
            WriteFailure::Detached | WriteFailure::Store(_) => {
                Self::Internal("application operation failed")
            }
        }
    }
}

fn attention(intent: AttentionMutation) -> InternalMutation {
    InternalMutation::Attention(intent)
}

fn effect(disposition: &Disposition) -> &AttentionEffect {
    match disposition {
        Disposition::Attention(effect) => effect,
        _ => &AttentionEffect::None,
    }
}

fn native_id(handle: &SessionHandle) -> Option<&str> {
    handle.info.resume.as_ref()?.harness_session_id.as_deref()
}

/// An answer to a protected prompt keeps the summary, even though the prompt is
/// gone by the time its line is saved.
fn input_clears_summary(handle: &SessionHandle, input: u64) -> bool {
    can_clear_input_summary(handle) && handle.runtime.summary_kept_by_input != Some(input)
}

/// Submits again after a store failure. A step that no longer applies ends it.
pub(super) fn retry_until_saved(
    mut ticket: Ticket<()>,
    submit: impl Fn() -> Ticket<()> + Send + 'static,
) {
    let Ok(tasks) = tokio::runtime::Handle::try_current() else {
        return;
    };
    tasks.spawn(async move {
        let mut delay = RETRY_FIRST;
        while matches!(
            ticket.finish().await,
            Err(WriteFailure::Store(ref error)) if !matches!(error, StoreError::Missing)
        ) {
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_LAST);
            ticket = submit();
        }
    });
}

/// A hook named the new conversation after its reset was accepted.
const RESET_IDENTITY_CONFIDENCE: f64 = 0.98;

impl SessionApplication {
    /// `None` unless the open workspace keeps its sessions in SQLite.
    pub(crate) fn sql_writes(&self) -> Option<Arc<SessionWrites>> {
        let workspace = self.state.workspace.lock().unwrap();
        SessionWrites::for_workspace(&self.state, workspace.as_ref()?)
    }

    /// The harness and native conversation of a session. A SQL workspace answers
    /// from the live session, so terminal input never waits for the store.
    pub(super) fn harness_identity(&self, id: &str) -> Option<(String, Option<String>)> {
        let workspace = self.state.workspace.lock().unwrap();
        let workspace = workspace.as_ref()?;
        if workspace.metadata.sql_store().is_some() {
            let sessions = self.state.sessions.lock().unwrap();
            let handle = sessions.get(id)?;
            let harness = handle.info.harness_id.clone();
            return Some((
                harness.or_else(|| handle.info.harness.clone())?,
                native_id(handle).map(str::to_owned),
            ));
        }
        let metadata = workspace.metadata.read_session(id)?;
        Some((
            metadata.harness,
            metadata.resume.and_then(|resume| resume.harness_session_id),
        ))
    }

    pub(super) fn live_runtime(&self, id: &str) -> Option<RuntimeIdentity> {
        Some(self.live_position(id)?.0)
    }

    /// The runtime with its latest input and output, taken before waiting for
    /// the lane. Anything that arrives meanwhile is newer.
    fn live_position(&self, id: &str) -> Option<(RuntimeIdentity, u64, u64)> {
        let sessions = self.state.sessions.lock().unwrap();
        let runtime = &sessions.get(id)?.runtime;
        Some((
            runtime.identity(),
            runtime.input_generation,
            runtime.peon_output_revision,
        ))
    }

    pub(crate) fn record_user_input_topic_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        topic: InputTopic,
    ) {
        let position = {
            let mut sessions = self.state.sessions.lock().unwrap();
            sessions.get_mut(id).map(|handle| {
                handle.runtime.topic_lines += 1;
                (handle.runtime.identity(), handle.runtime.input_generation)
            })
        };
        let Some((runtime, input)) = position else {
            return;
        };
        let session = id.to_owned();
        writes
            .submit(id, runtime, move |view| {
                let InputTopic {
                    line,
                    label_line,
                    label_worthy,
                    summary,
                    epoch,
                } = topic;
                Step::Write(Write {
                    intent: attention(AttentionMutation::UserInputTopic {
                        line: label_line,
                        label_worthy,
                        summary: summary.filter(|_| input_clears_summary(view.handle, input)),
                    }),
                    admitted: None,
                    recheck: Box::new(|_| Ok(())),
                    publish: Box::new(publish_topic),
                    afterwards: Some(Box::new(move |state, _, saved| {
                        // Uses the decision that seeded the label, so the hint
                        // and the label cannot disagree.
                        if saved.published && seeded_label(saved.disposition) {
                            crate::runtime::terminal_runtime::queue_input_label_hint(
                                state, &session, line, epoch,
                            );
                        }
                    })),
                })
            })
            .detach();
    }

    pub(super) fn reset_topic_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        summary: Option<SeenSummary>,
        epoch: u64,
    ) {
        let position = {
            let mut sessions = self.state.sessions.lock().unwrap();
            sessions.get_mut(id).map(|handle| {
                let runtime = &mut handle.runtime;
                runtime.topic_resets += 1;
                (
                    runtime.identity(),
                    runtime.input_generation,
                    runtime.topic_resets,
                    runtime.topic_lines,
                    handle.info.label.clone(),
                )
            })
        };
        let Some((runtime, input, resets, lines, label)) = position else {
            return;
        };
        let id = id.to_owned();
        let submit = move |again: bool| {
            let (summary, label) = (summary.clone(), label.clone());
            writes.submit(&id, runtime.clone(), move |view| {
                // By a second attempt, a newer reset or line may have set the label.
                let replaced = move |view: &View<'_>| {
                    let renamed =
                        view.handle.runtime.topic_lines != lines && view.handle.info.label != label;
                    again && (view.handle.runtime.topic_resets != resets || renamed)
                };
                if replaced(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent: attention(AttentionMutation::ResetTopic {
                        summary: summary.filter(|_| input_clears_summary(view.handle, input)),
                        // A title asked for since then, and saved, stays.
                        keep_label: again && view.handle.runtime.titled_epoch > epoch,
                    }),
                    admitted: None,
                    recheck: Box::new(move |view| (!replaced(view)).then_some(()).ok_or(())),
                    publish: Box::new(|view, stored, disposition| {
                        if let Some(stored) = stored {
                            view.handle.info.label.clone_from(&stored.label);
                        }
                        publish_topic(view, stored, disposition);
                    }),
                    afterwards: None,
                })
            })
        };
        retry_until_saved(submit(false), move || submit(true));
    }

    pub(super) fn apply_idle_timeout_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        expected_generation: Option<RuntimeGeneration>,
    ) {
        // The Peon loop selects this session again on its next pass.
        if writes.is_writing(id) {
            return;
        }
        let Some((runtime, input, output)) = self.live_position(id).filter(|(runtime, ..)| {
            expected_generation.is_none_or(|expected| runtime.run_generation == expected)
        }) else {
            return;
        };
        let session = id.to_owned();
        writes
            .submit(id, runtime, move |view| {
                let idle = move |view: &View<'_>| {
                    view.handle.runtime.input_generation == input
                        && view.handle.runtime.peon_output_revision == output
                        && !registry().is_active(&session)
                        && may_time_out(view.handle)
                };
                if !idle(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent: attention(AttentionMutation::IdleTimeout),
                    admitted: None,
                    recheck: Box::new(move |view| idle(view).then_some(()).ok_or(())),
                    publish: Box::new(|view, stored, _| {
                        if stored.is_some() {
                            crate::runtime::observed_status::apply_process_transition_to_handle(
                                &mut view.handle.info,
                                &mut view.handle.runtime.attention_owner,
                                &crate::runtime::observed_status::process_transition_fields(
                                    crate::runtime::observed_status::ProcessTransition::IdleTimeout,
                                ),
                            );
                        }
                    }),
                    afterwards: None,
                })
            })
            .detach();
    }

    /// Waits for the write, which keeps the Peon attempt current meanwhile.
    pub(super) fn persist_input_label_sql(
        &self,
        writes: Arc<SessionWrites>,
        context: AttemptContextView,
        label: String,
        captured_epoch: u64,
        from_initial_prompt: bool,
        contextual: bool,
        still_admitted: impl FnOnce() -> bool + Send + 'static,
    ) -> bool {
        let id = context.session_id().to_owned();
        let runtime = context.attempt().runtime_identity.clone();
        let current = move |view: &View<'_>| {
            view.label_epoch == captured_epoch && context.is_current_with_session(view.handle)
        };
        writes
            .submit(&id, runtime, move |view| {
                if !current(view) {
                    return Step::Done(false);
                }
                Step::Write(Write {
                    intent: attention(AttentionMutation::PeonInputLabel {
                        label,
                        from_initial_prompt,
                        contextual,
                    }),
                    admitted: Some(Box::new(|| still_admitted().then_some(()).ok_or(false))),
                    recheck: Box::new(move |view| current(view).then_some(()).ok_or(false)),
                    publish: Box::new(|view, stored, _| {
                        stored.is_some_and(|stored| {
                            view.handle.info.label.clone_from(&stored.label);
                            true
                        })
                    }),
                    afterwards: None,
                })
            })
            .wait()
            .unwrap_or(false)
    }

    pub(super) fn attention_override_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        expected_workspace: &str,
        target: Option<ManualAttention>,
        dismissed_at: Option<&str>,
    ) -> Result<SessionAttentionOverride, SessionError> {
        let path = {
            let workspace = self.state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .ok_or(SessionError::Conflict)?
                .path
                .clone()
        };
        let path = path.canonicalize().map_err(|_| SessionError::Conflict)?;
        if path.to_string_lossy() != expected_workspace {
            return Err(SessionError::Conflict);
        }
        let Some(runtime) = self.live_runtime(id) else {
            return Err(self.missing_override_target(id));
        };
        let (session, dismissed_at) = (id.to_owned(), dismissed_at.map(str::to_owned));
        let ticket = writes.submit(id, runtime, move |view| {
            let dismiss = dismissed_at.is_some();
            if let Err(refusal) = override_refusal(view.handle, dismissed_at.as_deref()) {
                return Step::Done(Err(refusal));
            }
            Step::Write(Write {
                intent: attention(AttentionMutation::Override(override_change(
                    target,
                    dismissed_at.as_deref(),
                ))),
                admitted: None,
                recheck: Box::new(move |view| {
                    override_refusal(view.handle, dismissed_at.as_deref()).map_err(Err)
                }),
                publish: Box::new(move |view, stored, disposition| {
                    publish_override(view.handle, stored, effect(disposition), dismiss)
                }),
                afterwards: Some(Box::new(move |_, files, saved| {
                    files.append_event(&session, &override_event(saved.record, target, dismiss));
                })),
            })
        });
        ticket.wait().unwrap_or_else(|failure| {
            Err(match failure {
                WriteFailure::Superseded => NOT_LIVE,
                WriteFailure::Store(StoreError::Missing) => SessionError::NotFound,
                _ => SessionError::Internal("Could not save session status override."),
            })
        })
    }

    fn missing_override_target(&self, id: &str) -> SessionError {
        let store = {
            let workspace = self.state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .and_then(|workspace| workspace.metadata.sql_store().cloned())
        };
        let (Some(store), Ok(tasks)) = (store, tokio::runtime::Handle::try_current()) else {
            return SessionError::Conflict;
        };
        match tasks.block_on(store.get(id.to_owned())) {
            Ok(Some(_)) => NOT_LIVE,
            Ok(None) => SessionError::NotFound,
            Err(_) => SessionError::Internal("Could not save session status override."),
        }
    }

    pub(super) fn apply_attention_signal_sql(
        &self,
        writes: Arc<SessionWrites>,
        signal: AttentionMergeSignal,
    ) -> Result<metadata::AttentionMergeResult, SessionError> {
        use metadata::AttentionMergeResult::{Accepted, Ignored};
        let id = signal.session_id.clone();
        // Input is newer than this report only if it arrived first, so both are
        // placed under the same guard.
        let sessions = self.state.sessions.lock().unwrap();
        let position = sessions.get(&id).ok_or(SessionError::NotFound)?;
        let accepted_input_at = position.runtime.accepted_input_at;
        let prompt_input_revision = position.runtime.next_prompt.input_revision();
        let ticket = writes.submit(&id, position.runtime.identity(), move |view| {
            // The view only shows live sessions.
            let admit = move |handle: &mut SessionHandle,
                              signal: &AttentionMergeSignal,
                              rearm_capacity: bool| {
                match admit_attention_signal(
                    Some(handle),
                    signal,
                    accepted_input_at,
                    rearm_capacity,
                    |_| Ok(()),
                ) {
                    Ok(None) => Ok(()),
                    Ok(Some(stop)) => Err(Ok(stop)),
                    Err(error) => Err(Err(error)),
                }
            };
            if let Err(stop) = admit(view.handle, &signal, true) {
                return Step::Done(stop);
            }
            let report = AgentAttention {
                status: signal.observed_status.clone(),
                message: signal.message.clone(),
                plan_path: signal.plan_path.clone(),
                timestamp: signal.timestamp.clone(),
                source: signal.merge_source().to_owned(),
                confidence: signal.confidence,
                activate_work_hook: signal.activate_work_hook,
            };
            let signal = Arc::new(signal);
            let checked = signal.clone();
            Step::Write(Write {
                intent: attention(AttentionMutation::Agent(report.clone())),
                admitted: None,
                recheck: Box::new(move |view| admit(view.handle, &checked, false)),
                publish: Box::new(move |view, stored, disposition| {
                    if stored.is_none() {
                        return Ok(Ignored);
                    }
                    bind_accepted_attention(view.handle, stored, &signal);
                    // Keep the accepted attention report, but a completion that
                    // arrived before newer typing cannot offer a fresh draft.
                    if view.handle.runtime.next_prompt.input_revision() != prompt_input_revision
                        && view.handle.info.attention_origin() == Some("harness_hook")
                        && view.handle.info.attention.as_deref() == Some("idle")
                    {
                        view.handle.runtime.next_prompt.block_hook_completion(
                            view.handle.info.provenance.attention_updated_at.clone(),
                        );
                    }
                    if matches!(
                        effect(disposition),
                        AttentionEffect::Agent { plan_changed: true }
                    ) {
                        view.state.updates.session_inputs_changed();
                    }
                    Ok(Accepted)
                }),
                afterwards: Some(Box::new(move |_, files, saved| {
                    files.append_agent_attention_event(
                        &saved.record.id,
                        &saved.record.status,
                        &report,
                    );
                })),
            })
        });
        drop(sessions);
        ticket.wait()?
    }

    pub(super) fn apply_prompt_attention_sql(
        &self,
        writes: Arc<SessionWrites>,
        report: PromptReport,
        write_attempted: &mut bool,
    ) -> Result<(), SessionError> {
        let ticket = {
            // Receipt order and lane order must agree, so both are taken here.
            let _transition = self.state.prompt_transition_lock.lock().unwrap();
            let _workspace = self.state.workspace.lock().unwrap();
            let mut sessions = self.state.sessions.lock().unwrap();
            let handle = sessions
                .get_mut(&report.id)
                .filter(|handle| handle_is_active_for_harness(handle, report.harness_id))
                .ok_or(SessionError::EmptyBadRequest)?;
            let receipt = report.receive(handle)?;
            let runtime = handle.runtime.identity();
            let committed_input_at = handle.runtime.committed_input_at;
            let (application, owner) = (Self::new(self.state.clone()), writes.clone());
            *write_attempted = true;
            writes.submit(&report.id.clone(), runtime, move |view| {
                application.prompt_step(owner, report, receipt, committed_input_at, view)
            })
        };
        ticket.wait()?
    }

    fn prompt_step(
        self,
        writes: Arc<SessionWrites>,
        report: PromptReport,
        receipt: PromptReportReceipt,
        committed_input_at: Option<chrono::DateTime<chrono::Utc>>,
        view: &mut View<'_>,
    ) -> Step<Result<(), SessionError>> {
        let report = Arc::new(report);
        let checked = report.clone();
        let admit = move |handle: &mut SessionHandle| {
            // Writes ahead of this one may have accepted something newer. Input
            // that arrived later has its own place behind this prompt.
            let (observed_at, sequence) = (checked.observed_at, receipt.sequence);
            let answered_at = committed_input_at.max(handle.runtime.answered_in_lane_at);
            if prompt_stale(handle, observed_at, sequence, answered_at)
                || !handle_is_active_for_harness(handle, checked.harness_id)
            {
                return Err(SessionError::EmptyBadRequest);
            }
            let native = native_id(handle).map(str::to_owned);
            checked.admit(handle, native.as_deref(), receipt)
        };
        let (next_kind, status) = match admit(view.handle) {
            Ok(Some(next_kind)) => next_kind,
            Ok(None) => return Step::Done(Ok(())),
            Err(error) => return Step::Done(Err(error)),
        };
        Step::Write(Write {
            intent: attention(AttentionMutation::Prompt(status)),
            admitted: None,
            recheck: Box::new(move |view| match admit(view.handle) {
                Ok(Some(kind)) if kind == (next_kind, status) => Ok(()),
                Ok(_) => Err(Err(SessionError::Conflict)),
                Err(error) => Err(Err(error)),
            }),
            publish: Box::new(move |view, stored, _| {
                let published =
                    report.publish(view.state, view.handle, stored, next_kind, receipt.sequence);
                if published.is_err() && stored.is_some() {
                    if let Some(shown) = view.handle.runtime.attention_owner.snapshot() {
                        self.clear_prompt_sql(writes, report.id.clone(), view.handle, shown, false);
                    }
                }
                published
            }),
            afterwards: None,
        })
    }

    /// Authority ends now. Only the saved prompt state follows later, so its
    /// outcome does not decide whether the revocation succeeded.
    pub(super) fn revoke_prompt_authority_sql(
        &self,
        writes: &Arc<SessionWrites>,
        id: &str,
        generation: &str,
        handle: &SessionHandle,
    ) {
        let current = handle.runtime.attention_owner.snapshot();
        // Revoking also drops a reset that may still have had a prompt to clear.
        // Once that reset has begun, only what it noted belongs to the prompt.
        let shown = if registry().is_active(id) || handle.runtime.claude_native {
            current
        } else if registry().reset_owes_prompt_clear(id) {
            registry().note_reset_attention(id, current)
        } else {
            None
        };
        registry().revoke(id, generation);
        if let Some(shown) = shown {
            self.clear_prompt_sql(
                writes.clone(),
                id.to_owned(),
                handle,
                shown,
                handle.runtime.claude_native,
            );
        }
    }

    /// Retires a saved prompt whose authority is gone, and retries until the
    /// store takes it or something newer replaces it.
    fn clear_prompt_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: String,
        handle: &SessionHandle,
        shown: AttentionWriteToken,
        revoke_native: bool,
    ) {
        let runtime = handle.runtime.identity();
        let session = id.clone();
        let submit = move || {
            let (id, shown) = (session.clone(), shown.clone());
            writes.submit(&session, runtime.clone(), move |view| {
                let unreplaced = move |view: &View<'_>| {
                    // A native save may have held a grant at revocation. Its
                    // mirror advances the token before this cleanup gets the lane.
                    // A committed but unpublished notification instead needs
                    // token-based cleanup even when the live tuple was empty.
                    if revoke_native && registry().generation_for_launch(&id).is_none() {
                        return Self::native_claude_tuple(view.handle)
                            || (view.handle.runtime.attention_owner.owns(&shown)
                                && view.handle.runtime.active_prompt_kind.is_some());
                    }
                    view.handle.runtime.attention_owner.owns(&shown) && !registry().is_active(&id)
                };
                if !unreplaced(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent: attention(AttentionMutation::ClearPrompt),
                    admitted: None,
                    recheck: Box::new(move |view| unreplaced(view).then_some(()).ok_or(())),
                    publish: Box::new(|view, stored, _| publish_prompt_clear(view, stored)),
                    afterwards: None,
                })
            })
        };
        retry_until_saved(submit(), submit);
    }

    /// Moves an acknowledged conversation reset to its end, one write at a time.
    /// Each step reads how far the reset got, so concurrent callers are safe.
    pub(super) fn settle_prompt_reset_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        schedule_retry: bool,
    ) {
        registry().deactivate_for_reset(id);
        let (Some(runtime), Ok(tasks)) =
            (self.live_runtime(id), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let (application, session) = (Self::new(self.state.clone()), id.to_owned());
        let submit = move || {
            let step = Self::new(application.state.clone());
            let (owner, id) = (writes.clone(), session.clone());
            writes.submit(&session, runtime.clone(), move |view| {
                step.prompt_reset_step(owner, id, view)
            })
        };
        let mut ticket = submit();
        let (application, id) = (Self::new(self.state.clone()), id.to_owned());
        tasks.spawn(async move {
            loop {
                match ticket.finish().await {
                    Ok(true) => ticket = submit(),
                    Err(WriteFailure::Store(_)) if schedule_retry => {
                        return application.schedule_prompt_identity_reset_retry(&id);
                    }
                    _ => return,
                }
            }
        });
    }

    /// Yields whether another step may follow.
    fn prompt_reset_step(
        self,
        writes: Arc<SessionWrites>,
        id: String,
        view: &mut View<'_>,
    ) -> Step<bool> {
        // Only the caller acknowledges. A step must not accept a later reset
        // whose command has not been delivered yet.
        let Some(candidate) = registry()
            .reset_acknowledged(&id)
            .then(|| registry().acknowledge_reset(&id))
            .flatten()
        else {
            return Step::Done(false);
        };
        // Read in the lane, so it includes the reset command's own input.
        let shown = view.handle.runtime.attention_owner.snapshot();
        let shown = registry().note_reset_attention(&id, shown);
        let current = move |handle: &SessionHandle| {
            shown
                .as_ref()
                .is_none_or(|shown| handle.runtime.attention_owner.owns(shown))
        };
        let live = native_id(view.handle).map(str::to_owned);
        let pending = {
            let id = id.clone();
            move || {
                registry()
                    .reset_acknowledged(&id)
                    .then_some(())
                    .ok_or(false)
            }
        };
        match &candidate {
            None if live.is_some() => {
                return Step::Write(Write {
                    intent: attention(AttentionMutation::RetirePromptIdentity),
                    admitted: None,
                    recheck: Box::new(move |view| {
                        pending()?;
                        (native_id(view.handle) == live.as_deref())
                            .then_some(())
                            .ok_or(true)
                    }),
                    publish: Box::new(|view, _, _| {
                        if let Some(resume) = view.handle.info.resume.as_mut() {
                            resume.harness_session_id = None;
                        }
                        true
                    }),
                    afterwards: None,
                });
            }
            Some(candidate) if live.as_ref() != Some(candidate) => {
                let source = view.handle.info.harness_id.as_deref();
                let source = match source.or(view.handle.info.harness.as_deref()) {
                    Some("claude-code") => "claude_hook",
                    Some("copilot") => "copilot_hook",
                    _ => return Step::Done(false),
                };
                let (candidate, timestamp) = (candidate.clone(), iso_now());
                let captured_at = timestamp.clone();
                return Step::Write(Write {
                    intent: InternalMutation::HarnessReport {
                        report: metadata::HarnessSessionReport {
                            harness_session_id: candidate.clone(),
                            source: source.into(),
                            confidence: RESET_IDENTITY_CONFIDENCE,
                        },
                        timestamp,
                        allow_codex_identity_replacement: false,
                    },
                    admitted: None,
                    recheck: Box::new(move |view| {
                        pending()?;
                        (native_id(view.handle) == live.as_deref())
                            .then_some(())
                            .ok_or(true)
                    }),
                    publish: Box::new(move |view, stored, _| {
                        let resume = stored.and_then(|stored| stored.resume.as_ref());
                        if let Some(resume) = resume {
                            super::sql_runtime::publish_identity(view.handle, resume);
                        }
                        native_id(view.handle) == Some(candidate.as_str())
                    }),
                    afterwards: Some(Box::new(move |_, files, saved| {
                        files.append_identity_event(
                            saved.record,
                            RESET_IDENTITY_CONFIDENCE,
                            &captured_at,
                        );
                    })),
                });
            }
            _ => {}
        }
        if !registry().reset_prompt_tuple_clear_applied(&id) && !current(view.handle) {
            registry().mark_reset_prompt_tuple_clear_applied(&id);
        }
        if !registry().reset_prompt_tuple_clear_applied(&id) {
            return Step::Write(Write {
                intent: attention(AttentionMutation::ClearPrompt),
                admitted: None,
                recheck: Box::new(move |view| {
                    pending()?;
                    current(view.handle).then_some(()).ok_or(true)
                }),
                publish: Box::new(move |view, stored, _| {
                    publish_prompt_clear(view, stored);
                    registry().mark_reset_prompt_tuple_clear_applied(&id)
                }),
                afterwards: None,
            });
        }
        let Some(commit) = registry().complete_reset(&id) else {
            return Step::Done(false);
        };
        let Some(queued) = commit.queued_prompt_wait else {
            return Step::Done(false);
        };
        let answered = {
            let queued = queued.clone();
            move |handle: &SessionHandle| {
                queued.superseded_by_committed_input(
                    handle.runtime.committed_input_sequence,
                    commit.reset_submission_input_sequence,
                )
            }
        };
        if answered(view.handle) {
            registry().finish_queued_prompt_wait(&id, queued.receipt_sequence);
            return Step::Done(false);
        }
        let Some(((harness, generation), native)) = registry().generation_for_launch(&id).zip(live)
        else {
            return Step::Done(false);
        };
        if !registry().native_id_matches(&id, &harness, &generation, &native) {
            return Step::Done(false);
        }
        Step::Write(Write {
            intent: attention(AttentionMutation::Prompt(PromptStatus::Wait)),
            admitted: None,
            recheck: Box::new(move |view| {
                pending()?;
                // Go again: the next step retires an answered prompt.
                (!answered(view.handle)).then_some(()).ok_or(true)
            }),
            publish: Box::new(move |view, stored, _| {
                if registry().activate(&id, &harness, &generation, &native) {
                    publish_queued_prompt_wait(view.state, &id, view.handle, stored, &queued);
                    // A newer prompt queued meanwhile stays for the next step.
                    !registry().finish_queued_prompt_wait(&id, queued.receipt_sequence)
                } else {
                    if stored.is_some() {
                        if let Some(shown) = view.handle.runtime.attention_owner.snapshot() {
                            self.clear_prompt_sql(writes, id, view.handle, shown, false);
                        }
                    }
                    false
                }
            }),
            afterwards: None,
        })
    }
}

fn seeded_label(disposition: &Disposition) -> bool {
    matches!(
        effect(disposition),
        AttentionEffect::Topic {
            seeded_label: true,
            ..
        }
    )
}

fn publish_topic(
    view: &mut View<'_>,
    stored: Option<&metadata::SessionMetadata>,
    disposition: &Disposition,
) {
    let Some(stored) = stored else {
        return;
    };
    if seeded_label(disposition) {
        view.handle.info.label.clone_from(&stored.label);
    }
    if matches!(
        effect(disposition),
        AttentionEffect::Topic {
            summary_cleared: true,
            ..
        }
    ) {
        mirror_current_summary(&mut view.handle.info, stored);
    }
}

fn publish_prompt_clear(view: &mut View<'_>, stored: Option<&metadata::SessionMetadata>) {
    if let Some(stored) = stored {
        clear_live_attention_tuple(view.handle, Some(stored.provenance.clone()));
    }
}

#[cfg(test)]
#[path = "sql_attention_tests.rs"]
pub(crate) mod tests;

// Called on a blocking worker. Both stores use the same admission rule and
// prompt mutation. Never wait for a SQL lane holding a transition lock.
impl SessionApplication {
    pub(crate) fn publish_claude(
        &self,
        id: &str,
        runtime: RuntimeIdentity,
        status: PromptStatus,
        current: impl Fn(&SessionHandle) -> bool + Send + 'static,
    ) {
        let admit = move |h: &SessionHandle| {
            h.runtime.claude_native
                && handle_is_active_for_harness(h, "claude-code")
                && h.runtime.active_prompt_kind.is_none()
                && !matches!(h.info.attention_source(), Some("user" | "agent"))
                && !matches!(
                    h.info.attention.as_deref(),
                    Some("needs_you" | "blocked" | "failed" | "capped")
                )
                && current(h)
        };
        let mirror = |h: &mut SessionHandle, meta: &metadata::SessionMetadata| {
            h.pending_work_signal = None;
            h.runtime.clear_auto_archive_warning();
            crate::runtime::observed_status::mirror_committed_attention(
                h,
                meta,
                crate::runtime::observed_status::AttentionMirrorOptions::prompt_commit(None),
            );
        };
        if let Some(writes) = self.sql_writes() {
            let result = writes
                .submit(id, runtime, move |view| {
                    if !admit(view.handle) {
                        return Step::Done(false);
                    }
                    Step::Write(Write {
                        intent: attention(AttentionMutation::Prompt(status)),
                        admitted: None,
                        recheck: Box::new(move |v| admit(v.handle).then_some(()).ok_or(false)),
                        publish: Box::new(move |v, stored, _| {
                            if let Some(meta) = stored {
                                mirror(v.handle, meta);
                                true
                            } else {
                                false
                            }
                        }),
                        afterwards: None,
                    })
                })
                .wait();
            if matches!(result, Ok(true)) {
                self.state.updates.status_changed();
            }
            return;
        }
        let _transition = self.state.prompt_transition_lock.lock().unwrap();
        let workspace = self.state.workspace.lock().unwrap();
        let Some(ws) = workspace.as_ref() else { return };
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions
            .get_mut(id)
            .filter(|h| h.runtime.matches_identity(&runtime) && admit(h))
        else {
            return;
        };
        if let Ok(Some(record)) = ws.metadata.merge_prompt_authority_status_record(id, status) {
            mirror(handle, &record.metadata);
            self.state.updates.status_changed();
        }
    }
}
