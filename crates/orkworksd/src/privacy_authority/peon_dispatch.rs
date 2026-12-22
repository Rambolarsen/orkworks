//! Live Peon dispatch admission (direct Ollama HTTP and CLI providers),
//! post-send result-publication revalidation, and typed non-failure
//! privacy-blocked outcomes (#2174).
use super::{
    ollama_route::{BlockedReason, GuardedRequest, GuardedSendError},
    peon_route::{PeonCaptureError, PreparedPeonRoute, PreparedPeonTransport},
    Binding, Error, Purpose, Revision, Store,
};
use crate::{
    peon,
    peon_evaluation_capture::{Scope, SuccessfulOutput},
    providers::{
        build_peon_cli_args_and_stdin, parse_error_hint, AttemptOutcome, AttemptRecord,
        InferenceControl, PeonAppliedState, PeonCliInvocation, PeonPrivacyTransport,
        PeonProviderRunState, ProviderObservation, ProviderRunResult, ProviderRuntimeEntry,
    },
    AppState,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{cell::Cell, collections::HashMap, process::Command, sync::Arc, time::Duration};

#[derive(Deserialize)]
struct OllamaGenerateResponse {
    response: String,
    #[allow(dead_code)]
    done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeonPrivacyBlockReason {
    AwaitingAcknowledgement,
    ChangedRouteOrScope,
    Revoked,
    RecoveryUnavailable,
    ProxyUnqualified,
    AuthorityUnavailable,
    DiscardedAfterSend,
}

impl PeonPrivacyBlockReason {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::AwaitingAcknowledgement => "privacy_awaiting_acknowledgement",
            Self::ChangedRouteOrScope => "privacy_changed_route_or_scope",
            Self::Revoked => "privacy_revoked",
            Self::RecoveryUnavailable => "privacy_recovery_unavailable",
            Self::ProxyUnqualified => "privacy_proxy_unqualified",
            Self::AuthorityUnavailable => "privacy_authority_unavailable",
            Self::DiscardedAfterSend => "privacy_discarded_after_send",
        }
    }
}

/// Proof of admitted Peon Ollama dispatch returned to the caller so it can
/// revalidate the live workspace, provider selection, and exact grant before
/// persisting any title, observation, or final-scan output.
pub(crate) struct PeonAdmissionReceipt {
    store: Arc<Store>,
    route: PreparedPeonRoute,
    binding: Binding,
    expected_grant: Revision,
    capture_prompt_sha256: Option<[u8; 32]>,
}

impl PeonAdmissionReceipt {
    pub(crate) fn revalidate_for_publication(
        &self,
        state: &AppState,
    ) -> Result<(), PeonPrivacyBlockReason> {
        if self.route.revalidate(state).is_err() {
            return Err(PeonPrivacyBlockReason::DiscardedAfterSend);
        }
        let admitted = self.route.with_selection(state, || {
            match self.route.policy.admit(
                &self.store,
                &self.binding,
                self.expected_grant,
                false,
                || (),
            ) {
                Ok(Some(())) => Ok(()),
                Ok(None) => Err(Error::Conflict),
                Err(err) => Err(err),
            }
        });
        admitted.map_err(|_| PeonPrivacyBlockReason::DiscardedAfterSend)
    }
}

pub(crate) struct PeonGuardedOutcome {
    pub(crate) run_result: ProviderRunResult,
    pub(crate) admission: Option<PeonAdmissionReceipt>,
    pub(crate) blocked: Option<PeonPrivacyBlockReason>,
    pub(crate) cancelled: bool,
}

