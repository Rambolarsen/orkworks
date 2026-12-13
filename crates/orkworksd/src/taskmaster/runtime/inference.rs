//! Custom inference identity and serialized action guard; transport activation is separate.

use super::{
    canonical_workspace_key, effective_settings, proof_matches, reload_durable, validate_selection,
    EvaluationSnapshot, PersistenceGuard, TaskmasterRuntime, TaskmasterSettings,
};
use crate::harness::{
    inference::InferenceCapability,
    store::{HarnessSnapshot, HarnessStore},
};
use crate::providers::native_inference::NativeProfile;
#[cfg(test)]
use crate::providers::{custom_inference, ProviderOperationError, ProviderOperationErrorCode};
use crate::taskmaster::{
    inference_trust::{AdapterIdentity, InferenceTrustStore},
    provider_catalog::{self, Availability, Transport},
};
use serde::Serialize;
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProviderBindError {
    CatalogUnavailable,
    MissingSelection,
    ProviderUnavailable,
    ProviderChanged,
}

/// An immutable evaluation identity, never deserialized from caller-supplied data.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CapturedInference {
    root: PathBuf,
    workspace: String,
    runtime_generation: u64,
    settings: TaskmasterSettings,
    knowledge_identity: Option<super::KnowledgeIdentity>,
    adapter: AdapterIdentity,
    capability: InferenceCapability,
    trust_generation: u64,
}

#[cfg(test)]
impl CapturedInference {
    /// Include this in the eventual prompt cache key; approval cycles invalidate it.
    pub(crate) fn cache_identity(&self) -> Result<String, String> {
        let bytes =
            serde_json::to_vec(self).map_err(|_| "cannot encode inference evaluation identity")?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

fn resolve(snapshot: &HarnessSnapshot, id: &str) -> Option<(AdapterIdentity, InferenceCapability)> {
    let harness = snapshot.registry.get(id)?;
    if harness.definition.retired {
        return None;
    }
    let capability = harness.definition.inference.as_ref()?;
    let identity = AdapterIdentity::resolve(
        id,
        harness.origin,
        capability,
        std::env::var_os("PATH").as_deref(),
    )
    .ok()?;
    Some((identity, capability.clone()))
}

#[cfg(test)]
impl EvaluationSnapshot {
    /// Cheap, bounded local selection recheck; no new identity is acquired.
    pub(crate) fn native_executable_current(&self) -> bool {
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(binding) = self
            .native_revision
            .as_ref()
            .and_then(|revision| revision.registered_executable.as_ref())
        {
            return binding.is_current();
        }
        true
    }
}

pub(crate) struct NativePrivacyRouteExpectation<'a> {
    pub workspace: &'a Path,
    pub generation: u64,
    pub settings: &'a super::TaskmasterSettings,
    pub native: &'a super::super::provider_catalog::NativeRevision,
    pub allow_disabled: bool,
}

impl TaskmasterRuntime {
    /// Hold the native harness revision and Taskmaster snapshot identity
    /// through a provider side effect such as process spawn or HTTP send.
    #[cfg(test)]
    pub(crate) fn with_current_native_evaluation(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &EvaluationSnapshot,
        apply: impl FnOnce(),
    ) -> Result<bool, String> {
        self.with_current_native_data(harnesses, workspace, snapshot, |_| apply())
    }

    #[cfg(test)]
    fn with_current_native_data(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &EvaluationSnapshot,
        apply: impl FnOnce(&mut super::RuntimeData),
    ) -> Result<bool, String> {
        let Some(revision) = &snapshot.native_revision else {
            return Ok(false);
        };
        let Some(selection) = snapshot.settings.selection.as_ref() else {
            return Ok(false);
        };
        if revision.profile.id() != selection.provider {
            return Ok(false);
        }
        if !snapshot.native_executable_current() {
            return Ok(false);
        }
        let Some(workspace_key) = canonical_workspace_key(workspace) else {
            return Ok(false);
        };

        harnesses
            .with_locked_snapshot(|current| {
                if current.document_revision != revision.document_revision {
                    return Ok(false);
                }
                let _guard = PersistenceGuard::acquire(&self.root)?;
                let mut data = self.data.lock().expect("taskmaster runtime lock poisoned");
                reload_durable(&self.root, &mut data);
                if !data.ledger_readable
                    || data.ledger.generation != snapshot.generation
                    || effective_settings(&data.settings, &workspace_key) != snapshot.settings
                    || !proof_matches(&data, snapshot.knowledge_identity.as_ref())
                {
                    return Ok(false);
                }
                if !snapshot.native_executable_current() {
                    return Ok(false);
                }
                apply(&mut data);
                Ok(true)
            })
            .map_err(|_| "native inference configuration unavailable".to_string())?
    }

