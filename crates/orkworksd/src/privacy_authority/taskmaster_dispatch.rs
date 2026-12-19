//! Live Taskmaster Brain analysis CLI dispatch admission, process-start
//! revalidation, post-send result-publication revalidation, and typed
//! non-failure privacy-blocked outcomes (#2174).
use super::{taskmaster_route::PreparedTaskmasterRoute, Binding, Error, Purpose, Revision, Store};
use crate::{
    taskmaster::{
        brain_analysis::{ResolvedCliExecutable, ResolvedConfig},
        runtime::TaskmasterRuntime,
    },
    AppState,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskmasterPrivacyBlockReason {
    AwaitingAcknowledgement,
    ChangedRouteOrScope,
    Revoked,
    RecoveryUnavailable,
    AuthorityUnavailable,
    DiscardedAfterSend,
}

impl TaskmasterPrivacyBlockReason {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::AwaitingAcknowledgement => "privacy_awaiting_acknowledgement",
            Self::ChangedRouteOrScope => "privacy_changed_route_or_scope",
            Self::Revoked => "privacy_revoked",
            Self::RecoveryUnavailable => "privacy_recovery_unavailable",
            Self::AuthorityUnavailable => "privacy_authority_unavailable",
            Self::DiscardedAfterSend => "privacy_discarded_after_send",
        }
    }

    pub(crate) const fn user_message(self, purpose: Purpose) -> &'static str {
        match (self, purpose) {
            (Self::AwaitingAcknowledgement, Purpose::TaskmasterBackground) => {
                "Automatic Brain analysis is paused until Taskmaster automatic analysis authorization is reviewed and approved for this workspace."
            }
            (Self::AwaitingAcknowledgement, _) => {
                "Brain analysis is paused until Taskmaster explicit analysis authorization is reviewed and approved for this workspace."
            }
            (Self::ChangedRouteOrScope, _) => {
                "Brain analysis is paused because the selected provider, model, reasoning effort, CLI executable, or workspace changed since approval."
            }
            (Self::Revoked, _) => {
                "Brain analysis is paused because Taskmaster provider authorization was revoked."
            }
            (Self::RecoveryUnavailable, _) => {
                "Brain analysis is paused because the local provider authorization store requires recovery."
            }
            (Self::AuthorityUnavailable, _) => {
                "Brain analysis is paused because local provider authorization could not be verified."
            }
            (Self::DiscardedAfterSend, _) => {
                "Brain analysis output was discarded because provider authorization, configuration, or workspace changed while analysis was running."
            }
        }
    }
}