impl PeonGuardedOutcome {
    /// Admit a bounded capture publication under the actual grant revision and
    /// applied provider selection. The callback must not wait for workspace,
    /// session or diagnostic locks; a contended attempt fails closed.
    pub(crate) fn with_capture_output_for_scope<T>(
        &self,
        state: &AppState,
        scope: &Scope,
        prepared_rows: &[String],
        publish: impl FnOnce(SuccessfulOutput<'_>) -> Option<T>,
    ) -> Option<T> {
        let receipt = self.admission.as_ref()?;
        let selection = receipt.route.selection();
        let effort = match &selection.transport {
            PeonPrivacyTransport::Ollama { .. } => None,
            PeonPrivacyTransport::Cli {
                reasoning_effort, ..
            } => reasoning_effort.as_deref(),
        };
        if self.blocked.is_some()
            || self.cancelled
            || receipt.expected_grant != scope.grant_revision
            || receipt.route.workspace_instance() != scope.workspace_instance
            || selection.connection_revision != scope.connection_revision
            || selection.provider != scope.selected_provider
            || selection.explicit_model != scope.selected_model
            || effort != scope.selected_effort.as_deref()
        {
            return None;
        }
        let output = SuccessfulOutput {
            prepared_rows,
            prompt_sha256: receipt.capture_prompt_sha256?,
            candidates: &self.run_result.inference.as_ref()?.workflow_observations,
            provider: self.run_result.observation.as_ref()?,
        };
        receipt.route.revalidate(state).ok()?;
        receipt
            .route
            .with_selection(state, || {
                receipt.route.policy.admit(
                    &receipt.store,
                    &receipt.binding,
                    receipt.expected_grant,
                    false,
                    || publish(output),
                )
            })
            .ok()
            .flatten()
            .flatten()
    }

    /// Borrow the result of an explicitly requested capture; the runtime owner
    /// still must join its prepared attempt and capture scope before publishing.
    pub(crate) fn capture_output<'a>(
        &'a self,
        state: &AppState,
        prepared_rows: &'a [String],
        caller_still_valid: impl Fn() -> bool,
    ) -> Option<SuccessfulOutput<'a>> {
        let receipt = self.admission.as_ref()?;
        let prompt_sha256 = receipt.capture_prompt_sha256?;
        if self.blocked.is_some() || self.cancelled || !caller_still_valid() {
            return None;
        }
        receipt.revalidate_for_publication(state).ok()?;
        if !caller_still_valid() {
            return None;
        }
        Some(SuccessfulOutput {
            prepared_rows,
            prompt_sha256,
            candidates: &self.run_result.inference.as_ref()?.workflow_observations,
            provider: self.run_result.observation.as_ref()?,
        })
    }
}

fn should_guard_peon(state: &AppState, applied: &PeonAppliedState) -> bool {
    if applied.provider.is_none() {
        return false;
    }
    #[cfg(not(test))]
    {
        let _ = state;
        true
    }
    #[cfg(test)]
    {
        state.providers.privacy_authority().is_some()
    }
}

pub(crate) fn run_peon_title_for_caller(
    state: &AppState,
    input: &str,
    context: &[String],
    applied: PeonAppliedState,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    if !should_guard_peon(state, &applied) {
        return PeonGuardedOutcome {
            run_result: state
                .providers
                .run_title_inference_with_applied(input, context, applied),
            admission: None,
            blocked: None,
            cancelled: false,
        };
    }
    let prompt = peon::build_title_prompt(input, context);
    execute_peon_guarded(state, &applied, prompt, None, control, caller_still_valid)
}

pub(crate) fn run_peon_output_for_caller(
    state: &AppState,
    output: &[String],
    applied: PeonAppliedState,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    run_peon_output(
        state,
        output,
        applied,
        timeout_secs_override,
        control,
        caller_still_valid,
        false,
    )
}

/// Called only by an armed, claimed ordinary output attempt.
pub(crate) fn run_peon_output_for_capture(
    state: &AppState,
    output: &[String],
    applied: PeonAppliedState,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    run_peon_output(
        state,
        output,
        applied,
        timeout_secs_override,
        control,
        caller_still_valid,
        true,
    )
}

fn run_peon_output(
    state: &AppState,
    output: &[String],
    applied: PeonAppliedState,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
    capture_requested: bool,
) -> PeonGuardedOutcome {
    if !should_guard_peon(state, &applied) {
        return PeonGuardedOutcome {
            run_result: state.providers.run_inference_with_applied_timeout(
                output,
                timeout_secs_override,
                applied,
            ),
            admission: None,
            blocked: None,
            cancelled: false,
        };
    }
    let prompt = peon::build_prompt(output);
    let prompt_digest = capture_requested.then(|| Sha256::digest(prompt.as_bytes()).into());
    let mut outcome = execute_peon_guarded(
        state,
        &applied,
        prompt,
        timeout_secs_override,
        control,
        caller_still_valid,
    );
    if let (Some(receipt), Some(digest)) = (&mut outcome.admission, prompt_digest) {
        receipt.capture_prompt_sha256 = Some(digest);
    }
    outcome
}