    /// Revalidate a captured native privacy route (Ollama or CLI Brain analysis)
    /// while holding `HarnessStore -> PersistenceGuard -> RuntimeData`, then
    /// invoke `apply` with those owners held so grant publication and process
    /// launch serialize against both harness-catalog and Taskmaster settings
    /// mutations.
    pub(crate) fn with_current_native_privacy_route<R>(
        &self,
        harnesses: &HarnessStore,
        expected: &NativePrivacyRouteExpectation<'_>,
        apply: impl FnOnce() -> R,
    ) -> Result<Option<R>, String> {
        let Some(selection) = expected.settings.selection.as_ref() else {
            return Ok(None);
        };
        let expected_profile = expected.native.profile;
        if expected_profile.id() != selection.provider {
            return Ok(None);
        }
        let Some(workspace_key) = canonical_workspace_key(expected.workspace) else {
            return Ok(None);
        };
        harnesses
            .with_locked_snapshot(|current| {
                if current.document_revision != expected.native.document_revision
                    || NativeProfile::resolve(&current, &selection.provider)
                        != Some(expected_profile)
                {
                    return Ok(None);
                }
                let _guard = PersistenceGuard::acquire(&self.root)?;
                let mut data = self
                    .data
                    .lock()
                    .map_err(|_| "taskmaster runtime lock unavailable".to_string())?;
                reload_durable(&self.root, &mut data);
                if !data.ledger_readable
                    || !data.settings_durable
                    || data.ledger.generation != expected.generation
                {
                    return Ok(None);
                }
                match expected_profile {
                    NativeProfile::Ollama => {
                        let current_effective = effective_settings(&data.settings, &workspace_key);
                        if current_effective != *expected.settings
                            || (!expected.allow_disabled && !current_effective.enabled)
                        {
                            return Ok(None);
                        }
                    }
                    NativeProfile::Codex | NativeProfile::Claude => {
                        if data.settings.selection != expected.settings.selection
                            || (!expected.allow_disabled
                                && !data.settings.background_brain_analysis)
                        {
                            return Ok(None);
                        }
                    }
                }
                Ok(Some(apply()))
            })
            .map_err(|_| "native inference configuration unavailable".to_string())?
    }

    /// Inspect the provider catalog against current trust state, verify the
    /// selected provider is ready, and bind its transport onto `snapshot`.
    pub(crate) fn bind_ready_evaluation_provider(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &mut EvaluationSnapshot,
    ) -> Result<(), ProviderBindError> {
        self.bind_ready_evaluation_provider_using(
            harnesses,
            workspace,
            snapshot,
            Self::bind_evaluation_transport,
        )
    }

    #[cfg(all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    ))]
    pub(crate) fn bind_ready_registered_brain_fixture(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &mut EvaluationSnapshot,
    ) -> Result<(), ProviderBindError> {
        self.bind_ready_evaluation_provider_using(
            harnesses,
            workspace,
            snapshot,
            |runtime, harnesses, workspace, snapshot, transport| {
                runtime.bind_evaluation_transport_with_capture(
                    harnesses,
                    workspace,
                    snapshot,
                    transport,
                    || crate::taskmaster::brain_analysis::registered_fixture_binding().map(Some),
                )
            },
        )
    }

    fn bind_ready_evaluation_provider_using(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &mut EvaluationSnapshot,
        bind: impl FnOnce(&Self, &HarnessStore, &Path, &mut EvaluationSnapshot, Transport) -> bool,
    ) -> Result<(), ProviderBindError> {
        let trust = InferenceTrustStore::new(self.root.clone());
        let providers = provider_catalog::inspect(harnesses, Some(&trust))
            .map_err(|_| ProviderBindError::CatalogUnavailable)?;
        let selection = snapshot
            .settings
            .selection
            .as_ref()
            .ok_or(ProviderBindError::MissingSelection)?;
        if provider_catalog::evaluation_availability(&providers, selection) != Availability::Ready {
            return Err(ProviderBindError::ProviderUnavailable);
        }
        let transport = providers
            .iter()
            .find(|provider| provider.id == selection.provider)
            .map(|provider| provider.transport.clone())
            .ok_or(ProviderBindError::ProviderUnavailable)?;
        if !bind(self, harnesses, workspace, snapshot, transport) {
            return Err(ProviderBindError::ProviderChanged);
        }
        Ok(())
    }

    /// Bind once before collecting permitted context. A custom selection that loses
    /// its capability or approval must abort, never use the native provider branch.
    pub(crate) fn bind_evaluation_transport(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &mut EvaluationSnapshot,
        transport: Transport,
    ) -> bool {
        self.bind_evaluation_transport_with_capture(
            harnesses,
            workspace,
            snapshot,
            transport,
            #[cfg(all(windows, target_arch = "x86_64"))]
            || {
                #[cfg(test)]
                {
                    Ok(None)
                }
                #[cfg(not(test))]
                {
                    crate::providers::native_inference::RegisteredCodexBinding::capture_current()
                }
            },
        )
    }

