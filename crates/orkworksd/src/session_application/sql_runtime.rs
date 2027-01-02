//! The SQL side of what a running session reports about itself: its terminal
//! status and output, Peon's findings, and its native identity and title.
//!
//! The PTY driver never waits for the store. It leaves its evidence in the
//! session's lane, in the order it arrived, and goes on with the next bytes.
use super::identity_completion::Completion;
use super::sql_attention::retry_until_saved;
use super::sql_writes::live_write::{
    SessionIntent, SessionWrite, Step, Ticket, View, Write, WriteFailure,
};
use super::sql_writes::SessionWrites;
use super::*;
use crate::metadata::attention_mutations::terminal_status_may_replace;
use crate::metadata::internal_mutations::{Disposition, InternalMutation, PeonPolicy};
use crate::runtime::observed_status::{mirror_committed_attention, AttentionMirrorOptions};
use crate::runtime::prompt_authority::registry;
use crate::runtime::terminal_status::{Profile, Status};
use crate::session_store::StoreError;

/// One finished Peon pass over a range of output.
pub(super) struct PeonFindings {
    pub(super) context: AttemptContextView,
    pub(super) capture: PeonOutputCaptureIdentity,
    pub(super) inference: peon::PeonInference,
    pub(super) provider: Option<crate::providers::ProviderObservation>,
    pub(super) history_summary: Option<String>,
    pub(super) timestamp: String,
}

/// A reported identity that is saved, or that holds its place in the lane.
pub(super) enum IdentityReport {
    Settled(Completion),
    Saving(Ticket<Completion>),
}

impl IdentityReport {
    /// A reporter may give up first. Its accepted identity is still saved.
    pub(super) async fn finish(self) -> Result<Completion, IdentityFailure> {
        let ticket = match self {
            Self::Settled(completion) => return Ok(completion),
            Self::Saving(ticket) => ticket,
        };
        let saved = tokio::spawn(ticket.finish());
        match saved.await.map_err(|_| IdentityFailure::Permanent)? {
            Ok(completion) => Ok(completion),
            Err(WriteFailure::Store(StoreError::Missing)) => Ok(unsaved_identity(
                metadata::HarnessSessionMergeResult::NotFound,
            )),
            Err(WriteFailure::Superseded | WriteFailure::Detached) => {
                Err(IdentityFailure::Superseded)
            }
            Err(WriteFailure::Store(error)) if error.is_temporary() => {
                Err(IdentityFailure::Temporary)
            }
            Err(WriteFailure::Store(_)) => Err(IdentityFailure::Permanent),
        }
    }
}

#[derive(Debug)]
pub(super) enum IdentityFailure {
    /// The workspace was replaced.
    Superseded,
    /// The same report may succeed later.
    Temporary,
    Permanent,
}

fn unsaved_identity(result: metadata::HarnessSessionMergeResult) -> Completion {
    Completion::new(metadata::HarnessSessionMerge::status(result), None)
}

pub(super) enum PeonSaved {
    /// Newer input or another runtime replaced the attempt.
    Superseded,
    Saved,
    Held {
        permanent: bool,
    },
    Failed,
}

/// Terminal status applies only to an active session of the tool that sends it.
pub(super) fn accepts_terminal_status(handle: &SessionHandle, profile: Profile) -> bool {
    let harness = handle.info.harness_id.as_deref();
    handle.info.lifecycle == "alive"
        && handle.info.lifecycle_phase == "active"
        && harness.or(handle.info.harness.as_deref()) == Some(profile.harness())
}

pub(super) fn shows_replaceable_status(
    handle: &SessionHandle,
    profile: Profile,
    status: Status,
) -> bool {
    terminal_status_may_replace(
        status.observed_status(),
        profile.origin(),
        handle.info.attention_source().unwrap_or("unknown"),
        handle.info.attention_origin().unwrap_or("legacy_unknown"),
    )
}

/// The driver delivers a status before it records the same PTY chunk. Rechecking
/// that fresh window lets a renewed quota row still win, while returning
/// `true` lets the driver refine the boundary to the exact Working frame inside
/// the same read.
pub(super) fn recheck_capacity(
    handle: &mut SessionHandle,
    profile: Profile,
    status: Status,
) -> bool {
    profile == Profile::Antigravity
        && status == Status::Working
        && handle.capacity.session_only_latch
        && handle
            .capacity
            .rearm_session_only_work_recheck(handle.output_buffer.revision())
}

