//! Application-layer harness session reporting used by HTTP routes and the local Codex relay.

use crate::metadata;
use crate::runtime::prompt_authority::{ClaudeJobs, ClaudePrompt, JobEvidence};
use crate::runtime::terminal_runtime::verify_workflow_report_token;
use crate::session_application::sql_runtime::IdentityFailure;
use crate::session_application::{self, SessionApplication};
use crate::AppState;
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
pub(crate) struct HarnessSessionReportRequest {
    #[serde(rename = "harnessSessionId")]
    pub(crate) harness_session_id: String,
    pub(crate) source: String,
    pub(crate) confidence: f64,
    #[serde(rename = "hookFingerprint", default)]
    pub(crate) hook_fingerprint: Option<String>,
    #[serde(rename = "sessionStartSource", default)]
    pub(crate) session_start_source: Option<String>,
    #[serde(rename = "sessionStartEvent", default)]
    pub(crate) session_start_event: Option<String>,
    #[serde(rename = "promptHookGeneration", default)]
    pub(crate) prompt_hook_generation: Option<String>,
    #[serde(rename = "sessionStartObservedAt", default)]
    pub(crate) session_start_observed_at: Option<String>,
}

pub(crate) struct HarnessSessionReportCommand {
    pub(crate) claude_jobs: Option<(ClaudeJobs, Option<ClaudePrompt>)>,
    pub(crate) id: String,
    pub(crate) auth_token: Option<String>,
    pub(crate) req: HarnessSessionReportRequest,
    pub(crate) reported_cwd: Option<String>,
    pub(crate) observation_stamp: Option<session_application::hook_observation::Receipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HarnessReportOutcome {
    Ok,
    Accepted,
    BadRequest,
    Unauthorized,
    NotFound,
    Conflict,
    ServiceUnavailable,
    InternalError,
}

pub(crate) async fn report_harness_session(
    state: Arc<AppState>,
    command: HarnessSessionReportCommand,
) -> HarnessReportOutcome {
    let HarnessSessionReportCommand {
        claude_jobs,
        id,
        auth_token,
        req,
        reported_cwd,
        observation_stamp,
    } = command;
    if (req.source == "claude_jobs") != claude_jobs.is_some()
        || (claude_jobs.is_some() && !cfg!(target_os = "macos"))
    {
        return HarnessReportOutcome::BadRequest;
    }
    let observation_state = state.clone();
    let is_codex_hook = req.source == "codex_hook";
    let observation_requested = is_codex_hook
        && req
            .hook_fingerprint
            .as_deref()
            .is_some_and(metadata::valid_hook_fingerprint);
    // Preserve the request's original authentication class across the legacy
    // metadata lookup. A trusted relay receipt is already capability-bound.
    let relay_receipt = observation_stamp.is_some();
    let original_observation_token = observation_requested
        .then(|| {
            auth_token
                .as_deref()
                .filter(|token| relay_receipt || verify_workflow_report_token(&id, token))
                .map(str::to_owned)
        })
        .flatten();
    let (target_harness, mut observation_capture) =
        match session_application::hook_observation::capture_target(
            &state,
            &id,
            observation_requested,
            observation_stamp,
        )
        .await
        {
            Ok(target) => target,
            Err(session_application::hook_observation::TargetReadError::Conflict) => {
                return HarnessReportOutcome::Conflict;
            }
            Err(session_application::hook_observation::TargetReadError::Busy) => {
                return HarnessReportOutcome::ServiceUnavailable;
            }
            Err(session_application::hook_observation::TargetReadError::Unavailable) => {
                return HarnessReportOutcome::InternalError;
            }
        };
    if let Some(capture) = observation_capture.as_mut() {
        if let (Ok(capture), Some(token)) =
            (capture.as_mut(), original_observation_token.as_deref())
        {
            capture.authenticate(token);
        } else if relay_receipt && original_observation_token.is_none() {
            *capture = Err(session_application::SessionError::Conflict);
        }
    }
    let is_antigravity_hook = req.source == "antigravity_hook";
    if target_harness.as_deref() == Some("antigravity") {
        if !is_antigravity_hook
            || !auth_token
                .as_deref()
                .is_some_and(|token| verify_workflow_report_token(&id, token))
        {
            return HarnessReportOutcome::BadRequest;
        }
    } else if is_antigravity_hook {
        if target_harness.is_some() {
            return HarnessReportOutcome::BadRequest;
        }
        if state.workspace.lock().unwrap().is_none() {
            return HarnessReportOutcome::Conflict;
        }
        return HarnessReportOutcome::NotFound;
    }
    let prompt_harness = match target_harness.as_deref() {
        Some("claude-code") => Some("claude-code"),
        Some("copilot") => Some("copilot"),
        _ => None,
    };
    // A clear end is a comparison signal, never an identity registration.
    // Reject it on every other harness before any persistence path.
    let clear_end = req.source == "claude_clear_end";
    if (clear_end || claude_jobs.is_some())
        && (prompt_harness != Some("claude-code")
            || req.session_start_event.is_some()
            || req.session_start_source.is_some()
            || req.session_start_observed_at.is_some()
            || req.hook_fingerprint.is_some()
            || reported_cwd.is_some())
    {
        return HarnessReportOutcome::BadRequest;
    }
    let valid_source = match prompt_harness {
        Some("claude-code") => clear_end || claude_jobs.is_some() || req.source == "claude_hook",
        Some("copilot") => req.source == "copilot_hook",
        _ => !matches!(req.source.as_str(), "claude_hook" | "copilot_hook"),
    };
    if !valid_source {
        return HarnessReportOutcome::BadRequest;
    }
    let native_session_id = req.harness_session_id.clone();
    let report = metadata::HarnessSessionReport {
        harness_session_id: req.harness_session_id.clone(),
        source: req.source.clone(),
        confidence: req.confidence,
    };
    if !metadata::valid_harness_session_report(&report) {
        return HarnessReportOutcome::BadRequest;
    }
    if let Some(harness_id) = prompt_harness {
        let lifecycle_valid = match (
            harness_id,
            req.session_start_event.as_deref(),
            req.session_start_source.as_deref(),
        ) {
            (_, None, None) => true,
            ("claude-code", Some("SessionStart"), Some("clear")) => true,
            ("copilot", Some("sessionStart"), Some("new")) => req
                .session_start_observed_at
                .as_deref()
                .and_then(|raw| crate::workspace_runtime::parse_hook_observed_at(raw).ok())
                .is_some(),
            _ => false,
        };
        if !lifecycle_valid {
            return HarnessReportOutcome::BadRequest;
        }
    }
    let lifecycle_observed_at = req
        .session_start_observed_at
        .as_deref()
        .and_then(|raw| crate::workspace_runtime::parse_hook_observed_at(raw).ok());
    // No OS queries under the prompt fence. Revalidate capability, launch,
    // epoch and waiter ownership below before using the diagnostic sample.
    let claude_sample = if prompt_harness == Some("claude-code")
        && (clear_end || req.session_start_event.is_some())
        && auth_token
            .as_deref()
            .is_some_and(|token| verify_workflow_report_token(&id, token))
    {
        req.prompt_hook_generation
            .as_deref()
            .and_then(|generation| {
                crate::runtime::prompt_authority::registry().sample_claude_root(&id, generation)
            })
    } else {
        None
    };
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let (claude_sample, reject_registration) = {
        let mut reject_registration = false;
        let mut sample = claude_sample;
        if let (Some(root), Some(generation)) =
            (sample.as_mut(), req.prompt_hook_generation.as_deref())
        {
            let live = state
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|handle| {
                    handle.info.lifecycle == "alive"
                        && handle.info.lifecycle_phase == "active"
                        && (handle.info.harness_id.as_deref() == Some("claude-code")
                            || handle.info.harness.as_deref() == Some("claude-code"))
                });
            if live
                && SessionApplication::new(state.clone())
                    .is_persisted_harness_label_reset(&id, "/clear")
            {
                reject_registration = crate::runtime::prompt_authority::registry()
                    .compare_inventory(&id, generation, &native_session_id, clear_end, root)
                    .await;
            }
        }
        (sample, reject_registration)
    };
    let _prompt_transition = prompt_harness.map(|_| state.prompt_transition_lock.lock().unwrap());
    let private_lookup_authorized = is_codex_hook
        && auth_token
            .as_deref()
            .is_some_and(|token| verify_workflow_report_token(&id, token));
    if private_lookup_authorized {
        if let Some(Ok(capture)) = observation_capture.as_mut() {
            capture.authenticate(
                auth_token
                    .as_deref()
                    .expect("authorized report has a token"),
            );
        }
    }
    let prompt_registration_authorized = if let Some(expected_harness) = prompt_harness {
        let token = auth_token.as_deref();
        let generation = req.prompt_hook_generation.as_deref();
        let matching_harness = SessionApplication::new(state.clone())
            .harness_identity(&id)
            .is_some_and(|(harness, _)| harness == expected_harness);
        let capability_matches = matching_harness
            && token.is_some_and(|token| verify_workflow_report_token(&id, token))
            && generation.is_some_and(|generation| {
                crate::runtime::prompt_authority::registry().generation_matches(
                    &id,
                    expected_harness,
                    generation,
                )
            });
        if !capability_matches {
            return HarnessReportOutcome::BadRequest;
        }
        let live_phase = state
            .sessions
            .lock()
            .unwrap()
            .get(&id)
            .filter(|handle| {
                handle.info.harness_id.as_deref() == Some(expected_harness)
                    || handle.info.harness.as_deref() == Some(expected_harness)
            })
            .map(|handle| {
                (
                    handle.info.lifecycle.clone(),
                    handle.info.lifecycle_phase.clone(),
                    displays_idle(handle.info.attention.as_deref()),
                    (
                        handle.runtime.committed_input_sequence,
                        handle.runtime.hook_receipt_sequence,
                    ),
                )
            });
        let Some((lifecycle, phase, idle, delivery)) = live_phase else {
            return HarnessReportOutcome::BadRequest;
        };
        match (lifecycle.as_str(), phase.as_str()) {
            ("alive", "active") => {}
            // No identity or attention mutation before runtime activation.
            // The same authenticated launch may retry once startup completes.
            ("creating", "creating") if expected_harness == "claude-code" => {
                return HarnessReportOutcome::ServiceUnavailable;
            }
            _ => return HarnessReportOutcome::BadRequest,
        }
        if let Some((event, prompt)) = claude_jobs {
            let Some(observed) = crate::runtime::prompt_authority::registry().observe_claude_jobs(
                &id,
                generation.expect("authorized generation exists"),
                &native_session_id,
                event,
                prompt,
                delivery,
            ) else {
                return HarnessReportOutcome::BadRequest;
            };
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            if let Some(completion) = observed.completion {
                crate::runtime::claude_inventory::schedule(
                    &state,
                    &id,
                    generation.unwrap(),
                    &native_session_id,
                    completion,
                );
            }
            // A delayed start can arrive after an idle sample. Recheck job
            // membership inside the writer before replacing the old display.
            if observed.active {
                let runtime = state
                    .sessions
                    .lock()
                    .unwrap()
                    .get(&id)
                    .filter(|h| h.runtime.claude_native)
                    .map(|h| h.runtime.identity());
                if let Some(runtime) = runtime {
                    let generation = generation.unwrap().to_owned();
                    let app = SessionApplication::new(state.clone());
                    let check_id = id.clone();
                    tokio::task::spawn_blocking(move || {
                        app.publish_claude(
                            &id,
                            runtime,
                            crate::metadata::attention_mutations::PromptStatus::Work,
                            move |h| {
                                h.info.attention.as_deref() != Some("working")
                                    && h.runtime.committed_input_sequence == delivery.0
                                    && crate::runtime::prompt_authority::registry()
                                        .claude_work_pending(
                                            &check_id,
                                            &generation,
                                            &native_session_id,
                                        )
                            },
                        );
                    });
                }
            }
            let active = observed.active;
            let idle_conflict = active && idle;
            log_claude_jobs(active, idle_conflict, observed.evidence);
            return HarnessReportOutcome::Accepted;
        }
        if clear_end {
            let declared = SessionApplication::new(state.clone())
                .is_persisted_harness_label_reset(&id, "/clear");
            if !declared
                || !crate::runtime::prompt_authority::registry().observe_claude_clear_end(
                    &id,
                    generation.expect("authorized generation exists"),
                    &native_session_id,
                    std::time::Instant::now(),
                    claude_sample,
                )
            {
                return HarnessReportOutcome::BadRequest;
            }
            // 202 is receipt of an observation only. No reset is acknowledged.
            return HarnessReportOutcome::Accepted;
        }
        if expected_harness == "claude-code" && req.session_start_event.is_some() {
            if let Some(comparison) = crate::runtime::prompt_authority::registry()
                .observe_claude_clear_start(
                    &id,
                    generation.expect("authorized generation exists"),
                    &native_session_id,
                    claude_sample,
                )
            {
                tracing::debug!(
                    root_matched = comparison.root_matched,
                    inventory_matched = comparison.inventory_matched,
                    "observed Claude clear hook pair without typed reset"
                );
            }
        }
        // A typed reset reserved while the diagnostic was suspended
        // cannot adopt the earlier untyped start.
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if reject_registration {
            return HarnessReportOutcome::BadRequest;
        }
        match crate::runtime::prompt_authority::registry().register_native_id(
            &id,
            expected_harness,
            generation.expect("authorized generation exists"),
            &native_session_id,
            req.session_start_event.is_some(),
            lifecycle_observed_at,
        ) {
            crate::runtime::prompt_authority::BindResult::Bound
            | crate::runtime::prompt_authority::BindResult::Unchanged => {
                store_authenticated_reported_cwd(&state, &id, reported_cwd.as_deref());
                true
            }
            crate::runtime::prompt_authority::BindResult::Held => {
                store_authenticated_reported_cwd(&state, &id, reported_cwd.as_deref());
                if crate::runtime::prompt_authority::registry().acknowledged_candidate_matches(
                    &id,
                    expected_harness,
                    generation.expect("authorized generation exists"),
                    &native_session_id,
                ) {
                    SessionApplication::new(state.clone())
                        .commit_prompt_identity_reset_under_transition(&id);
                }
                return HarnessReportOutcome::Accepted;
            }
            crate::runtime::prompt_authority::BindResult::Rejected => {
                return HarnessReportOutcome::BadRequest;
            }
        }
    } else {
        false
    };
    let submitted = SessionApplication::new(state.clone()).submit_harness_report(
        &id,
        report,
        req.session_start_source.as_deref(),
        req.session_start_event.as_deref(),
        private_lookup_authorized || prompt_registration_authorized,
        auth_token.as_deref(),
    );
    // Prompt registration is complete, and the identity is merged or holds its
    // place among the session's writes; non-Codex routes have no asynchronous
    // work below this cutoff except that save.
    drop(_prompt_transition);
    let submitted = match submitted {
        Ok(submitted) => submitted,
        Err(session_application::SessionError::Conflict) => {
            return HarnessReportOutcome::Conflict;
        }
        Err(_) => return HarnessReportOutcome::InternalError,
    };
    let completion = match submitted.finish().await {
        Ok(completion) => completion,
        Err(IdentityFailure::Superseded) => return HarnessReportOutcome::Conflict,
        Err(IdentityFailure::Temporary) => return HarnessReportOutcome::ServiceUnavailable,
        Err(IdentityFailure::Permanent) => return HarnessReportOutcome::InternalError,
    };