    fn bind_evaluation_transport_with_capture(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        snapshot: &mut EvaluationSnapshot,
        transport: Transport,
        #[cfg(all(windows, target_arch = "x86_64"))] capture: impl FnOnce() -> std::io::Result<
            Option<crate::providers::native_inference::RegisteredCodexBinding>,
        >,
    ) -> bool {
        snapshot.custom_inference = None;
        snapshot.native_revision = None;
        match transport {
            Transport::Native(revision) => {
                #[cfg(all(windows, target_arch = "x86_64"))]
                let revision = {
                    let mut revision = revision;
                    if revision.profile == NativeProfile::Codex {
                        let Ok(binding) = capture() else {
                            return false;
                        };
                        revision.registered_executable = binding;
                    }
                    revision
                };
                if !harnesses
                    .with_locked_snapshot(|current| {
                        current.document_revision == revision.document_revision
                    })
                    .unwrap_or(false)
                {
                    return false;
                }
                snapshot.native_revision = Some(revision);
                true
            }
            Transport::Unsupported => false,
            Transport::Custom => {
                let capture = if snapshot.settings.enabled {
                    self.capture_custom_inference(harnesses, workspace, snapshot)
                } else {
                    self.capture_manual_custom_inference(harnesses, workspace, snapshot)
                };
                let Ok(Some(captured)) = capture else {
                    return false;
                };
                snapshot.custom_inference = Some(captured);
                true
            }
        }
    }

    /// Invoke only the captured custom transport, revalidating through actual
    /// spawn. This does not reserve usage or accept output into recommendations;
    /// the scheduler must do both separately before this path can be activated.
    #[cfg(test)]
    pub(crate) fn invoke_custom_inference(
        &self,
        harnesses: &HarnessStore,
        captured: &CapturedInference,
        prompt: String,
    ) -> Result<String, ProviderOperationError> {
        let mut gate = |start: &mut dyn FnMut() -> std::io::Result<()>| Some(start());
        self.invoke_custom_inference_inner(harnesses, captured, prompt, &mut gate, None)
    }

