//! Live Peon Ollama dispatch admission, post-send result-publication
//! revalidation, and typed non-failure privacy-blocked outcomes (#2174).
use super::{
    ollama_route::{BlockedReason, GuardedRequest, GuardedSendError},
    peon_route::{PeonCaptureError, PreparedPeonRoute},
    Binding, Error, Purpose, Revision, Store,
};
use crate::{
    peon,
    providers::{
        AttemptOutcome, AttemptRecord, InferenceControl, OllamaProviderRunState, PeonAppliedState,
        ProviderObservation, ProviderRunResult, ProviderRuntimeEntry,
    },
    AppState,
};
use serde::Deserialize;
use std::{cell::Cell, collections::HashMap, sync::Arc, time::Duration};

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
}

impl PeonAdmissionReceipt {
    pub(crate) fn revalidate_for_publication(
        &self,
        state: &AppState,
    ) -> Result<(), PeonPrivacyBlockReason> {
        if self.route.revalidate(state).is_err() {
            return Err(PeonPrivacyBlockReason::DiscardedAfterSend);
        }
        let admitted = state.providers.with_peon_privacy_selection_locked(
            self.route.selection(),
            || match self
                .store
                .with_admission(&self.binding, self.expected_grant, || ())
            {
                Ok(Some(())) => Ok(()),
                Ok(None) => Err(Error::Conflict),
                Err(err) => Err(err),
            },
        );
        admitted.map_err(|_| PeonPrivacyBlockReason::DiscardedAfterSend)
    }
}

pub(crate) struct PeonGuardedOutcome {
    pub(crate) run_result: ProviderRunResult,
    pub(crate) admission: Option<PeonAdmissionReceipt>,
    pub(crate) blocked: Option<PeonPrivacyBlockReason>,
    pub(crate) cancelled: bool,
}

fn should_guard_ollama(state: &AppState, applied: &PeonAppliedState) -> bool {
    if applied.provider.as_deref() != Some("ollama") {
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
    if !should_guard_ollama(state, &applied) {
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
    execute_peon_ollama(state, prompt, None, control, caller_still_valid)
}

pub(crate) fn run_peon_output_for_caller(
    state: &AppState,
    output: &[String],
    applied: PeonAppliedState,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    if !should_guard_ollama(state, &applied) {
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
    execute_peon_ollama(
        state,
        prompt,
        timeout_secs_override,
        control,
        caller_still_valid,
    )
}

fn blocked_outcome(reason: PeonPrivacyBlockReason) -> PeonGuardedOutcome {
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: "ollama".into(),
                outcome: AttemptOutcome::BlockedPrivacy,
            }],
            runtime: HashMap::new(),
        },
        admission: None,
        blocked: Some(reason),
        cancelled: false,
    }
}

fn skipped_outcome(state: &AppState, outcome: AttemptOutcome) -> PeonGuardedOutcome {
    let runtime = HashMap::new();
    state
        .providers
        .record_runtime_for_privacy_ollama(runtime.clone());
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: "ollama".into(),
                outcome,
            }],
            runtime,
        },
        admission: None,
        blocked: None,
        cancelled: false,
    }
}