    let result = completion.result;

    if is_antigravity_hook
        && matches!(
            result,
            metadata::HarnessSessionMergeResult::Accepted
                | metadata::HarnessSessionMergeResult::IgnoredUnchanged
        )
    {
        store_authenticated_reported_cwd_for_token(
            &state,
            &id,
            auth_token.as_deref(),
            reported_cwd.as_deref(),
        );
    }

    // Schedule the independently owned label follow-up before the new file
    // await. An observation stall must not adopt a replacement runtime later.
    if private_lookup_authorized
        && matches!(
            result,
            metadata::HarnessSessionMergeResult::Accepted
                | metadata::HarnessSessionMergeResult::IgnoredUnchanged
        )
    {
        let reservation = completion.reserve_codex_label_refresh(&id, &native_session_id);
        if let Some((runtime_identity, schedule)) = reservation {
            schedule_codex_label_refresh(
                state,
                id.clone(),
                native_session_id,
                runtime_identity,
                schedule,
                completion,
            );
        }
    }

    if let Some(fingerprint) = req.hook_fingerprint {
        if is_codex_hook
            && metadata::valid_hook_fingerprint(&fingerprint)
            && matches!(
                result,
                metadata::HarnessSessionMergeResult::Accepted
                    | metadata::HarnessSessionMergeResult::IgnoredLowerConfidence
                    | metadata::HarnessSessionMergeResult::IgnoredIdentityChange
                    | metadata::HarnessSessionMergeResult::IgnoredUnchanged
            )
        {
            if let Err(error) = SessionApplication::new(observation_state)
                .record_codex_hook_observation(
                    &id,
                    &fingerprint,
                    observation_capture
                        .take()
                        .unwrap_or(Err(session_application::SessionError::Conflict)),
                )
                .await
            {
                if !matches!(&error, session_application::hook_observation::Error::Io(_)) {
                    tracing::warn!(session_id = %id, error = %error, "failed to record Codex hook observation");
                }
            }
        }
    }