pub(crate) fn should_guard_taskmaster(state: &AppState) -> bool {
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

/// Proof of admitted Taskmaster Brain analysis CLI dispatch returned to the
/// caller so it can re-verify the live workspace, settings, executable, and
/// exact stored grant revision around process spawn and before publishing
/// snapshots or recommendations.
pub(crate) struct TaskmasterAdmissionReceipt {
    store: Arc<Store>,
    route: PreparedTaskmasterRoute,
    binding: Binding,
    expected_grant: Revision,
}

impl TaskmasterAdmissionReceipt {
    /// Return the exact CLI config and resolved executable bound into this
    /// admitted receipt so dispatch cannot suffer a TOCTOU mismatch between
    /// pre-admission config/executable resolution and the admitted grant.
    pub(crate) fn resolved_cli_config_and_executable(
        &self,
    ) -> Option<(ResolvedConfig, ResolvedCliExecutable)> {
        self.route.resolved_cli_config_and_executable()
    }

    /// Re-verify workspace adoption and CLI executable path/target outside
    /// locks so slow filesystem/PATH probes never block settings or authority
    /// owners.
    pub(crate) fn check_route_executable_current(
        &self,
        state: &AppState,
        runtime: &TaskmasterRuntime,
    ) -> Result<(), TaskmasterPrivacyBlockReason> {
        if self.store.locally_denied() {
            return Err(TaskmasterPrivacyBlockReason::Revoked);
        }
        self.route
            .revalidate(state, runtime)
            .map_err(|_| TaskmasterPrivacyBlockReason::ChangedRouteOrScope)
    }

    /// Revalidate live workspace adoption (`projection_lock`), workspace
    /// ownership, harness catalog revision, Taskmaster durable
    /// settings/generation, and innermost exact stored grant revision around
    /// `spawn()`. Returns `Err(block_reason)` if privacy or route admission
    /// rejects before spawn, or `Ok(spawn_result)` if admission permitted
    /// `spawn()` to execute.
    pub(crate) fn admit_process_spawn<T, E>(
        &self,
        state: &AppState,
        runtime: &TaskmasterRuntime,
        spawn: impl FnOnce() -> Result<T, E>,
    ) -> Result<Result<T, E>, TaskmasterPrivacyBlockReason> {
        if self.store.locally_denied() {
            return Err(TaskmasterPrivacyBlockReason::Revoked);
        }
        // Hold the workspace-adoption fence across workspace ownership,
        // Taskmaster owner revalidation, authority admission, and `spawn()`
        // using the established lock order (`projection_lock -> HarnessStore
        // -> PersistenceGuard -> TaskmasterRuntime.data -> Store`).
        let _projection = state
            .projection_lock
            .lock()
            .map_err(|_| TaskmasterPrivacyBlockReason::AuthorityUnavailable)?;
        self.route
            .check_workspace_owner(state)
            .map_err(|_| TaskmasterPrivacyBlockReason::ChangedRouteOrScope)?;
        let expected = self.route.native_expectation();
        let mut spawn_result: Option<Result<T, E>> = None;
        let mut gate_error: Option<TaskmasterPrivacyBlockReason> = None;
        let locked =
            runtime.with_current_native_privacy_route(&state.harness_store, &expected, || {
                if self.route.check_workspace_owner(state).is_err()
                    || self.route.check_in_memory_route_policy().is_err()
                {
                    gate_error = Some(TaskmasterPrivacyBlockReason::ChangedRouteOrScope);
                    return;
                }
                match self.route.policy.admit(
                    &self.store,
                    &self.binding,
                    self.expected_grant,
                    true,
                    || {
                        spawn_result = Some(spawn());
                    },
                ) {
                    Ok(Some(())) => {}
                    Ok(None) => {
                        gate_error = Some(classify_missing_grant(
                            &self.store,
                            &self.binding,
                            self.route.purpose(),
                        ));
                    }
                    Err(Error::RecoveryRequired(_)) => {
                        gate_error = Some(TaskmasterPrivacyBlockReason::RecoveryUnavailable);
                    }
                    Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
                        gate_error = Some(if self.store.locally_denied() {
                            TaskmasterPrivacyBlockReason::Revoked
                        } else {
                            TaskmasterPrivacyBlockReason::AuthorityUnavailable
                        });
                    }
                }
            });
        match locked {
            Ok(Some(())) => {
                if let Some(reason) = gate_error {
                    Err(reason)
                } else if let Some(result) = spawn_result {
                    Ok(result)
                } else {
                    Err(TaskmasterPrivacyBlockReason::AuthorityUnavailable)
                }
            }
            Ok(None) => Err(TaskmasterPrivacyBlockReason::ChangedRouteOrScope),
            Err(_) => Err(TaskmasterPrivacyBlockReason::AuthorityUnavailable),
        }
    }

    /// Revalidate after CLI completion and execute `publish` while holding the
    /// workspace-adoption fence (`projection_lock`), Taskmaster runtime/harness
    /// locks, and innermost privacy authority admission (`Store::with_admission`)
    /// so revocation, settings changes, or workspace switches have a defined
    /// serialization order with recommendation and snapshot publication.
    pub(crate) fn admit_publication<T>(
        &self,
        state: &AppState,
        runtime: &TaskmasterRuntime,
        publish: impl FnOnce() -> T,
    ) -> Result<T, TaskmasterPrivacyBlockReason> {
        if self.store.locally_denied() || self.route.revalidate(state, runtime).is_err() {
            return Err(TaskmasterPrivacyBlockReason::DiscardedAfterSend);
        }
        let _projection = state
            .projection_lock
            .lock()
            .map_err(|_| TaskmasterPrivacyBlockReason::DiscardedAfterSend)?;
        if self.route.check_workspace_owner(state).is_err() {
            return Err(TaskmasterPrivacyBlockReason::DiscardedAfterSend);
        }
        let expected = self.route.native_expectation();
        let mut publish_result: Option<T> = None;
        let locked =
            runtime.with_current_native_privacy_route(&state.harness_store, &expected, || {
                if self.route.check_workspace_owner(state).is_err()
                    || self.route.check_in_memory_route_policy().is_err()
                {
                    return Err(Error::Conflict);
                }
                match self.route.policy.admit(
                    &self.store,
                    &self.binding,
                    self.expected_grant,
                    false,
                    || {
                        publish_result = Some(publish());
                    },
                ) {
                    Ok(Some(())) => Ok(()),
                    Ok(None) => Err(Error::Conflict),
                    Err(error) => Err(error),
                }
            });
        match locked {
            Ok(Some(Ok(()))) => {
                publish_result.ok_or(TaskmasterPrivacyBlockReason::DiscardedAfterSend)
            }
            _ => Err(TaskmasterPrivacyBlockReason::DiscardedAfterSend),
        }
    }
}

fn classify_missing_grant(
    store: &Store,
    binding: &Binding,
    purpose: Purpose,
) -> TaskmasterPrivacyBlockReason {
    if store.locally_denied() {
        return TaskmasterPrivacyBlockReason::Revoked;
    }
    match store.inspect() {
        Ok(snapshot) => {
            if snapshot.grants.iter().any(|grant| {
                grant.binding.purpose == purpose && grant.binding.workspace == binding.workspace
            }) {
                TaskmasterPrivacyBlockReason::ChangedRouteOrScope
            } else {
                TaskmasterPrivacyBlockReason::AwaitingAcknowledgement
            }
        }
        Err(Error::RecoveryRequired(_)) => TaskmasterPrivacyBlockReason::RecoveryUnavailable,
        Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
            TaskmasterPrivacyBlockReason::AuthorityUnavailable
        }
    }
}