impl SessionApplication {
    pub(super) fn apply_terminal_status_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        generation: u64,
        status: Status,
    ) -> (bool, bool) {
        let mut sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions
            .get_mut(id)
            .filter(|handle| handle.runtime.run_generation() == generation)
        else {
            return (false, false);
        };
        let Some(profile) = handle.runtime.terminal_status_profile else {
            return (false, false);
        };
        if !accepts_terminal_status(handle, profile)
            || (status == Status::Unknown && !handle.runtime.terminal_status_active)
        {
            return (false, false);
        }
        // Both belong to this moment in the output, not to the save.
        handle.runtime.terminal_status_active = true;
        let mut rearmed = false;
        if shows_replaceable_status(handle, profile, status) {
            // Native output is newer than any previous completion, even while
            // the new status is waiting for the SQL writer.
            handle.runtime.next_prompt.clear();
            handle.runtime.next_prompt.codex_done = None;
            rearmed = recheck_capacity(handle, profile, status);
        }
        handle.runtime.terminal_status_sequence += 1;
        let sequence = handle.runtime.terminal_status_sequence;
        let input_revision = handle.runtime.next_prompt.input_revision();
        let runtime = handle.runtime.identity();
        let session = id.to_owned();
        // What this status was about to replace. The tool sends it once, so a
        // failed save is tried again until something newer is shown.
        let replaces = Arc::new(Mutex::new(handle.runtime.attention_owner.snapshot()));
        let submit = move |retry: bool| {
            let replaces_at_turn = replaces.clone();
            let replaces = replaces.clone();
            let current = move |view: &View<'_>| {
                accepts_terminal_status(view.handle, profile)
                    && shows_replaceable_status(view.handle, profile, status)
                    && (!retry
                        || (view.handle.runtime.terminal_status_sequence == sequence
                            && replaces.lock().unwrap().as_ref().is_none_or(|shown| {
                                view.handle.runtime.attention_owner.owns(shown)
                            })))
            };
            let first = (!retry).then(|| replaces_at_turn.clone());
            writes.submit(&session, runtime.clone(), move |view| {
                if let Some(first) = first {
                    *first.lock().unwrap() = view.handle.runtime.attention_owner.snapshot();
                }
                if !current(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent: InternalMutation::Attention(AttentionMutation::TerminalStatus {
                        observed: status.observed_status(),
                        origin: profile.origin(),
                    }),
                    admitted: None,
                    recheck: Box::new(move |view| current(view).then_some(()).ok_or(())),
                    publish: Box::new(move |view, stored, _| {
                        if let Some(stored) = stored {
                            // Observe the preceding committed status in the lane,
                            // not the potentially older status at arrival time.
                            let codex_done = status == Status::CodexDone
                                && profile == Profile::Codex
                                && view.handle.runtime.terminal_status_sequence == sequence
                                && view.handle.runtime.next_prompt.committed_terminal_sequence
                                    == sequence.checked_sub(1)
                                && view.handle.runtime.next_prompt.input_revision()
                                    == input_revision
                                && view.handle.info.attention_origin() == Some(profile.origin())
                                && view.handle.info.observed_status.as_deref() == Some("working");
                            let options = AttentionMirrorOptions::native_terminal_status(
                                status.attention_reason(),
                            );
                            mirror_committed_attention(view.handle, stored, options);
                            view.handle.runtime.next_prompt.committed_terminal_sequence =
                                Some(sequence);
                            view.handle.runtime.next_prompt.codex_done = if codex_done {
                                stored
                                    .provenance
                                    .attention_updated_at
                                    .clone()
                                    .map(|stamp| (generation, stamp))
                            } else {
                                None
                            };
                            view.state.updates.output_changed();
                        }
                    }),
                    afterwards: None,
                })
            })
        };
        retry_until_saved(submit(false), move || submit(true));
        (true, rearmed)
    }

    /// The promotion is inferred from output, so anything saved since then wins.
    pub(super) fn commit_working_sql(
        &self,
        writes: Arc<SessionWrites>,
        id: &str,
        expected_generation: Option<u64>,
    ) -> bool {
        let sessions = self.state.sessions.lock().unwrap();
        let Some(handle) = sessions.get(id).filter(|handle| {
            expected_generation.is_none_or(|expected| handle.runtime.run_generation() == expected)
        }) else {
            return false;
        };
        let shown = handle.runtime.attention_owner.snapshot();
        let current = move |view: &View<'_>| {
            may_commit_working(view.handle)
                && shown
                    .as_ref()
                    .is_none_or(|shown| view.handle.runtime.attention_owner.owns(shown))
        };
        writes
            .submit(id, handle.runtime.identity(), move |view| {
                if !current(view) {
                    return Step::Done(());
                }
                Step::Write(Write {
                    intent: InternalMutation::Attention(AttentionMutation::CommittedWorking),
                    admitted: None,
                    recheck: Box::new(move |view| current(view).then_some(()).ok_or(())),
                    publish: Box::new(|view, stored, _| {
                        if let Some(stored) = stored {
                            let fields = crate::runtime::observed_status::process_transition_fields(
                                crate::runtime::observed_status::ProcessTransition::CommittedWorking,
                            );
                            publish_process_transition(view.handle, &fields, Some(stored));
                        }
                    }),
                    afterwards: None,
                })
            })
            .detach();
        true
    }

    /// Output belongs to the session, so its time is kept even if the tool has
    /// just exited. An older time never replaces a newer one.
    pub(super) fn persist_output_recency_sql(
        writes: &Arc<SessionWrites>,
        id: &str,
        timestamp: String,
    ) {
        writes
            .submit_for_session(
                id,
                SessionWrite {
                    intent: SessionIntent::Ready(InternalMutation::OutputRecency(timestamp)),
                    publish: Box::new(|_, _, _| ()),
                    afterwards: None,
                },
            )
            .detach();
    }

    /// Waits for the save, which keeps the attempt current meanwhile.
    pub(super) fn persist_peon_findings_sql(
        &self,
        writes: &Arc<SessionWrites>,
        findings: PeonFindings,
    ) -> PeonSaved {
        let PeonFindings {
            context,
            capture,
            mut inference,
            provider,
            history_summary,
            timestamp,
        } = findings;
        let id = context.session_id().to_owned();
        let runtime = context.attempt().runtime_identity.clone();
        let native_id = inference.harness_session_id.take();
        let confidence = inference.confidence;
        let session = id.clone();
        // Work reported or authority changed meanwhile may need another policy.
        let policy = move |view: &View<'_>| {
            let runtime = &view.handle.runtime;
            (context.is_current_with_session(view.handle) && capture.is_current_for(runtime))
                .then(|| peon_policy(&session, view.handle))
        };
        let (checkpoint, observed_at) = (history_summary.clone(), timestamp.clone());
        let ticket = writes.submit(&id, runtime, move |view| {
            let Some(chosen) = policy(view) else {
                return Step::Done(PeonSaved::Superseded);
            };
            Step::Write(Write {
                intent: InternalMutation::Peon {
                    inference,
                    timestamp,
                    provider,
                    history_summary,
                    policy: chosen.clone(),
                },
                admitted: None,
                recheck: Box::new(move |view| match policy(view) {
                    Some(current) if current == chosen => Ok(()),
                    Some(_) => Err(PeonSaved::Failed),
                    None => Err(PeonSaved::Superseded),
                }),
                publish: Box::new(|view, stored, disposition| match (stored, disposition) {
                    (Some(stored), Disposition::PeonApplied { attention }) => {
                        let options = AttentionMirrorOptions::peon(*attention);
                        mirror_committed_attention(view.handle, stored, options);
                        PeonSaved::Saved
                    }
                    (_, Disposition::PeonSkipped { permanent_hold }) => PeonSaved::Held {
                        permanent: *permanent_hold,
                    },
                    _ => PeonSaved::Failed,
                }),
                afterwards: Some(Box::new(move |_, files, saved| {
                    files.append_peon_event(
                        saved.record,
                        confidence,
                        checkpoint.as_deref(),
                        &observed_at,
                    );
                })),
            })
        });
        let saved = match ticket.wait() {
            Ok(saved) => saved,
            Err(WriteFailure::Superseded | WriteFailure::Detached) => PeonSaved::Superseded,
            Err(WriteFailure::Store(_)) => PeonSaved::Failed,
        };
        // An identity read from the output belongs to the old conversation while
        // a reset waits for the new one.
        if let Some(native_id) = native_id.filter(|_| {
            matches!(saved, PeonSaved::Saved) && !registry().identity_reset_pending(&id)
        }) {
            let report = metadata::HarnessSessionReport {
                harness_session_id: native_id,
                source: "peon".into(),
                confidence: confidence.min(0.50),
            };
            if metadata::valid_harness_session_report(&report) {
                self.submit_identity_sql(writes, &id, report, false, None)
                    .detach();
            }
        }
        saved
    }

    pub(super) fn submit_harness_report(
        &self,
        id: &str,
        report: metadata::HarnessSessionReport,
        session_start_source: Option<&str>,
        session_start_event: Option<&str>,
        report_authenticated: bool,
        report_token: Option<&str>,
    ) -> Result<IdentityReport, SessionError> {
        let Some(writes) = self.sql_writes() else {
            return self
                .report_harness_session_with_completion(
                    id,
                    report,
                    session_start_source,
                    session_start_event,
                    report_authenticated,
                    report_token,
                )
                .map(IdentityReport::Settled);
        };
        if !metadata::valid_harness_session_report_context(
            &report,
            session_start_source,
            session_start_event,
        ) {
            return Ok(IdentityReport::Settled(unsaved_identity(
                metadata::HarnessSessionMergeResult::Invalid,
            )));
        }
        let cleared = report_authenticated
            && session_start_source == Some("clear")
            && session_start_event == Some("SessionStart");
        let context = {
            let workspace = self.state.workspace.lock().unwrap();
            let workspace = workspace.as_ref().ok_or(SessionError::Conflict)?;
            identity_completion::Context::capture(
                &self.state,
                workspace,
                id,
                report_authenticated,
                report_token,
            )
        };
        let ticket = self.submit_identity_sql(&writes, id, report, cleared, Some(context));
        Ok(IdentityReport::Saving(ticket))
    }

    /// Joins the session's lane at once, so a caller that holds the prompt
    /// transition keeps its order. The identity belongs to the session: a tool
    /// that has just exited, or is still starting, can report it too.
    pub(super) fn submit_identity_sql(
        &self,
        writes: &Arc<SessionWrites>,
        id: &str,
        report: metadata::HarnessSessionReport,
        cleared: bool,
        context: Option<identity_completion::Context>,
    ) -> Ticket<Completion> {
        let timestamp = iso_now();
        let (confidence, captured_at) = (report.confidence, timestamp.clone());
        let runtime = self.live_runtime(id);
        let mutation = move |allow_codex_identity_replacement| InternalMutation::HarnessReport {
            report,
            timestamp,
            allow_codex_identity_replacement,
        };
        let intent = if cleared {
            SessionIntent::Resolve(Box::new(move |record| {
                let meta = &record.metadata;
                let previous = meta.resume.as_ref().and_then(|resume| {
                    resume
                        .harness_session_id
                        .as_deref()
                        .filter(|_| meta.harness == "codex")
                });
                Ok(mutation(previous.is_some_and(|previous| {
                    crate::codex_session_store::native_identity_reset_is_authorized(
                        &meta.id, previous,
                    )
                })))
            }))
        } else {
            SessionIntent::Ready(mutation(false))
        };
        writes.submit_for_session(
            id,
            SessionWrite {
                intent,
                publish: Box::new(move |view, stored, disposition| {
                    let result = match disposition {
                        Disposition::HarnessReport(result) => *result,
                        _ => metadata::HarnessSessionMergeResult::PersistFailed,
                    };
                    if let (Some(stored), Some(handle)) = (
                        stored,
                        view.handle.as_deref_mut().filter(|handle| {
                            Some(handle.runtime.identity()) == runtime
                                && stored.is_some_and(|stored| {
                                    stored.created_at == handle.info.created_at
                                })
                        }),
                    ) {
                        if let Some(resume) = &stored.resume {
                            publish_identity(handle, resume);
                        }
                    }
                    Completion::new(
                        metadata::HarnessSessionMerge {
                            result,
                            identity: stored.map(metadata::HarnessSessionIdentity::read),
                        },
                        context,
                    )
                }),
                afterwards: Some(Box::new(move |_, files, saved| {
                    if matches!(
                        saved.disposition,
                        Disposition::HarnessReport(metadata::HarnessSessionMergeResult::Accepted)
                    ) {
                        files.append_identity_event(saved.record, confidence, &captured_at);
                    }
                })),
            },
        )
    }

    /// A title read from Codex's own store, after `completion` saved its identity.
    pub(super) async fn persist_codex_label_sql(
        &self,
        writes: &Arc<SessionWrites>,
        id: &str,
        native_session_id: &str,
        label: String,
        runtime: crate::runtime::session_runtime::RuntimeIdentity,
        refresh_epoch: u64,
        completion: Arc<Completion>,
    ) -> bool {
        let (session, root) = (id.to_owned(), native_session_id.to_owned());
        let current = move |view: &View<'_>| {
            crate::codex_session_store::label_refresh_generation_is(&session, refresh_epoch)
                && !crate::codex_session_store::native_label_refresh_is_blocked(&session, &root)
                && completion.can_refresh_live_codex_label(view.handle, &root)
        };
        let root = native_session_id.to_owned();
        writes
            .submit(id, runtime, move |view| {
                if !current(view) {
                    return Step::Done(false);
                }
                let shown = label.clone();
                Step::Write(Write {
                    intent: InternalMutation::CodexLabel { root, label },
                    admitted: None,
                    recheck: Box::new(move |view| current(view).then_some(()).ok_or(false)),
                    publish: Box::new(move |view, _, disposition| {
                        let accepted =
                            matches!(disposition, Disposition::NativeLabel { accepted: true });
                        if accepted {
                            view.handle.info.label = shown;
                        }
                        accepted
                    }),
                    afterwards: None,
                })
            })
            .finish()
            .await
            .unwrap_or(false)
    }
}