    match result {
        metadata::HarnessSessionMergeResult::Accepted
        | metadata::HarnessSessionMergeResult::IgnoredLowerConfidence
        | metadata::HarnessSessionMergeResult::IgnoredIdentityChange
        | metadata::HarnessSessionMergeResult::IgnoredUnchanged => HarnessReportOutcome::Ok,
        metadata::HarnessSessionMergeResult::NotFound => HarnessReportOutcome::NotFound,
        metadata::HarnessSessionMergeResult::Invalid => HarnessReportOutcome::BadRequest,
        metadata::HarnessSessionMergeResult::PersistFailed => HarnessReportOutcome::InternalError,
    }
}

pub(crate) async fn report_harness_session_from_local_relay(
    state: Arc<AppState>,
    id: String,
    mut report: HarnessSessionReportRequest,
    report_token: &str,
    observation: Option<session_application::hook_observation::Receipt>,
) -> HarnessReportOutcome {
    // The relay may have awaited filesystem I/O since its initial token check.
    // The shared handler also accepts unauthenticated reports, so reject a
    // revoked capability before dispatching this queued report.
    if report_token.is_empty()
        || report_token
            .bytes()
            .any(|byte| !byte.is_ascii() || byte.is_ascii_control())
        || !verify_workflow_report_token(&id, report_token)
    {
        return HarnessReportOutcome::Unauthorized;
    }
    // A relay without retained receipt authority may still deliver identity,
    // but must not adopt a fresh observation epoch after its mailbox read.
    if observation.is_none() {
        report.hook_fingerprint = None;
    }
    report_harness_session(
        state,
        HarnessSessionReportCommand {
            id,
            auth_token: Some(report_token.to_owned()),
            req: report,
            reported_cwd: None,
            claude_jobs: None,
            observation_stamp: observation,
        },
    )
    .await
}