/// Read-only inspection used by `GET /taskmaster/brain-analysis` to distinguish
/// privacy-blocked state from unconfigured or failed runs.
pub(crate) fn inspect_brain_privacy_status(
    state: &AppState,
    runtime: &TaskmasterRuntime,
    purpose: Purpose,
) -> Option<TaskmasterPrivacyBlockReason> {
    if !should_guard_taskmaster(state) {
        return None;
    }
    match prepare_brain_admission_inner(state, runtime, purpose, true) {
        Ok(_) => None,
        Err(reason) => Some(reason),
    }
}

/// Prepare and capture a live Taskmaster Brain analysis CLI admission receipt
/// before scheduling or reserving background budget. Returns `Ok(None)` only
/// in tests without an attached privacy authority store.
pub(crate) fn prepare_brain_admission(
    state: &AppState,
    runtime: &TaskmasterRuntime,
    purpose: Purpose,
) -> Result<Option<TaskmasterAdmissionReceipt>, TaskmasterPrivacyBlockReason> {
    prepare_brain_admission_inner(state, runtime, purpose, false)
}

fn prepare_brain_admission_inner(
    state: &AppState,
    runtime: &TaskmasterRuntime,
    purpose: Purpose,
    inspect_only: bool,
) -> Result<Option<TaskmasterAdmissionReceipt>, TaskmasterPrivacyBlockReason> {
    if !should_guard_taskmaster(state) {
        return Ok(None);
    }
    if !matches!(
        purpose,
        Purpose::TaskmasterManual | Purpose::TaskmasterBackground
    ) {
        return Err(TaskmasterPrivacyBlockReason::AuthorityUnavailable);
    }
    let Some(store) = state.providers.privacy_authority() else {
        return Err(TaskmasterPrivacyBlockReason::AuthorityUnavailable);
    };
    if store.locally_denied() {
        return Err(TaskmasterPrivacyBlockReason::Revoked);
    }
    if let Err(error) = store.inspect() {
        return Err(match error {
            Error::RecoveryRequired(_) => TaskmasterPrivacyBlockReason::RecoveryUnavailable,
            Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit => {
                if store.locally_denied() {
                    TaskmasterPrivacyBlockReason::Revoked
                } else {
                    TaskmasterPrivacyBlockReason::AuthorityUnavailable
                }
            }
        });
    }
    let mut route =
        PreparedTaskmasterRoute::capture(state, runtime, purpose).map_err(|error| match error {
            Error::RecoveryRequired(_) => TaskmasterPrivacyBlockReason::RecoveryUnavailable,
            Error::Conflict | Error::Invalid => TaskmasterPrivacyBlockReason::ChangedRouteOrScope,
            Error::Unavailable | Error::Limit => TaskmasterPrivacyBlockReason::ChangedRouteOrScope,
        })?;
    if !route.is_cli() {
        return Err(TaskmasterPrivacyBlockReason::ChangedRouteOrScope);
    }
    let classify_error = |error| match error {
        Error::RecoveryRequired(_) => TaskmasterPrivacyBlockReason::RecoveryUnavailable,
        _ if store.locally_denied() => TaskmasterPrivacyBlockReason::Revoked,
        Error::Conflict => TaskmasterPrivacyBlockReason::ChangedRouteOrScope,
        _ => TaskmasterPrivacyBlockReason::AuthorityUnavailable,
    };
    if inspect_only {
        let exact = route
            .binding()
            .map_err(|_| TaskmasterPrivacyBlockReason::ChangedRouteOrScope)?;
        if store.wants_updates(&exact).map_err(classify_error)? {
            return match route.inspect_updates(state, &store) {
                Ok(true) if route.revalidate(state, runtime).is_ok() => Ok(None),
                Ok(_) | Err(Error::Conflict) => {
                    Err(TaskmasterPrivacyBlockReason::ChangedRouteOrScope)
                }
                Err(error) => Err(classify_error(error)),
            };
        }
    }
    let binding = route.saved_binding(state, &store).map_err(classify_error)?;
    let expected_grant = match route.policy.capture(&store, &binding) {
        Ok(Some(revision)) => revision,
        Ok(None) => return Err(classify_missing_grant(&store, &binding, purpose)),
        Err(Error::RecoveryRequired(_)) => {
            return Err(TaskmasterPrivacyBlockReason::RecoveryUnavailable);
        }
        Err(Error::Invalid | Error::Unavailable | Error::Conflict | Error::Limit) => {
            if store.locally_denied() {
                return Err(TaskmasterPrivacyBlockReason::Revoked);
            }
            return Err(TaskmasterPrivacyBlockReason::AuthorityUnavailable);
        }
    };
    Ok(Some(TaskmasterAdmissionReceipt {
        store,
        route,
        binding,
        expected_grant,
    }))
}