fn failed_outcome(state: &AppState, model: Option<String>, summary: &str) -> PeonGuardedOutcome {
    let mut runtime = HashMap::new();
    runtime.insert(
        "ollama".into(),
        ProviderRuntimeEntry {
            provider_model: model,
            last_error_summary: Some(summary.into()),
            reset_hint: None,
        },
    );
    state
        .providers
        .record_runtime_for_privacy_ollama(runtime.clone());
    PeonGuardedOutcome {
        run_result: ProviderRunResult {
            inference: None,
            observation: None,
            attempts: vec![AttemptRecord {
                provider_id: "ollama".into(),
                outcome: AttemptOutcome::Failed,
            }],
            runtime,
        },
        admission: None,
        blocked: None,
        cancelled: false,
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

fn execute_peon_ollama(
    state: &AppState,
    prompt: String,
    timeout_secs_override: Option<u64>,
    control: Option<InferenceControl>,
    caller_still_valid: impl Fn() -> bool,
) -> PeonGuardedOutcome {
    if !caller_still_valid() || control.as_ref().is_some_and(InferenceControl::is_cancelled) {
        return PeonGuardedOutcome {
            run_result: ProviderRunResult {
                inference: None,
                observation: None,
                attempts: Vec::new(),
                runtime: HashMap::new(),
            },
            admission: None,
            blocked: None,
            cancelled: true,
        };
    }

    let (provider_label, state_str, default_timeout_secs) =
        match state.providers.ollama_provider_run_state() {
            OllamaProviderRunState::Missing => {
                return blocked_outcome(PeonPrivacyBlockReason::ChangedRouteOrScope);
            }
            OllamaProviderRunState::Disabled => {
                return skipped_outcome(state, AttemptOutcome::SkippedDisabled);
            }
            OllamaProviderRunState::Capped => {
                return skipped_outcome(state, AttemptOutcome::SkippedCapped);
            }
            OllamaProviderRunState::Ready {
                label,
                state_str,
                timeout_secs,
            } => (label, state_str, timeout_secs),
        };

    let Some(store) = state.providers.privacy_authority() else {
        return blocked_outcome(PeonPrivacyBlockReason::AuthorityUnavailable);
    };

    let prepared = match PreparedPeonRoute::capture_for_dispatch(state) {
        Ok(prepared) => prepared,
        Err(PeonCaptureError::ProxyUnqualified) => {
            return blocked_outcome(PeonPrivacyBlockReason::ProxyUnqualified);
        }
        Err(PeonCaptureError::ChangedRouteOrScope) => {
            return blocked_outcome(PeonPrivacyBlockReason::ChangedRouteOrScope);
        }
        Err(PeonCaptureError::Unavailable) => {
            return blocked_outcome(PeonPrivacyBlockReason::AuthorityUnavailable);
        }
    };

    let Ok(binding) = prepared.binding() else {
        return blocked_outcome(PeonPrivacyBlockReason::ChangedRouteOrScope);
    };

    if store.locally_denied() {
        return blocked_outcome(PeonPrivacyBlockReason::Revoked);
    }

    let expected_grant = match store.capture(&binding) {
        Ok(Some(grant_revision)) => grant_revision,
        Ok(None) => return blocked_outcome(classify_missing_grant(&store, &binding)),
        Err(Error::RecoveryRequired(_)) => {
            return blocked_outcome(PeonPrivacyBlockReason::RecoveryUnavailable);
        }
        Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
            if store.locally_denied() {
                return blocked_outcome(PeonPrivacyBlockReason::Revoked);
            }
            return blocked_outcome(PeonPrivacyBlockReason::AuthorityUnavailable);
        }
    };

    let timeout = Duration::from_secs(timeout_secs_override.unwrap_or(default_timeout_secs).max(1));
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return blocked_outcome(PeonPrivacyBlockReason::AuthorityUnavailable);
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
        let locked =
            state
                .providers
                .with_peon_privacy_selection_locked(prepared.selection(), || {
                    inner_result = Some(guarded());
                    Ok(())
                });
        match locked {
            Ok(()) => inner_result,
            Err(_) => None,
        }
    };

    let send_result = runtime.block_on(prepared.route().execute_guarded(
        &store,
        request,
        &mut outer_gate,
    ));

    match send_result {
        Ok(response) => {
            let receipt = PeonAdmissionReceipt {
                store,
                route: prepared,
                binding,
                expected_grant,
            };
            if let Err(reason) = receipt.revalidate_for_publication(state) {
                return blocked_outcome(reason);
            }
            let Ok(parsed) = serde_json::from_slice::<OllamaGenerateResponse>(&response.body)
            else {
                return failed_outcome(state, Some(model), "Ollama response could not be decoded");
            };
            let Some(inference) = peon::parse_inference(&parsed.response) else {
                return failed_outcome(
                    state,
                    Some(model),
                    "Ollama response did not contain a valid Peon inference",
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
                .record_runtime_for_privacy_ollama(rt_map.clone());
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
        ) => PeonGuardedOutcome {
            run_result: ProviderRunResult {
                inference: None,
                observation: None,
                attempts: Vec::new(),
                runtime: HashMap::new(),
            },
            admission: None,
            blocked: None,
            cancelled: true,
        },
        Err(
            GuardedSendError::Blocked {
                reason: BlockedReason::OuterGateRejected,
                ..
            }
            | GuardedSendError::DiscardedAfterSend(BlockedReason::OuterGateRejected),
        ) if caller_invalidated.get() => PeonGuardedOutcome {
            run_result: ProviderRunResult {
                inference: None,
                observation: None,
                attempts: Vec::new(),
                runtime: HashMap::new(),
            },
            admission: None,
            blocked: None,
            cancelled: true,
        },
        Err(GuardedSendError::Blocked {
            maybe_transmitted: true,
            ..
        })
        | Err(GuardedSendError::DiscardedAfterSend(_)) => {
            blocked_outcome(PeonPrivacyBlockReason::DiscardedAfterSend)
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
            blocked_outcome(mapped)
        }
        Err(GuardedSendError::Timeout) => {
            failed_outcome(state, Some(model), "Ollama request timed out")
        }
        Err(GuardedSendError::HttpStatus(status)) => failed_outcome(
            state,
            Some(model),
            &format!("Ollama returned HTTP status {status}"),
        ),
        Err(GuardedSendError::RedirectRejected(status)) => failed_outcome(
            state,
            Some(model),
            &format!("Ollama redirect rejected (HTTP {status})"),
        ),
        Err(GuardedSendError::OutputExceeded) => {
            failed_outcome(state, Some(model), "Ollama response exceeded size limit")
        }
        Err(GuardedSendError::Transport) => {
            failed_outcome(state, Some(model), "Ollama transport connection failed")
        }
    }
}