fn store_authenticated_reported_cwd(state: &AppState, id: &str, cwd: Option<&str>) {
    if let Some(cwd) = cwd.filter(|cwd| !cwd.trim().is_empty()) {
        state
            .peon
            .reported_cwd
            .write()
            .unwrap()
            .insert(id.to_string(), cwd.to_string());
    }
}

fn store_authenticated_reported_cwd_for_token(
    state: &AppState,
    id: &str,
    token: Option<&str>,
    cwd: Option<&str>,
) {
    let Some(token) = token else {
        return;
    };
    let Some(cwd) = cwd.filter(|cwd| !cwd.trim().is_empty()) else {
        return;
    };
    let mut cwds = state.peon.reported_cwd.write().unwrap();
    crate::runtime::terminal_runtime::with_report_generation(id, Some(token), |_| {
        cwds.insert(id.to_string(), cwd.to_string());
    });
}

fn schedule_codex_label_refresh(
    state: Arc<AppState>,
    session_id: String,
    native_session_id: String,
    runtime_identity: crate::runtime::session_runtime::RuntimeIdentity,
    schedule: crate::codex_session_store::LabelRefreshSchedule,
    completion: session_application::identity_completion::Completion,
) {
    use crate::codex_session_store::LabelRefreshSchedule;

    tokio::spawn(async move {
        let refresh_epoch = match schedule {
            LabelRefreshSchedule::Immediate(epoch) => epoch,
            LabelRefreshSchedule::Deferred(job) => {
                tokio::time::sleep_until(job.not_before).await;
                let Some(epoch) = completion.claim_deferred_codex_label_refresh(
                    &session_id,
                    &native_session_id,
                    &job,
                ) else {
                    return;
                };
                epoch
            }
        };
        let completion = Arc::new(completion);
        for delay in [
            std::time::Duration::ZERO,
            std::time::Duration::from_millis(100),
            std::time::Duration::from_millis(500),
        ] {
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            let lookup_state = state.clone();
            let lookup_completion = completion.clone();
            let lookup_session = session_id.clone();
            let lookup_native = native_session_id.clone();
            let Ok(Some(candidate)) = tokio::task::spawn_blocking(move || {
                if !lookup_completion.can_lookup_codex_label(
                    &lookup_state,
                    &lookup_session,
                    &lookup_native,
                    refresh_epoch,
                ) {
                    return None;
                }
                Some(
                    crate::codex_session_store::lookup_label_candidate(&lookup_native)
                        .ok()
                        .flatten(),
                )
            })
            .await
            else {
                return;
            };
            let Some(candidate) = candidate else {
                continue;
            };
            let application = SessionApplication::new(state.clone());
            let saved = match application.sql_writes() {
                Some(writes) => {
                    application
                        .persist_codex_label_sql(
                            &writes,
                            &session_id,
                            &native_session_id,
                            candidate.text,
                            runtime_identity.clone(),
                            refresh_epoch,
                            completion.clone(),
                        )
                        .await
                }
                None => application.persist_codex_label_for_runtime(
                    &session_id,
                    &native_session_id,
                    candidate.text,
                    &runtime_identity,
                    refresh_epoch,
                    Some(&completion),
                ),
            };
            if saved {
                return;
            }
        }
    });
}