fn blocked_outcome(provider_id: &str, reason: PeonPrivacyBlockReason) -> PeonGuardedOutcome {
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: provider_id.into(),
                outcome: AttemptOutcome::BlockedPrivacy,
            }],
            runtime: HashMap::new(),
        },
        admission: None,
        blocked: Some(reason),
        cancelled: false,
    }
}

fn skipped_outcome(
    state: &AppState,
    provider_id: &str,
    outcome: AttemptOutcome,
) -> PeonGuardedOutcome {
    let runtime = HashMap::new();
    state
        .providers
        .record_runtime_for_privacy_peon(runtime.clone());
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: provider_id.into(),
                outcome,
            }],
            runtime,
        },
        admission: None,
        blocked: None,
        cancelled: false,
    }
}

fn failed_outcome(
    state: &AppState,
    provider_id: &str,
    model: Option<String>,
    summary: &str,
    reset_hint: Option<String>,
) -> PeonGuardedOutcome {
    let mut runtime = HashMap::new();
    runtime.insert(
        provider_id.into(),
        ProviderRuntimeEntry {
            provider_model: model,
            last_error_summary: Some(summary.into()),
            reset_hint,
        },
    );
    state
        .providers
        .record_runtime_for_privacy_peon(runtime.clone());
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: provider_id.into(),
                outcome: AttemptOutcome::Failed,
            }],
            runtime,
        },
        admission: None,
        blocked: None,
        cancelled: false,
    }
}

fn cancelled_outcome() -> PeonGuardedOutcome {
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: Vec::new(),
            runtime: HashMap::new(),
        },
        admission: None,
        blocked: None,
        cancelled: true,
    }
}

fn classify_missing_grant(store: &Store, binding: &Binding) -> PeonPrivacyBlockReason {
    if store.locally_denied() {
        return PeonPrivacyBlockReason::Revoked;
    }
    match store.inspect() {
        Ok(snapshot) => {
            if snapshot.grants.iter().any(|grant| {
                grant.binding.purpose == Purpose::Peon
                    && grant.binding.workspace == binding.workspace
            }) {
                PeonPrivacyBlockReason::ChangedRouteOrScope
            } else {
                PeonPrivacyBlockReason::AwaitingAcknowledgement
            }
        }
        Err(Error::RecoveryRequired(_)) => PeonPrivacyBlockReason::RecoveryUnavailable,
        Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
            PeonPrivacyBlockReason::AuthorityUnavailable
        }
    }
}

fn map_blocked_reason(reason: BlockedReason) -> PeonPrivacyBlockReason {
    match reason {
        BlockedReason::ProxyUnqualified => PeonPrivacyBlockReason::ProxyUnqualified,
        BlockedReason::AuthorityRecoveryRequired => PeonPrivacyBlockReason::RecoveryUnavailable,
        BlockedReason::AuthorityCorrupt | BlockedReason::AuthorityUnavailable => {
            PeonPrivacyBlockReason::AuthorityUnavailable
        }
        BlockedReason::GrantMissingOrStale => PeonPrivacyBlockReason::Revoked,
        BlockedReason::BindingMismatch | BlockedReason::OuterGateRejected => {
            PeonPrivacyBlockReason::ChangedRouteOrScope
        }
        BlockedReason::Cancelled => PeonPrivacyBlockReason::AuthorityUnavailable,
    }
}

