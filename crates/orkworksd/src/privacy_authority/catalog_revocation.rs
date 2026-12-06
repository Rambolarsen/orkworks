//! Pre-publish privacy-authority revocation for harness catalog and custom
//! inference-trust mutations. Runs under the existing catalog/trust mutation
//! owners with `privacy_authority::Store` as the innermost lock.
use super::{Error, Purpose};
use crate::{
    harness::{
        definition::{DefinitionOrigin, ModelCapability, PromptTransport},
        inference::InferenceCapability,
        registry::ResolvedHarnessRegistry,
        store::HarnessCatalogState,
    },
    providers::{native_inference::NativeProfile, ProviderDefinition},
    AppState,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CatalogRevocationScope {
    None,
    PeonOnly,
    TaskmasterOnly,
    PeonAndTaskmaster,
}

#[derive(PartialEq, Eq)]
struct PeonProviderKey<'a> {
    command: &'a str,
    default_args: &'a [String],
    model_arg_template: Option<&'a str>,
    supports_model: bool,
    timeout_secs: u64,
    prompt_transport: &'a PromptTransport,
    reasoning_effort_args: &'a [String],
    model_discovery: Option<&'a ModelCapability>,
}

fn peon_provider_map(registry: &ResolvedHarnessRegistry) -> BTreeMap<&str, PeonProviderKey<'_>> {
    registry
        .providers()
        .iter()
        .map(|definition| {
            let ProviderDefinition {
                id,
                label: _,
                command,
                default_args,
                model_arg_template,
                supports_model,
                timeout_secs,
                prompt_transport,
                reasoning_effort_args,
                model_discovery,
            } = definition;
            (
                id.as_str(),
                PeonProviderKey {
                    command: command.as_str(),
                    default_args: default_args.as_slice(),
                    model_arg_template: model_arg_template.as_deref(),
                    supports_model: *supports_model,
                    timeout_secs: *timeout_secs,
                    prompt_transport,
                    reasoning_effort_args: reasoning_effort_args.as_slice(),
                    model_discovery: model_discovery.as_ref(),
                },
            )
        })
        .collect()
}

fn peon_catalog_changed(before: &HarnessCatalogState<'_>, after: &HarnessCatalogState<'_>) -> bool {
    if peon_provider_map(before.registry) != peon_provider_map(after.registry) {
        return true;
    }
    // A custom "ollama" harness shadows or unshadows the code-owned Ollama route
    // even when it defines no `peon` capability.
    before.registry.get("ollama").is_some() != after.registry.get("ollama").is_some()
}

type InferenceEntry<'a> = (DefinitionOrigin, bool, &'a InferenceCapability);

fn inference_entry<'a>(
    registry: &'a ResolvedHarnessRegistry,
    id: &str,
) -> Option<InferenceEntry<'a>> {
    let harness = registry.get(id)?;
    harness
        .definition
        .inference
        .as_ref()
        .map(|inference| (harness.origin, harness.definition.retired, inference))
}

fn taskmaster_catalog_changed(
    before: &HarnessCatalogState<'_>,
    after: &HarnessCatalogState<'_>,
) -> bool {
    for native_id in ["codex", "claude-code", "ollama"] {
        if NativeProfile::resolve_from(before.registry, before.stored_patches, native_id)
            != NativeProfile::resolve_from(after.registry, after.stored_patches, native_id)
        {
            return true;
        }
    }
    let ids: BTreeSet<&str> = before.registry.ids().chain(after.registry.ids()).collect();
    ids.into_iter()
        .any(|id| inference_entry(before.registry, id) != inference_entry(after.registry, id))
}

pub(crate) fn required_catalog_revocation(
    before: HarnessCatalogState<'_>,
    after: HarnessCatalogState<'_>,
) -> CatalogRevocationScope {
    match (
        peon_catalog_changed(&before, &after),
        taskmaster_catalog_changed(&before, &after),
    ) {
        (false, false) => CatalogRevocationScope::None,
        (true, false) => CatalogRevocationScope::PeonOnly,
        (false, true) => CatalogRevocationScope::TaskmasterOnly,
        (true, true) => CatalogRevocationScope::PeonAndTaskmaster,
    }
}

/// Compile-time guard: every `NativeProfile` variant must be checked in
/// `taskmaster_catalog_changed`.
const fn _assert_all_native_profiles_covered(profile: NativeProfile) -> &'static str {
    match profile {
        NativeProfile::Codex => "codex",
        NativeProfile::Claude => "claude-code",
        NativeProfile::Ollama => "ollama",
    }
}

/// Compile-time guard: `CatalogRevocationScope::PeonAndTaskmaster` uses
/// `Store::revoke_all` only because every `Purpose` belongs to Peon or Taskmaster.
const fn _assert_all_purposes_covered(purpose: Purpose) -> bool {
    match purpose {
        Purpose::Peon | Purpose::TaskmasterManual | Purpose::TaskmasterBackground => true,
    }
}

pub(crate) fn revoke_for_harness_catalog_change(
    state: &AppState,
    before: HarnessCatalogState<'_>,
    after: HarnessCatalogState<'_>,
) -> Result<(), Error> {
    let scope = required_catalog_revocation(before, after);
    if scope == CatalogRevocationScope::None {
        return Ok(());
    }
    let Some(store) = state.providers.privacy_authority() else {
        #[cfg(test)]
        return Ok(()); // Ordinary harness fixtures have no real profile store.
        #[cfg(not(test))]
        return Err(Error::Unavailable);
    };
    let expected = store
        .inspect()
        .map(|snapshot| snapshot.revision)
        .unwrap_or(None);
    match scope {
        CatalogRevocationScope::None => Ok(()),
        CatalogRevocationScope::PeonOnly => {
            store.revoke_purpose(expected, Purpose::Peon).map(|_| ())
        }
        CatalogRevocationScope::TaskmasterOnly => store.revoke_taskmaster(expected).map(|_| ()),
        CatalogRevocationScope::PeonAndTaskmaster => store.revoke_all(expected).map(|_| ()),
    }
}

pub(crate) fn revoke_taskmaster_for_inference_trust_change(state: &AppState) -> Result<(), Error> {
    let Some(store) = state.providers.privacy_authority() else {
        #[cfg(test)]
        return Ok(()); // Ordinary inference-trust fixtures have no real profile store.
        #[cfg(not(test))]
        return Err(Error::Unavailable);
    };
    let expected = store
        .inspect()
        .map(|snapshot| snapshot.revision)
        .unwrap_or(None);
    store.revoke_taskmaster(expected).map(|_| ())
}