fn displays_idle(attention: Option<&str>) -> bool {
    // Mirror sessionAttentionStatus for alive sessions, without inferring readiness.
    matches!(attention, None | Some("idle"))
}

pub(crate) const CLAUDE_JOBS_TARGET: &str = "orkworksd::claude_jobs";

fn log_claude_jobs(active: bool, idle_conflict: bool, evidence: JobEvidence) {
    #[cfg(all(debug_assertions, target_os = "macos", target_arch = "aarch64"))]
    crate::claude_diagnostics::publish(crate::claude_diagnostics::jobs(active, idle_conflict));
    tracing::debug!(target: CLAUDE_JOBS_TARGET, parent: None, active, idle_conflict, ?evidence, "observed Claude delegated work");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_jobs_compare_against_the_live_desktop_idle_fallback() {
        assert!(displays_idle(None));
        assert!(displays_idle(Some("idle")));
        for status in ["working", "needs_input", "capped", "unknown"] {
            assert!(!displays_idle(Some(status)));
        }
    }

    #[test]
    fn claude_jobs_only_forward_flags_and_delivery_category_to_desktop_diagnostics() {
        let out = tempfile::NamedTempFile::new().unwrap();
        let err = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .with_level(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(crate::sidecar_log_writer(
                Arc::new(out.reopen().unwrap()),
                Arc::new(err.reopen().unwrap()),
            ))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!("unrelated");
            let _span = tracing::debug_span!("report", private = "must stay out").entered();
            log_claude_jobs(true, true, JobEvidence::UnmatchedStop);
            log_claude_jobs(false, false, JobEvidence::RepeatedStop);
        });
        assert_eq!(std::fs::read_to_string(err.path()).unwrap(),
            "observed Claude delegated work active=true idle_conflict=true evidence=UnmatchedStop\nobserved Claude delegated work active=false idle_conflict=false evidence=RepeatedStop\n");
        assert_eq!(std::fs::read_to_string(out.path()).unwrap(), "unrelated\n");
    }

    #[tokio::test]
    async fn antigravity_harness_session_report_validates_token_harness_and_preserves_bound_identity(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let agy_id = "antigravity-identity-session";
        let codex_id = "codex-other-session";

        for (session_id, harness) in [(agy_id, "antigravity"), (codex_id, "codex")] {
            let mut meta = crate::test_support::test_session_metadata(
                session_id,
                "Identity test",
                dir.path().display().to_string(),
                "running",
                "2027-01-01T15:00:00Z",
                "2027-01-01T15:00:00Z",
            );
            meta.harness = harness.into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
        }
        struct ClearTokens<'a>(&'a [&'a str]);
        impl Drop for ClearTokens<'_> {
            fn drop(&mut self) {
                for id in self.0 {
                    crate::runtime::terminal_runtime::clear_workflow_report_token(id);
                }
            }
        }
        let _clear_tokens = ClearTokens(&[agy_id, codex_id]);
        crate::runtime::terminal_runtime::set_workflow_report_token(
            agy_id,
            "agy-session-token".into(),
        );
        crate::runtime::terminal_runtime::set_workflow_report_token(
            codex_id,
            "codex-session-token".into(),
        );

        let make_cmd = |session_id: &str,
                        source: &str,
                        token: Option<&str>,
                        native_id: &str,
                        cwd: Option<&str>| HarnessSessionReportCommand {
            claude_jobs: None,
            id: session_id.into(),
            auth_token: token.map(str::to_owned),
            req: HarnessSessionReportRequest {
                harness_session_id: native_id.into(),
                source: source.into(),
                confidence: 0.98,
                hook_fingerprint: None,
                session_start_source: None,
                session_start_event: None,
                prompt_hook_generation: None,
                session_start_observed_at: None,
            },
            reported_cwd: cwd.map(str::to_owned),
            observation_stamp: None,
        };

        // Missing, wrong, other-session token, cross-harness target, or foreign source on
        // an Antigravity session must be rejected without mutating metadata or reported_cwd.
        for (session_id, source, token) in [
            (agy_id, "antigravity_hook", None),
            (agy_id, "antigravity_hook", Some("wrong-token")),
            (agy_id, "antigravity_hook", Some("codex-session-token")),
            (agy_id, "peon", None),
            (agy_id, "opencode_hook", Some("agy-session-token")),
            (agy_id, "codex_hook", Some("agy-session-token")),
            (codex_id, "antigravity_hook", Some("codex-session-token")),
        ] {
            let outcome = report_harness_session(
                state.clone(),
                make_cmd(session_id, source, token, "unauth-conv", Some("/tmp/bad")),
            )
            .await;
            assert_eq!(outcome, HarnessReportOutcome::BadRequest);
        }
        assert!(state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(agy_id)
            .unwrap()
            .resume
            .and_then(|r| r.harness_session_id)
            .is_none());
        assert!(state
            .peon
            .reported_cwd
            .read()
            .unwrap()
            .get(agy_id)
            .is_none());

        // Missing session still reports NotFound.
        let missing = report_harness_session(
            state.clone(),
            make_cmd(
                "nonexistent-session",
                "antigravity_hook",
                Some("agy-session-token"),
                "conv-0",
                None,
            ),
        )
        .await;
        assert_eq!(missing, HarnessReportOutcome::NotFound);

        // Authenticated first report binds native ID and records reported_cwd.
        let bound = report_harness_session(
            state.clone(),
            make_cmd(
                agy_id,
                "antigravity_hook",
                Some("agy-session-token"),
                "root-conv-1",
                Some("/repo/root"),
            ),
        )
        .await;
        assert_eq!(bound, HarnessReportOutcome::Ok);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(agy_id)
                .unwrap()
                .resume
                .and_then(|r| r.harness_session_id)
                .as_deref(),
            Some("root-conv-1")
        );
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(agy_id)
                .map(String::as_str),
            Some("/repo/root")
        );

        // A differing equal-confidence conversation ID is ignored without overwriting ID or cwd.
        let child = report_harness_session(
            state.clone(),
            make_cmd(
                agy_id,
                "antigravity_hook",
                Some("agy-session-token"),
                "child-conv-2",
                Some("/repo/child"),
            ),
        )
        .await;
        assert_eq!(child, HarnessReportOutcome::Ok);
        assert_eq!(
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .read_session(agy_id)
                .unwrap()
                .resume
                .and_then(|r| r.harness_session_id)
                .as_deref(),
            Some("root-conv-1")
        );
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(agy_id)
                .map(String::as_str),
            Some("/repo/root")
        );

        // Repeating the bound conversation ID is accepted and may refresh reported_cwd.
        let same = report_harness_session(
            state.clone(),
            make_cmd(
                agy_id,
                "antigravity_hook",
                Some("agy-session-token"),
                "root-conv-1",
                Some("/repo/root/sub"),
            ),
        )
        .await;
        assert_eq!(same, HarnessReportOutcome::Ok);
        assert_eq!(
            state
                .peon
                .reported_cwd
                .read()
                .unwrap()
                .get(agy_id)
                .map(String::as_str),
            Some("/repo/root/sub")
        );

        // Unselected workspace reports Conflict rather than NotFound.
        *state.workspace.lock().unwrap() = None;
        let conflict = report_harness_session(
            state.clone(),
            make_cmd(
                agy_id,
                "antigravity_hook",
                Some("agy-session-token"),
                "root-conv-1",
                None,
            ),
        )
        .await;
        assert_eq!(conflict, HarnessReportOutcome::Conflict);
    }
}