fn execute_peon_guarded(
    state: &AppState,
    applied: &PeonAppliedState,
    prompt: String,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    if !caller_still_valid() || control.as_ref().is_some_and(InferenceControl::is_cancelled) {
        return cancelled_outcome();
    }

    let Some(provider_id) = applied.provider.as_deref() else {
        return cancelled_outcome();
    };

    let (provider_label, state_str, default_timeout_secs) =
        match state.providers.peon_provider_run_state(provider_id) {
            PeonProviderRunState::Missing => {
                return blocked_outcome(provider_id, PeonPrivacyBlockReason::ChangedRouteOrScope);
            }
            PeonProviderRunState::Disabled => {
                return skipped_outcome(state, provider_id, AttemptOutcome::SkippedDisabled);
            }
            PeonProviderRunState::Capped => {
                return skipped_outcome(state, provider_id, AttemptOutcome::SkippedCapped);
            }
            PeonProviderRunState::Ready {
                label,
                state_str,
                timeout_secs,
            } => (label, state_str, timeout_secs),
        };

    let Some(store) = state.providers.privacy_authority() else {
        return blocked_outcome(provider_id, PeonPrivacyBlockReason::AuthorityUnavailable);
    };

    let mut prepared = match PreparedPeonRoute::capture_for_dispatch(state) {
        Ok(prepared) => prepared,
        Err(PeonCaptureError::ProxyUnqualified) => {
            return blocked_outcome(provider_id, PeonPrivacyBlockReason::ProxyUnqualified);
        }
        Err(PeonCaptureError::ChangedRouteOrScope) => {
            return blocked_outcome(provider_id, PeonPrivacyBlockReason::ChangedRouteOrScope);
        }
        Err(PeonCaptureError::Unavailable) => {
            return blocked_outcome(provider_id, PeonPrivacyBlockReason::AuthorityUnavailable);
        }
    };

    if prepared.provider() != provider_id {
        return blocked_outcome(provider_id, PeonPrivacyBlockReason::ChangedRouteOrScope);
    }

    let binding = match prepared.saved_binding(state, &store) {
        Ok(binding) => binding,
        Err(error) => {
            let reason = match error {
                Error::RecoveryRequired(_) => PeonPrivacyBlockReason::RecoveryUnavailable,
                _ if store.locally_denied() => PeonPrivacyBlockReason::Revoked,
                Error::Conflict => PeonPrivacyBlockReason::ChangedRouteOrScope,
                _ => PeonPrivacyBlockReason::AuthorityUnavailable,
            };
            return blocked_outcome(provider_id, reason);
        }
    };

    if store.locally_denied() {
        return blocked_outcome(provider_id, PeonPrivacyBlockReason::Revoked);
    }

    let expected_grant = match prepared.policy.capture(&store, &binding) {
        Ok(Some(grant_revision)) => grant_revision,
        Ok(None) => return blocked_outcome(provider_id, classify_missing_grant(&store, &binding)),
        Err(Error::RecoveryRequired(_)) => {
            return blocked_outcome(provider_id, PeonPrivacyBlockReason::RecoveryUnavailable);
        }
        Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
            if store.locally_denied() {
                return blocked_outcome(provider_id, PeonPrivacyBlockReason::Revoked);
            }
            return blocked_outcome(provider_id, PeonPrivacyBlockReason::AuthorityUnavailable);
        }
    };

    let timeout_secs = timeout_secs_override.unwrap_or(default_timeout_secs).max(1);
    match prepared.transport() {
        PreparedPeonTransport::Ollama(_) => execute_peon_ollama_transport(
            state,
            store,
            prepared,
            binding,
            expected_grant,
            provider_label,
            state_str,
            prompt,
            Duration::from_secs(timeout_secs),
            control,
            caller_still_valid,
        ),
        PreparedPeonTransport::Cli(_) => execute_peon_cli_transport(
            state,
            store,
            prepared,
            binding,
            expected_grant,
            provider_label,
            state_str,
            prompt,
            timeout_secs,
            control,
            caller_still_valid,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_peon_ollama_transport(
    state: &AppState,
    store: Arc<Store>,
    prepared: PreparedPeonRoute,
    binding: Binding,
    expected_grant: Revision,
    provider_label: String,
    state_str: &'static str,
    prompt: String,
    timeout: Duration,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return blocked_outcome("ollama", PeonPrivacyBlockReason::AuthorityUnavailable);
    };

    let model = prepared.model().to_string();
    let request = GuardedRequest {
        binding: &binding,
        expected_grant,
        model: &model,
        prompt: &prompt,
        timeout,
        control: control.as_ref(),
    };

    let caller_invalidated = Cell::new(false);
    let mut outer_gate = |guarded: &mut dyn FnMut() -> std::io::Result<()>| {
        if !caller_still_valid() {
            caller_invalidated.set(true);
            return None;
        }
        if prepared.check_workspace_owner(state).is_err() {
            return None;
        }
        let mut inner_result = None;
        let locked = prepared.with_selection(state, || {
            inner_result = Some(guarded());
            Ok(())
        });
        match locked {
            Ok(()) => inner_result,
            Err(_) => None,
        }
    };

    let PreparedPeonTransport::Ollama(route) = prepared.transport() else {
        return blocked_outcome("ollama", PeonPrivacyBlockReason::ChangedRouteOrScope);
    };
    let send_result = runtime.block_on(route.execute_guarded(&store, request, &mut outer_gate));

    match send_result {
        Ok(response) => {
            let receipt = PeonAdmissionReceipt {
                store,
                route: prepared,
                binding,
                expected_grant,
                capture_prompt_sha256: None,
            };
            if let Err(reason) = receipt.revalidate_for_publication(state) {
                return blocked_outcome("ollama", reason);
            }
            let Ok(parsed) = serde_json::from_slice::<OllamaGenerateResponse>(&response.body)
            else {
                return failed_outcome(
                    state,
                    "ollama",
                    Some(model),
                    "Ollama response could not be decoded",
                    None,
                );
            };
            let Some(inference) = peon::parse_inference(&parsed.response) else {
                return failed_outcome(
                    state,
                    "ollama",
                    Some(model),
                    "Ollama response did not contain a valid Peon inference",
                    None,
                );
            };
            let mut rt_map = HashMap::new();
            rt_map.insert(
                "ollama".into(),
                ProviderRuntimeEntry {
                    provider_model: Some(model.clone()),
                    ..Default::default()
                },
            );
            state
                .providers
                .record_runtime_for_privacy_peon(rt_map.clone());
            PeonGuardedOutcome {
                run_result: ProviderRunResult {
                    inference: Some(inference),
                    observation: Some(ProviderObservation {
                        provider_id: "ollama".into(),
                        provider_label,
                        provider_model: Some(model),
                        provider_state: state_str.into(),
                    }),
                    attempts: vec![AttemptRecord {
                        provider_id: "ollama".into(),
                        outcome: AttemptOutcome::Succeeded,
                    }],
                    runtime: rt_map,
                },
                admission: Some(receipt),
                blocked: None,
                cancelled: false,
            }
        }
        Err(
            GuardedSendError::Blocked {
                reason: BlockedReason::Cancelled,
                ..
            }
            | GuardedSendError::DiscardedAfterSend(BlockedReason::Cancelled),
        ) => cancelled_outcome(),
        Err(
            GuardedSendError::Blocked {
                reason: BlockedReason::OuterGateRejected,
                ..
            }
            | GuardedSendError::DiscardedAfterSend(BlockedReason::OuterGateRejected),
        ) if caller_invalidated.get() => cancelled_outcome(),
        Err(GuardedSendError::Blocked {
            maybe_transmitted: true,
            ..
        })
        | Err(GuardedSendError::DiscardedAfterSend(_)) => {
            blocked_outcome("ollama", PeonPrivacyBlockReason::DiscardedAfterSend)
        }
        Err(GuardedSendError::Blocked {
            reason,
            maybe_transmitted: false,
        }) => {
            let mapped = if reason == BlockedReason::AuthorityUnavailable && store.locally_denied()
            {
                PeonPrivacyBlockReason::Revoked
            } else {
                map_blocked_reason(reason)
            };
            blocked_outcome("ollama", mapped)
        }
        Err(GuardedSendError::Timeout) => failed_outcome(
            state,
            "ollama",
            Some(model),
            "Ollama request timed out",
            None,
        ),
        Err(GuardedSendError::HttpStatus(status)) => failed_outcome(
            state,
            "ollama",
            Some(model),
            &format!("Ollama returned HTTP status {status}"),
            None,
        ),
        Err(GuardedSendError::RedirectRejected(status)) => failed_outcome(
            state,
            "ollama",
            Some(model),
            &format!("Ollama redirect rejected (HTTP {status})"),
            None,
        ),
        Err(GuardedSendError::OutputExceeded) => failed_outcome(
            state,
            "ollama",
            Some(model),
            "Ollama response exceeded size limit",
            None,
        ),
        Err(GuardedSendError::Transport) => failed_outcome(
            state,
            "ollama",
            Some(model),
            "Ollama transport connection failed",
            None,
        ),
    }
}

/// Peon reads untrusted terminal output, so its tool never holds sidecar tokens.
fn peon_cli_command(program: impl AsRef<std::ffi::OsStr>, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    crate::probe_process::withhold_sidecar_environment(&mut command);
    command
}

#[tokio::test]
async fn peon_cli_runs_do_not_receive_sidecar_tokens() {
    let _token = crate::test_support::open_plan_token::set("peon-secret").await;
    let command = peon_cli_command("codex", &["exec".to_owned()]);
    assert!(command
        .get_envs()
        .any(|(key, value)| key == "ORKWORKS_OPEN_PLAN_TOKEN" && value.is_none()));
}

#[allow(clippy::too_many_arguments)]
fn execute_peon_cli_transport(
    state: &AppState,
    store: Arc<Store>,
    prepared: PreparedPeonRoute,
    binding: Binding,
    expected_grant: Revision,
    provider_label: String,
    state_str: &'static str,
    prompt: String,
    timeout_secs: u64,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    let provider_id = prepared.provider().to_string();
    let PreparedPeonTransport::Cli(cli_route) = prepared.transport() else {
        return blocked_outcome(&provider_id, PeonPrivacyBlockReason::ChangedRouteOrScope);
    };
    let PeonPrivacyTransport::Cli {
        default_args,
        model_arg_template,
        supports_model,
        prompt_transport,
        reasoning_effort,
        reasoning_effort_args,
        ..
    } = &prepared.selection().transport
    else {
        return blocked_outcome(&provider_id, PeonPrivacyBlockReason::ChangedRouteOrScope);
    };

    let explicit_model = prepared.selection().explicit_model.clone();
    let provider_model = if *supports_model {
        explicit_model.clone()
    } else {
        None
    };
    let (args, stdin_prompt) = build_peon_cli_args_and_stdin(
        PeonCliInvocation {
            default_args,
            model_arg_template: model_arg_template.as_deref(),
            supports_model: *supports_model,
            prompt_transport,
            reasoning_effort_args,
            explicit_model: explicit_model.as_deref(),
            reasoning_effort: reasoning_effort.as_deref(),
        },
        prompt,
    );
    let mut command = peon_cli_command(
        prepared
            .policy
            .executable()
            .unwrap_or_else(|| cli_route.launch_executable()),
        &args,
    );

    let spawn_attempted = Cell::new(false);
    let caller_invalidated = Cell::new(false);
    let gate_rejected = Cell::new(false);
    let gate_block_reason = Cell::new(None);
    let mut dispatch_gate = |spawn: &mut dyn FnMut() -> std::io::Result<()>| {
        if !caller_still_valid() || control.as_ref().is_some_and(InferenceControl::is_cancelled) {
            caller_invalidated.set(true);
            return None;
        }
        if prepared.check_workspace_owner(state).is_err() {
            gate_rejected.set(true);
            gate_block_reason.set(Some(PeonPrivacyBlockReason::ChangedRouteOrScope));
            return None;
        }
        // Re-verify CLI executable resolution outside provider locks so slow
        // filesystem/PATH mounts cannot stall `operation_state` or `settings`.
        if prepared.check_route_current().is_err() {
            gate_rejected.set(true);
            gate_block_reason.set(Some(PeonPrivacyBlockReason::ChangedRouteOrScope));
            return None;
        }
        let mut spawn_result = None;
        let locked = prepared.with_selection(state, || {
            match prepared
                .policy
                .admit(&store, &binding, expected_grant, true, || {
                    spawn_attempted.set(true);
                    spawn()
                }) {
                Ok(Some(io_res)) => {
                    spawn_result = Some(io_res);
                    Ok(())
                }
                Ok(None) => {
                    gate_rejected.set(true);
                    gate_block_reason.set(Some(PeonPrivacyBlockReason::Revoked));
                    Err(Error::Conflict)
                }
                Err(Error::RecoveryRequired(_)) => {
                    gate_rejected.set(true);
                    gate_block_reason.set(Some(PeonPrivacyBlockReason::RecoveryUnavailable));
                    Err(Error::Unavailable)
                }
                Err(err) => {
                    gate_rejected.set(true);
                    gate_block_reason.set(Some(if store.locally_denied() {
                        PeonPrivacyBlockReason::Revoked
                    } else {
                        PeonPrivacyBlockReason::AuthorityUnavailable
                    }));
                    Err(err)
                }
            }
        });
        match locked {
            Ok(()) => spawn_result,
            Err(_) => {
                gate_rejected.set(true);
                if gate_block_reason.get().is_none() {
                    gate_block_reason.set(Some(PeonPrivacyBlockReason::ChangedRouteOrScope));
                }
                None
            }
        }
    };

    let result = state.providers.run_peon_cli_guarded(
        &provider_id,
        &mut command,
        &stdin_prompt,
        timeout_secs,
        control.as_ref(),
        &mut dispatch_gate,
    );

    if !spawn_attempted.get() {
        if caller_invalidated.get() || control.as_ref().is_some_and(InferenceControl::is_cancelled)
        {
            return cancelled_outcome();
        }
        if gate_rejected.get() {
            return blocked_outcome(
                &provider_id,
                gate_block_reason
                    .get()
                    .unwrap_or(PeonPrivacyBlockReason::ChangedRouteOrScope),
            );
        }
        // Failed before entering the dispatch gate (e.g. deadline expired or OS
        // process-job setup error) — report as provider failure, not a privacy block.
        let stderr = result.stderr.trim();
        let (summary, hint) = if !stderr.is_empty() {
            parse_error_hint(stderr)
        } else {
            (format!("provider {provider_id} failed before launch"), None)
        };
        return failed_outcome(state, &provider_id, provider_model, &summary, hint);
    }

    if !caller_still_valid() || control.as_ref().is_some_and(InferenceControl::is_cancelled) {
        return cancelled_outcome();
    }

    let receipt = PeonAdmissionReceipt {
        store,
        route: prepared,
        binding,
        expected_grant,
        capture_prompt_sha256: None,
    };
    if let Err(reason) = receipt.revalidate_for_publication(state) {
        return blocked_outcome(&provider_id, reason);
    }

    if result.success {
        if let Some(inference) = peon::parse_inference(&result.stdout) {
            let mut rt_map = HashMap::new();
            rt_map.insert(
                provider_id.clone(),
                ProviderRuntimeEntry {
                    provider_model: provider_model.clone(),
                    ..Default::default()
                },
            );
            state
                .providers
                .record_runtime_for_privacy_peon(rt_map.clone());
            return PeonGuardedOutcome {
                run_result: ProviderRunResult {
                    inference: Some(inference),
                    observation: Some(ProviderObservation {
                        provider_id: provider_id.clone(),
                        provider_label,
                        provider_model,
                        provider_state: state_str.into(),
                    }),
                    attempts: vec![AttemptRecord {
                        provider_id,
                        outcome: AttemptOutcome::Succeeded,
                    }],
                    runtime: rt_map,
                },
                admission: Some(receipt),
                blocked: None,
                cancelled: false,
            };
        }
        return failed_outcome(
            state,
            &provider_id,
            provider_model,
            "CLI response did not contain a valid Peon inference",
            None,
        );
    }

    let stderr = result.stderr.trim();
    if !stderr.is_empty() {
        let (summary, hint) = parse_error_hint(stderr);
        failed_outcome(state, &provider_id, provider_model, &summary, hint)
    } else {
        failed_outcome(
            state,
            &provider_id,
            provider_model,
            &format!("provider {provider_id} failed"),
            None,
        )
    }
}