/// Shows a saved identity on the runtime that reported it.
pub(super) fn publish_identity(handle: &mut SessionHandle, resume: &harness::ResumeMemory) {
    let shown = handle.info.resume.as_ref();
    if shown.and_then(|shown| shown.harness_session_id.as_ref())
        != resume.harness_session_id.as_ref()
    {
        if let Some(tracker) = handle.runtime.native_approval.as_mut() {
            tracker.identity_changed();
        }
    }
    handle.info.resume = Some(resume.clone());
}

pub(super) fn may_commit_working(handle: &SessionHandle) -> bool {
    handle.info.lifecycle == "alive"
        && !handle.active_work_hook
        && !handle.runtime.terminal_status_active
        && !handle.runtime.claude_native
        && handle.info.attention_source() != Some("user")
}

pub(super) fn publish_process_transition(
    handle: &mut SessionHandle,
    fields: &crate::runtime::observed_status::ProcessTransitionFields,
    stored: Option<&metadata::SessionMetadata>,
) {
    crate::runtime::observed_status::apply_process_transition_to_handle(
        &mut handle.info,
        &mut handle.runtime.attention_owner,
        fields,
    );
    if let Some(stored) = stored {
        handle.info.provenance = stored.provenance.clone();
        if let Some(at) = chrono::DateTime::parse_from_rfc3339(&stored.last_activity)
            .ok()
            .map(|parsed| parsed.with_timezone(&chrono::Utc))
            .filter(|at| *at > handle.runtime.last_interactive_at)
        {
            handle.runtime.record_interactive_activity(at);
        }
    }
    if fields.observed_status == "working" {
        handle.runtime.clear_auto_archive_warning();
    }
    handle.pending_work_signal = None;
}