    #[cfg(test)]
    fn invoke_custom_inference_inner(
        &self,
        harnesses: &HarnessStore,
        captured: &CapturedInference,
        prompt: String,
        dispatch_gate: &mut crate::providers::ProviderDispatchGate<'_>,
        control: Option<&crate::providers::InferenceControl>,
    ) -> Result<String, ProviderOperationError> {
        let stale = || ProviderOperationError {
            code: ProviderOperationErrorCode::StaleGeneration,
            message: "custom inference authorization or configuration changed".into(),
        };
        if !self
            .with_current_custom_inference(harnesses, captured, || {})
            .map_err(|_| ProviderOperationError {
                code: ProviderOperationErrorCode::VerificationRequired,
                message: "custom inference authorization could not be verified".into(),
            })?
        {
            return Err(stale());
        }
        let selection = captured.settings.selection.as_ref().ok_or_else(stale)?;
        let prepared = custom_inference::prepare(
            &captured.capability,
            captured.adapter.resolved_path(),
            &selection.model,
            selection.reasoning_effort.as_deref(),
            prompt,
        )?;
        prepared.run_with_spawn_and_prepare_controlled(
            |command, prepare_child| {
                let mut child = None;
                let mut dispatched = false;
                let current = self
                    .with_current_custom_inference(harnesses, captured, || {
                        let mut spawn = || {
                            if control.is_some_and(|c| c.is_cancelled() || c.remaining().is_zero())
                            {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::Interrupted,
                                    "cancelled",
                                ));
                            }
                            child = Some(command.spawn().and_then(|mut child| {
                                prepare_child(&mut child)?;
                                Ok(child)
                            }));
                            child
                                .as_ref()
                                .expect("spawn result was recorded")
                                .as_ref()
                                .map(|_| ())
                                .map_err(|error| {
                                    std::io::Error::new(error.kind(), error.to_string())
                                })
                        };
                        dispatched = dispatch_gate(&mut spawn).is_some();
                    })
                    .map_err(|_| ProviderOperationError {
                        code: ProviderOperationErrorCode::VerificationRequired,
                        message: "custom inference authorization could not be verified".into(),
                    })?;
                if !current {
                    return Err(stale());
                }
                if !dispatched {
                    return Err(ProviderOperationError {
                        code: ProviderOperationErrorCode::StaleGeneration,
                        message: "workspace changed before custom inference was dispatched".into(),
                    });
                }
                child.ok_or_else(stale)
            },
            control,
        )
    }

    /// Capture only an approved, currently selected custom definition. No process is run.
    pub(crate) fn capture_custom_inference(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        evaluation: &EvaluationSnapshot,
    ) -> Result<Option<CapturedInference>, String> {
        self.capture_custom_inference_with_disabled(harnesses, workspace, evaluation, false)
    }

    pub(crate) fn capture_manual_custom_inference(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        evaluation: &EvaluationSnapshot,
    ) -> Result<Option<CapturedInference>, String> {
        self.capture_custom_inference_with_disabled(harnesses, workspace, evaluation, true)
    }

    fn capture_custom_inference_with_disabled(
        &self,
        harnesses: &HarnessStore,
        workspace: &Path,
        evaluation: &EvaluationSnapshot,
        allow_disabled: bool,
    ) -> Result<Option<CapturedInference>, String> {
        let Some(workspace) = canonical_workspace_key(workspace) else {
            return Ok(None);
        };
        let Some(selection) = evaluation.settings.selection.as_ref() else {
            return Ok(None);
        };
        validate_selection(selection)?;
        harnesses
            .with_locked_snapshot(|snapshot| {
                let guard = PersistenceGuard::acquire(&self.root)?;
                let Some((adapter, capability)) = resolve(&snapshot, &selection.provider) else {
                    return Ok(None);
                };
                if selection.reasoning_effort.is_some()
                    && capability.reasoning_effort_args().is_none()
                {
                    return Ok(None);
                }
                let trust = InferenceTrustStore::new(self.root.clone())
                    .inspect_guarded(&guard, &adapter)?;
                if !trust.approved {
                    return Ok(None);
                }
                let mut data = self
                    .data
                    .lock()
                    .map_err(|_| "taskmaster runtime lock unavailable")?;
                reload_durable(&self.root, &mut data);
                if !data.ledger_readable
                    || !proof_matches(&data, evaluation.knowledge_identity.as_ref())
                    || data.ledger.generation != evaluation.generation
                    || (!allow_disabled && !evaluation.settings.enabled)
                    || effective_settings(&data.settings, &workspace) != evaluation.settings
                {
                    return Ok(None);
                }
                Ok(Some(CapturedInference {
                    root: self.root.clone(),
                    workspace,
                    runtime_generation: evaluation.generation,
                    settings: evaluation.settings.clone(),
                    knowledge_identity: evaluation.knowledge_identity.clone(),
                    adapter,
                    capability,
                    trust_generation: trust.revision.generation,
                }))
            })
            .map_err(|_| "inference harness configuration unavailable".to_string())?
    }

    /// Revalidate and execute one short synchronous action under the mutation locks.
    /// Use for spawning a process or committing a validated result, never waiting
    /// for inference completion. The action must not call other locking store APIs.
    /// The caller still checks live workspace identity and model evidence inside
    /// the action; this guard does not validate recommendation content.
    #[cfg(test)]
    pub(crate) fn with_current_custom_inference(
        &self,
        harnesses: &HarnessStore,
        captured: &CapturedInference,
        apply: impl FnOnce(),
    ) -> Result<bool, String> {
        self.with_current_custom_data(harnesses, captured, |_| apply())
    }

    #[cfg(test)]
    fn with_current_custom_data(
        &self,
        harnesses: &HarnessStore,
        captured: &CapturedInference,
        apply: impl FnOnce(&mut super::RuntimeData),
    ) -> Result<bool, String> {
        if self.root != captured.root {
            return Ok(false);
        }
        harnesses
            .with_locked_snapshot(|snapshot| {
                let guard = PersistenceGuard::acquire(&self.root)?;
                let Some((adapter, _)) = resolve(&snapshot, captured.adapter.harness_id()) else {
                    return Ok(false);
                };
                if adapter != captured.adapter {
                    return Ok(false);
                }
                let trust = InferenceTrustStore::new(self.root.clone())
                    .inspect_guarded(&guard, &adapter)?;
                if !trust.approved || trust.revision.generation != captured.trust_generation {
                    return Ok(false);
                }
                let mut data = self
                    .data
                    .lock()
                    .map_err(|_| "taskmaster runtime lock unavailable")?;
                reload_durable(&self.root, &mut data);
                if !data.ledger_readable
                    || !proof_matches(&data, captured.knowledge_identity.as_ref())
                    || data.ledger.generation != captured.runtime_generation
                    || effective_settings(&data.settings, &captured.workspace) != captured.settings
                {
                    return Ok(false);
                }
                apply(&mut data);
                Ok(true)
            })
            .map_err(|_| "inference harness configuration unavailable".to_string())?
    }
}

#[cfg(test)]
mod tests;