/// How much of a live session's attention Peon may infer.
pub(super) fn peon_policy(id: &str, handle: &SessionHandle) -> PeonPolicy {
    let info = &handle.info;
    let active = info.lifecycle == "alive" && info.lifecycle_phase == "active";
    let hook_policy = || match (info.observed_status.as_deref(), info.attention_source()) {
        (Some(status), Some(source)) => PeonPolicy::PreserveHook {
            status: status.to_owned(),
            confidence: info.attention_confidence().unwrap_or(1.0),
            source: source.to_owned(),
        },
        _ => PeonPolicy::NonPrompt,
    };
    if handle.runtime.terminal_status_active || handle.runtime.claude_native {
        return PeonPolicy::PreserveAttention;
    }
    match info.harness_id.as_deref().or(info.harness.as_deref()) {
        Some("antigravity") => PeonPolicy::PreserveAttention,
        Some("opencode") if handle.active_work_hook && active => PeonPolicy::PreserveAttention,
        Some("claude-code" | "copilot") if registry().is_active(id) && active => hook_policy(),
        Some("codex" | "opencode") => {
            let protected = handle
                .runtime
                .native_approval
                .as_ref()
                .is_some_and(|tracker| {
                    tracker.protects_permission_wait(&handle.runtime.attention_owner, info)
                });
            if protected {
                hook_policy()
            } else {
                PeonPolicy::NonPrompt
            }
        }
        _ => PeonPolicy::Infer,
    }
}

#[cfg(test)]
#[path = "sql_runtime_tests.rs"]
mod tests;
