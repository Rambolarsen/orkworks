use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, RwLock};

use serde::Serialize;

use super::compatibility::{derive_compatibility_metadata, CompatibilityMetadata};
#[cfg(test)]
use super::definition::PromptTransport;
use super::definition::{
    BuiltinDocument, DefinitionOrigin, HarnessDiagnostic, HarnessUserDocument,
};
use super::definition::{CapacityCapability, LaunchCapability};
use super::definition::{HarnessDefinition, ModelCapability, PeonCapability};
use crate::providers::ProviderDefinition;

use super::integration::{integration_key, IntegrationConsumer, IntegrationKey};

#[derive(Clone, Debug)]
pub(crate) struct ResolvedIntegrationGroup {
    pub key: IntegrationKey,
    pub consumers: Vec<IntegrationConsumer>,
    pub representative: ResolvedHarness,
}

#[derive(Clone, Debug, Ord, PartialOrd, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CapabilityName {
    Launch,
    ResumeExact,
    ResumeLatestCwd,
    ResumeLatestRepo,
    Models,
    Peon,
    Capacity,
    NativeSessionId,
    Attention,
    #[allow(dead_code)]
    Lifecycle,
    Voice,
    WorkspaceIntegration,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedHarness {
    pub definition: HarnessDefinition,
    pub origin: DefinitionOrigin,
    pub compatibility: CompatibilityMetadata,
    pub effective_capabilities: BTreeSet<CapabilityName>,
}

impl ResolvedHarness {
    pub(crate) fn initial_work_hook_active(&self) -> bool {
        self.effective_capabilities
            .contains(&CapabilityName::Attention)
            && !matches!(
                self.definition.session_signals,
                Some(
                    super::definition::SessionSignalBinding::Codex
                        | super::definition::SessionSignalBinding::OpenCode
                        | super::definition::SessionSignalBinding::Antigravity
                )
            )
    }

    pub(crate) fn build_launch(
        &self,
        cwd: &str,
        model: Option<&str>,
    ) -> crate::harness::CommandSpec {
        match &self.definition.launch {
            LaunchCapability::PlatformShell { .. } => crate::harness::default_shell_command(cwd),
            LaunchCapability::CommandTemplate {
                command,
                args,
                model_prefix,
            } => {
                let model = model
                    .map(|model| format!("{}{}", model_prefix.as_deref().unwrap_or(""), model));
                let mut rendered = Vec::with_capacity(args.len());
                for arg in args {
                    if model.is_none() && arg.contains("{model}") {
                        // A standalone `{model}` placeholder is a value paired with
                        // the flag rendered just before it (e.g. `["--model",
                        // "{model}"]`); drop that flag too. A combined form like
                        // `"--model={model}"` carries its own flag, so only this
                        // argument is omitted.
                        if arg == "{model}" {
                            let _ = rendered.pop();
                        }
                    } else {
                        rendered.push(arg.replace("{model}", model.as_deref().unwrap_or_default()));
                    }
                }
                crate::harness::CommandSpec {
                    program: command.clone(),
                    args: rendered,
                    cwd: cwd.into(),
                }
            }
        }
    }

    pub(crate) fn launch_command(&self) -> String {
        match &self.definition.launch {
            LaunchCapability::CommandTemplate { command, .. } => command.clone(),
            LaunchCapability::PlatformShell { .. } => String::new(),
        }
    }

    /// Static launch models for harnesses that are not Peon providers, so the
    /// New Session dialog can offer them without provider discovery.
    pub(crate) fn session_model_catalog(&self) -> Option<Vec<String>> {
        match &self.definition.models {
            Some(ModelCapability::Static { models }) if !self.definition.retired => {
                Some(models.clone())
            }
            _ => None,
        }
    }

    pub(crate) fn augment_launch_for_integration(
        &self,
        command: &mut crate::harness::CommandSpec,
        enabled: bool,
        reporter: Option<&std::path::Path>,
    ) -> Result<(), crate::harness::integration::IntegrationError> {
        if let Some(binding) = &self.definition.integration {
            crate::harness::integration::handler(binding).augment_launch(command, enabled, reporter)
        } else {
            Ok(())
        }
    }

    pub(crate) fn integration_launch_enabled(
        &self,
        metadata_root: Option<&std::path::Path>,
    ) -> Result<bool, crate::harness::integration::IntegrationError> {
        match &self.definition.integration {
            Some(binding) => {
                crate::harness::integration::handler(binding).launch_enabled(metadata_root)
            }
            None => Ok(false),
        }
    }

    pub(crate) fn integration_status(
        &self,
        ctx: &crate::harness::integration::IntegrationContext<'_>,
    ) -> Result<
        crate::harness::integration::IntegrationStatus,
        crate::harness::integration::IntegrationError,
    > {
        match &self.definition.integration {
            Some(binding) => crate::harness::integration::handler(binding).status(ctx),
            None => Ok(crate::harness::integrations::generic_shell_status(
                &self.definition.id,
                ctx.workspace,
                ctx.enabled,
                ctx.detected_tool.is_some(),
            )),
        }
    }

    pub(crate) fn integration_install(
        &self,
        ctx: &crate::harness::integration::IntegrationContext<'_>,
    ) -> Result<
        crate::harness::integration::IntegrationStatus,
        crate::harness::integration::IntegrationError,
    > {
        match &self.definition.integration {
            Some(binding) => crate::harness::integration::handler(binding).install(ctx),
            None => Ok(crate::harness::integrations::generic_shell_status(
                &self.definition.id,
                ctx.workspace,
                ctx.enabled,
                ctx.detected_tool.is_some(),
            )),
        }
    }

    pub(crate) fn integration_uninstall(
        &self,
        ctx: &crate::harness::integration::IntegrationContext<'_>,
    ) -> Result<
        crate::harness::integration::IntegrationStatus,
        crate::harness::integration::IntegrationError,
    > {
        match &self.definition.integration {
            Some(binding) => crate::harness::integration::handler(binding).uninstall(ctx),
            None => Ok(crate::harness::integrations::generic_shell_status(
                &self.definition.id,
                ctx.workspace,
                ctx.enabled,
                ctx.detected_tool.is_some(),
            )),
        }
    }

    pub(crate) fn build_resume(
        &self,
        strategy: crate::harness::ResumeStrategy,
        cwd: &str,
        harness_session_id: Option<&str>,
        repo_root: Option<&str>,
        model: Option<&str>,
    ) -> Option<crate::harness::CommandSpec> {
        if self.definition.retired {
            return None;
        }
        if self.definition.id == "codex"
            && (strategy != crate::harness::ResumeStrategy::Exact
                || !self.codex_exact_resume_uses_native_id())
        {
            return None;
        }
        let resume = self.definition.resume.as_ref()?;
        let harness_session_id = if strategy == crate::harness::ResumeStrategy::Exact {
            Some(crate::resume_diagnostics::valid_native_session_id(
                harness_session_id,
            )?)
        } else {
            None
        };
        let template = match strategy {
            crate::harness::ResumeStrategy::Exact => resume.exact.as_ref()?,
            crate::harness::ResumeStrategy::LatestCwd => resume.latest_cwd.as_ref()?,
            crate::harness::ResumeStrategy::LatestRepo => resume.latest_repo.as_ref()?,
            crate::harness::ResumeStrategy::None => return None,
        };
        Some(crate::harness::render_command_template(
            template,
            cwd,
            repo_root,
            harness_session_id,
            model,
        ))
    }

    pub(crate) fn capacity_patterns(&self) -> &[String] {
        match self.definition.capacity.as_ref() {
            Some(CapacityCapability::TerminalPatterns { limit_patterns }) => limit_patterns,
            None => &[],
        }
    }

    #[cfg(test)]
    pub(crate) fn select_resume_strategy(
        &self,
        memory: &crate::harness::ResumeMemory,
    ) -> crate::harness::ResumeStrategy {
        let valid_id = crate::resume_diagnostics::valid_native_session_id(
            memory.harness_session_id.as_deref(),
        );
        if self.definition.retired || memory.state != crate::harness::ResumeState::Available {
            return crate::harness::ResumeStrategy::None;
        }
        if self.definition.id == "codex" {
            return if valid_id.is_some() && self.codex_exact_resume_uses_native_id() {
                crate::harness::ResumeStrategy::Exact
            } else {
                crate::harness::ResumeStrategy::None
            };
        }
        let Some(resume) = self.definition.resume.as_ref() else {
            return crate::harness::ResumeStrategy::None;
        };
        if resume.exact.is_some() && valid_id.is_some() {
            crate::harness::ResumeStrategy::Exact
        } else if resume.latest_cwd.is_some() && memory.latest_fallback {
            crate::harness::ResumeStrategy::LatestCwd
        } else if resume.latest_repo.is_some() && memory.latest_fallback {
            crate::harness::ResumeStrategy::LatestRepo
        } else {
            crate::harness::ResumeStrategy::None
        }
    }

    pub(crate) fn resume_flags(&self) -> (bool, bool, bool) {
        if self.definition.retired {
            return (false, false, false);
        }
        if self.definition.id == "codex" {
            return (self.codex_exact_resume_uses_native_id(), false, false);
        }
        let Some(resume) = self.definition.resume.as_ref() else {
            return (false, false, false);
        };
        (
            resume.exact.is_some(),
            resume.latest_cwd.is_some(),
            resume.latest_repo.is_some(),
        )
    }

    fn codex_exact_resume_uses_native_id(&self) -> bool {
        self.definition
            .resume
            .as_ref()
            .and_then(|resume| resume.exact.as_ref())
            .is_some_and(|template| {
                let executable = template
                    .command
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(&template.command);
                matches!(executable, "codex" | "codex.exe")
                    && template.args.first().is_some_and(|arg| arg == "resume")
                    && template
                        .args
                        .get(1)
                        .is_some_and(|arg| arg == "{harnessSessionId}")
                    && !template
                        .args
                        .iter()
                        .any(|argument| argument.starts_with("--last"))
            })
    }
}

pub(crate) struct ResolvedHarnessRegistry {
    ordered: Vec<ResolvedHarness>,
    by_id: HashMap<String, usize>,
    aliases: HashMap<String, String>,
    diagnostics: Vec<HarnessDiagnostic>,
    providers: Vec<ProviderDefinition>,
}

impl ResolvedHarnessRegistry {
    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.ordered
            .iter()
            .map(|harness| harness.definition.id.as_str())
    }
    pub(crate) fn get(&self, id: &str) -> Option<&ResolvedHarness> {
        let canonical = self.aliases.get(id).map(String::as_str).unwrap_or(id);
        self.by_id.get(canonical).map(|index| &self.ordered[*index])
    }
    pub(crate) fn providers(&self) -> &[ProviderDefinition] {
        &self.providers
    }
    #[allow(dead_code)]
    pub(crate) fn diagnostics(&self) -> &[HarnessDiagnostic] {
        &self.diagnostics
    }
    pub(crate) fn with_diagnostics(mut self, mut diagnostics: Vec<HarnessDiagnostic>) -> Self {
        self.diagnostics.append(&mut diagnostics);
        self
    }

    /// Groups the active, resolvable harnesses by the code-owned integration
    /// adapter and target. Missing IDs are intentionally ignored here: the
    /// workspace application normalizes them before active selections are
    /// persisted, while cleanup must remain safe if it observes an older
    /// workspace snapshot.
    pub(crate) fn integration_groups(
        &self,
        active_ids: &[String],
    ) -> Result<Vec<ResolvedIntegrationGroup>, crate::harness::integration::IntegrationError> {
        let mut groups: std::collections::BTreeMap<IntegrationKey, ResolvedIntegrationGroup> =
            std::collections::BTreeMap::new();
        let mut seen = HashSet::new();
        for requested_id in active_ids {
            let Some(harness) = self.get(requested_id) else {
                continue;
            };
            if harness.definition.retired {
                continue;
            }
            if !seen.insert(harness.definition.id.clone()) {
                continue;
            }
            let Some(binding) = harness.definition.integration.as_ref() else {
                continue;
            };
            let key = integration_key(binding);
            let group = groups
                .entry(key.clone())
                .or_insert_with(|| ResolvedIntegrationGroup {
                    key,
                    consumers: Vec::new(),
                    representative: harness.clone(),
                });
            group.consumers.push(IntegrationConsumer {
                harness_id: harness.definition.id.clone(),
                harness_name: harness.definition.name.clone(),
            });
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        for group in &mut groups {
            // Detection and file ownership are adapter concerns, so a custom
            // consumer must not make its launch command the representative
            // for the shared integration.
            if let Some(representative) = self.canonical_integration_harness(&group.key) {
                group.representative = representative;
            }
        }
        Ok(groups)
    }

    /// Resolves a code-owned adapter key to one representative harness. The
    /// representative is always the built-in/override definition when one is
    /// available, so custom launch commands cannot change adapter detection
    /// or file ownership. The active consumers remain attached to the group
    /// for UI identity and enablement.
    pub(crate) fn integration_group_for_key(
        &self,
        key: &IntegrationKey,
        active_ids: &[String],
    ) -> Option<ResolvedIntegrationGroup> {
        let active_group = self
            .integration_groups(active_ids)
            .ok()?
            .into_iter()
            .find(|group| group.key == *key);
        if let Some(mut active_group) = active_group {
            if let Some(representative) = self.canonical_integration_harness(key) {
                active_group.representative = representative;
            }
            return Some(active_group);
        }
        self.canonical_integration_harness(key)
            .or_else(|| {
                self.ordered
                    .iter()
                    .find(|harness| {
                        !harness.definition.retired
                            && harness
                                .definition
                                .integration
                                .as_ref()
                                .is_some_and(|binding| integration_key(binding) == *key)
                    })
                    .cloned()
            })
            .map(|representative| ResolvedIntegrationGroup {
                key: key.clone(),
                consumers: Vec::new(),
                representative: representative.clone(),
            })
    }

    fn canonical_integration_harness(&self, key: &IntegrationKey) -> Option<ResolvedHarness> {
        self.ordered
            .iter()
            .find(|harness| {
                matches!(
                    harness.origin,
                    DefinitionOrigin::Builtin | DefinitionOrigin::Override
                ) && !harness.definition.retired
                    && harness
                        .definition
                        .integration
                        .as_ref()
                        .is_some_and(|binding| integration_key(binding) == *key)
            })
            .cloned()
    }
}

pub(crate) type HarnessCatalog = Arc<RwLock<Arc<ResolvedHarnessRegistry>>>;

pub(crate) fn resolve_document(
    builtins: &BuiltinDocument,
    user: &HarnessUserDocument,
) -> Result<ResolvedHarnessRegistry, Vec<HarnessDiagnostic>> {
    if builtins.version != 2 || !matches!(user.version, 2 | 3) {
        return Err(vec![HarnessDiagnostic {
            harness_id: None,
            code: "unsupported_document_version".into(),
            message: "Harness documents must use version 2 or 3.".into(),
            path: None,
        }]);
    }
    let mut diagnostics = Vec::new();
    let mut ordered = Vec::new();
    let mut ids = HashSet::new();
    for builtin in &builtins.builtins {
        if !ids.insert(builtin.id.clone()) {
            diagnostics.push(HarnessDiagnostic::for_id(
                &builtin.id,
                "duplicate_builtin",
                "Built-in ID is duplicated.",
            ));
            continue;
        }
        match builtin.validate(DefinitionOrigin::Builtin) {
            Ok(()) => ordered.push(ResolvedHarness {
                definition: builtin.clone(),
                origin: DefinitionOrigin::Builtin,
                compatibility: builtin_compatibility_metadata(builtin),
                effective_capabilities: capability_names(builtin),
            }),
            Err(errors) => diagnostics.extend(errors),
        }
    }
    for (id, patch) in &user.overrides {
        let Some(harness) = ordered
            .iter_mut()
            .find(|harness| harness.definition.id == *id)
        else {
            diagnostics.push(HarnessDiagnostic::for_id(
                id,
                "unknown_override",
                "Override does not match a built-in harness.",
            ));
            continue;
        };
        match harness.definition.apply_patch(patch) {
            Ok(definition) => {
                harness.effective_capabilities = capability_names(&definition);
                harness.compatibility = builtin_compatibility_metadata(&definition);
                harness.definition = definition;
                harness.origin = DefinitionOrigin::Override;
            }
            Err(error) => diagnostics.push(error),
        }
    }
    for custom in &user.custom {
        if !ids.insert(custom.id.clone()) || custom.id == "gh-copilot" {
            diagnostics.push(HarnessDiagnostic::for_id(
                &custom.id,
                "custom_id_collision",
                "Custom ID collides with a built-in or compatibility alias.",
            ));
            continue;
        }
        match custom.validate(DefinitionOrigin::Custom) {
            Ok(()) => {
                let compatibility =
                    derive_compatibility_metadata(user.compatibility_profile(&custom.id));
                let mut definition = custom.clone();
                definition.session_signals = compatibility.session_signals.clone();
                definition.integration = compatibility.integration.clone();
                ordered.push(ResolvedHarness {
                    effective_capabilities: capability_names(&definition),
                    definition,
                    origin: DefinitionOrigin::Custom,
                    compatibility,
                });
            }
            Err(errors) => diagnostics.extend(errors),
        }
    }
    let by_id = ordered
        .iter()
        .enumerate()
        .map(|(index, harness)| (harness.definition.id.clone(), index))
        .collect();
    let aliases = HashMap::from([("gh-copilot".to_owned(), "copilot".to_owned())]);
    let providers = ordered.iter().filter_map(provider_from_harness).collect();
    Ok(ResolvedHarnessRegistry {
        ordered,
        by_id,
        aliases,
        diagnostics,
        providers,
    })
}

fn builtin_compatibility_metadata(definition: &HarnessDefinition) -> CompatibilityMetadata {
    CompatibilityMetadata {
        profile: None,
        session_signals: definition.session_signals.clone(),
        integration: definition.integration.clone(),
    }
}

fn capability_names(definition: &HarnessDefinition) -> BTreeSet<CapabilityName> {
    if definition.retired {
        return BTreeSet::new();
    }
    let mut names = BTreeSet::from([CapabilityName::Launch]);
    if let Some(resume) = &definition.resume {
        if resume.exact.is_some() {
            names.insert(CapabilityName::ResumeExact);
        }
        if resume.latest_cwd.is_some() {
            names.insert(CapabilityName::ResumeLatestCwd);
        }
        if resume.latest_repo.is_some() {
            names.insert(CapabilityName::ResumeLatestRepo);
        }
    }
    if definition.models.is_some() {
        names.insert(CapabilityName::Models);
    }
    if definition.peon.is_some() {
        names.insert(CapabilityName::Peon);
    }
    if definition.capacity.is_some() {
        names.insert(CapabilityName::Capacity);
    }
    if definition.voice.as_ref().is_some_and(|voice| {
        voice.native_voice
            || voice.requires_microphone_permission
            || voice.orkworks_dictation
            || voice.orkworks_voice_commands
    }) {
        names.insert(CapabilityName::Voice);
    }
    if let Some(binding) = &definition.session_signals {
        // Keep this aligned with the evidence register.
        match binding {
            super::definition::SessionSignalBinding::Claude
            | super::definition::SessionSignalBinding::Gemini
            | super::definition::SessionSignalBinding::Copilot => {
                names.insert(CapabilityName::NativeSessionId);
            }
            super::definition::SessionSignalBinding::OpenCode => {
                names.insert(CapabilityName::NativeSessionId);
                names.insert(CapabilityName::Attention);
            }
            super::definition::SessionSignalBinding::Codex
            | super::definition::SessionSignalBinding::Antigravity => {
                names.insert(CapabilityName::NativeSessionId);
                names.insert(CapabilityName::Attention);
            }
        }
    }
    if definition.integration.is_some() {
        names.insert(CapabilityName::WorkspaceIntegration);
    }
    names
}

fn provider_from_harness(harness: &ResolvedHarness) -> Option<ProviderDefinition> {
    if harness.definition.retired {
        return None;
    }
    let PeonCapability {
        command_override,
        args,
        model_arg_template,
        supports_model,
        timeout_secs,
        prompt_transport,
        reasoning_effort_args,
    } = harness.definition.peon.as_ref()?.clone();
    let command = command_override.unwrap_or_else(|| harness.launch_command());
    Some(ProviderDefinition {
        id: harness.definition.id.clone(),
        label: harness.definition.name.clone(),
        command,
        default_args: args,
        model_arg_template,
        supports_model,
        timeout_secs,
        prompt_transport,
        reasoning_effort_args,
        model_discovery: harness.definition.models.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::compatibility::CompatibilityProfile;
    use crate::harness::definition::{BuiltinDocument, HarnessPatch, EMBEDDED_BUILTINS};

    fn custom_copilot_definition(builtins: &BuiltinDocument, id: &str) -> HarnessDefinition {
        let mut custom = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "copilot")
            .expect("embedded Copilot definition")
            .clone();
        custom.id = id.into();
        custom.name = "Copilot Local".into();
        custom.session_signals = None;
        custom.integration = None;
        custom
    }

    fn test_document_with_profile(id: &str, profile: CompatibilityProfile) -> HarnessUserDocument {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut document = HarnessUserDocument::default();
        document
            .custom
            .push(custom_copilot_definition(&builtins, id));
        document.set_compatibility_profile(id, profile).unwrap();
        document
    }

    fn test_reporter_assets() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        crate::harness::integration::ReporterAssetResolver,
    ) {
        use crate::harness::integrations::ReporterPlatform;

        let assets = tempfile::tempdir().unwrap();
        std::fs::write(
            assets.path().join(ReporterPlatform::Posix.asset_name()),
            "#!/bin/sh\n",
        )
        .unwrap();
        std::fs::write(
            assets
                .path()
                .join(ReporterPlatform::WindowsPowerShell.asset_name()),
            "# noop\n",
        )
        .unwrap();
        let stable = tempfile::tempdir().unwrap();
        let resolver = crate::harness::integration::ReporterAssetResolver {
            source_dir: assets.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };
        (assets, stable, resolver)
    }

    #[test]
    fn integration_install_and_uninstall_round_trip_for_claude_code() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let user = HarnessUserDocument::default();
        let resolved = resolve_document(&builtins, &user).unwrap();
        let claude = resolved.get("claude-code").unwrap();

        let workspace = tempfile::tempdir().unwrap();
        // Claude's handler is a JsonHookHandler, which refuses to touch a
        // config file outside a Git workspace where the target is ignored
        // (see `ValidatedWorkspaceTarget::require_local_or_ignored_untracked`
        // in harness/integration.rs) — without this, install/uninstall below
        // return `UnsafeTarget { code: "not_git_workspace" }` and `.unwrap()` panics.
        git2::Repository::init(workspace.path()).unwrap();
        std::fs::write(
            workspace.path().join(".gitignore"),
            ".claude/settings.local.json\n",
        )
        .unwrap();
        let (_assets, _stable, reporter_assets) = test_reporter_assets();
        let orkworks_root = tempfile::tempdir().unwrap();
        let ctx = crate::harness::integration::IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: orkworks_root.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter_assets,
        };

        let installed = claude.integration_install(&ctx).unwrap();
        assert_eq!(
            installed.registration,
            crate::harness::integration::IntegrationRegistration::Installed
        );

        let uninstalled = claude.integration_uninstall(&ctx).unwrap();
        assert_eq!(
            uninstalled.registration,
            crate::harness::integration::IntegrationRegistration::Absent
        );
    }

    #[test]
    fn integration_install_on_a_harness_with_no_binding_is_a_no_op() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let user = HarnessUserDocument::default();
        let resolved = resolve_document(&builtins, &user).unwrap();
        let shell = resolved.get("generic-shell").unwrap();

        let workspace = tempfile::tempdir().unwrap();
        let (_assets, _stable, reporter_assets) = test_reporter_assets();
        let orkworks_root = tempfile::tempdir().unwrap();
        let ctx = crate::harness::integration::IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: orkworks_root.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter_assets,
        };

        let status = shell.integration_install(&ctx).unwrap();
        assert_eq!(
            status.registration,
            crate::harness::integration::IntegrationRegistration::Unsupported
        );
        let status = shell.integration_uninstall(&ctx).unwrap();
        assert_eq!(
            status.registration,
            crate::harness::integration::IntegrationRegistration::Unsupported
        );
    }

    #[test]
    fn no_binding_status_reports_the_actual_harness_id_not_generic_shell() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        // A custom harness definition can't carry an `integration` binding
        // (validate() rejects it for DefinitionOrigin::Custom), so every
        // custom harness hits the `None` branch in integration_status/
        // install/uninstall — this pins that `generic_shell_status` reports
        // the querying harness's own id, not a hardcoded "generic-shell".
        let mut custom = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "generic-shell")
            .unwrap()
            .clone();
        custom.id = "my-custom-tool".into();
        custom.name = "My Custom Tool".into();
        custom.integration = None;
        let mut user = HarnessUserDocument::default();
        user.custom = vec![custom];
        let resolved = resolve_document(&builtins, &user).unwrap();
        let custom_harness = resolved.get("my-custom-tool").unwrap();

        let workspace = tempfile::tempdir().unwrap();
        let (_assets, _stable, reporter_assets) = test_reporter_assets();
        let orkworks_root = tempfile::tempdir().unwrap();
        let ctx = crate::harness::integration::IntegrationContext {
            workspace: workspace.path(),
            workspace_metadata: None,
            orkworks_root: orkworks_root.path(),
            enabled: true,
            detected_tool: None,
            reporter_assets: &reporter_assets,
        };

        let status = custom_harness.integration_status(&ctx).unwrap();
        assert_eq!(status.harness_id, "my-custom-tool");
    }

    #[test]
    fn invalid_override_keeps_the_builtin_and_reports_a_diagnostic() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut user = HarnessUserDocument::default();
        user.overrides.insert(
            "codex".into(),
            serde_json::from_str::<HarnessPatch>(r#"{"launch":{"kind":"platform-shell"}}"#)
                .unwrap(),
        );

        let resolved = resolve_document(&builtins, &user).unwrap();

        let super::super::definition::LaunchCapability::CommandTemplate { command, .. } =
            &resolved.get("codex").unwrap().definition.launch
        else {
            panic!("invalid override must retain codex built-in");
        };
        assert_eq!(command, "codex");
        assert_eq!(
            resolved.diagnostics()[0].code,
            "launch_kind_replace_required"
        );
    }

    #[test]
    fn custom_ids_cannot_collide_with_builtin_or_aliases() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let codex = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "codex")
            .unwrap();
        let mut user = HarnessUserDocument::default();
        let mut builtin_collision = codex.clone();
        builtin_collision.name = "Another Codex".into();
        let mut alias_collision = codex.clone();
        alias_collision.id = "gh-copilot".into();
        user.custom = vec![builtin_collision, alias_collision];

        let resolved = resolve_document(&builtins, &user).unwrap();

        assert_eq!(resolved.ids().filter(|id| *id == "codex").count(), 1);
        assert!(resolved
            .diagnostics()
            .iter()
            .all(|diagnostic| diagnostic.code == "custom_id_collision"));
    }

    #[test]
    fn profiled_custom_harness_derives_copilot_bindings_only_at_runtime() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let document = test_document_with_profile("copilot-local", CompatibilityProfile::Copilot);

        let resolved = resolve_document(&builtins, &document).unwrap();
        let local = resolved.get("copilot-local").unwrap();

        assert_eq!(
            local.compatibility.profile,
            Some(CompatibilityProfile::Copilot)
        );
        assert_eq!(
            local.definition.integration,
            Some(super::super::definition::IntegrationBinding::Copilot)
        );
        assert_eq!(
            local.definition.session_signals,
            Some(super::super::definition::SessionSignalBinding::Copilot)
        );
        assert_eq!(local.definition.id, "copilot-local");
        assert!(resolved
            .providers()
            .iter()
            .any(|provider| provider.id == "copilot-local"));

        let stored = serde_json::to_value(&document).unwrap();
        let custom = &stored["custom"][0];
        assert!(custom["integration"].is_null());
        assert!(custom["sessionSignals"].is_null());
    }

    #[test]
    fn custom_harness_without_profile_has_no_derived_bindings() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut document = HarnessUserDocument::default();
        document
            .custom
            .push(custom_copilot_definition(&builtins, "copilot-local"));

        let resolved = resolve_document(&builtins, &document).unwrap();
        let local = resolved.get("copilot-local").unwrap();

        assert_eq!(local.compatibility.profile, None);
        assert_eq!(local.definition.integration, None);
        assert_eq!(local.definition.session_signals, None);
    }

    #[test]
    fn active_harnesses_share_one_adapter_target_group_and_keep_consumer_identity() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let document = test_document_with_profile("copilot-local", CompatibilityProfile::Copilot);
        let resolved = resolve_document(&builtins, &document).unwrap();

        let groups = resolved
            .integration_groups(&["copilot-local".into(), "copilot".into()])
            .unwrap();

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].key.adapter_id, "copilot");
        assert_eq!(groups[0].key.target_id, "workspace");
        assert_eq!(groups[0].representative.definition.id, "copilot");
        assert_eq!(
            groups[0]
                .consumers
                .iter()
                .map(|consumer| consumer.harness_id.as_str())
                .collect::<Vec<_>>(),
            ["copilot-local", "copilot"]
        );
        assert_eq!(
            groups[0]
                .consumers
                .iter()
                .map(|consumer| consumer.harness_name.as_str())
                .collect::<Vec<_>>(),
            ["Copilot Local", "GitHub Copilot CLI"]
        );
    }

    #[test]
    fn missing_active_harness_ids_are_not_projected_into_integration_groups() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let resolved = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();

        let groups = resolved
            .integration_groups(&["copilot".into(), "deleted-custom".into()])
            .unwrap();

        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].consumers.len(), 1);
        assert_eq!(groups[0].consumers[0].harness_id, "copilot");
    }

    #[test]
    fn copied_profile_and_command_edits_do_not_change_profile_identity() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut document =
            test_document_with_profile("copilot-local", CompatibilityProfile::Copilot);
        let mut duplicate = custom_copilot_definition(&builtins, "copilot-local-copy");
        let LaunchCapability::CommandTemplate { command, .. } = &mut duplicate.launch else {
            panic!("Copilot must use a command template");
        };
        *command = "copilot-local-copy-bin".into();
        document.custom.push(duplicate);
        document
            .set_compatibility_profile("copilot-local-copy", CompatibilityProfile::Copilot)
            .unwrap();

        let resolved = resolve_document(&builtins, &document).unwrap();
        let duplicate = resolved.get("copilot-local-copy").unwrap();

        assert_eq!(
            duplicate.compatibility.profile,
            Some(CompatibilityProfile::Copilot)
        );
        assert_eq!(duplicate.launch_command(), "copilot-local-copy-bin");
        assert_eq!(
            duplicate.definition.integration,
            Some(super::super::definition::IntegrationBinding::Copilot)
        );
    }

    #[test]
    fn canonical_copilot_has_a_no_tool_argument_prompt_provider() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let copilot = registry
            .providers()
            .iter()
            .find(|provider| provider.id == "copilot")
            .expect("canonical Copilot Peon provider");

        assert_eq!(
            copilot.default_args,
            [
                "--available-tools=",
                "--allow-all-tools",
                "--no-custom-instructions",
                "-s",
                "-p"
            ]
        );
        assert_eq!(copilot.prompt_transport, PromptTransport::Argument);
        assert!(copilot.supports_model);
        assert_eq!(
            copilot.model_arg_template.as_deref(),
            Some("--model={model}")
        );
        assert_eq!(
            copilot.static_models().first().map(String::as_str),
            Some("auto")
        );
        assert!(copilot
            .static_models()
            .contains(&"claude-sonnet-4.6".into()));
        assert!(copilot.static_models().contains(&"gpt-5.3-codex".into()));
        assert!(copilot
            .static_models()
            .contains(&"mai-code-1-flash-picker".into()));
        assert!(!copilot.is_codex_app_server());
        assert!(!copilot.is_http_model_discovery());
        assert_eq!(
            copilot.model_discovery,
            registry.get("copilot").unwrap().definition.models,
            "provider projection must preserve the authoritative harness ModelCapability"
        );
    }

    #[test]
    fn codex_model_discovery_uses_the_resolved_launch_command() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut definition = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "codex")
            .expect("embedded Codex definition")
            .clone();
        let LaunchCapability::CommandTemplate { command, .. } = &mut definition.launch else {
            panic!("Codex must use a command template");
        };
        *command = "/custom/bin/codex".into();
        let harness = ResolvedHarness {
            compatibility: builtin_compatibility_metadata(&definition),
            definition,
            origin: DefinitionOrigin::Builtin,
            effective_capabilities: BTreeSet::new(),
        };

        let provider = provider_from_harness(&harness).expect("Codex Peon provider");

        assert!(provider.is_codex_app_server());
        assert_eq!(
            provider.codex_app_server_command(),
            Some("/custom/bin/codex")
        );
    }

    #[test]
    fn codex_model_discovery_uses_a_peon_command_override_for_platform_shells() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut definition = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "codex")
            .expect("embedded Codex definition")
            .clone();
        definition.launch = LaunchCapability::PlatformShell { login: true };
        definition
            .peon
            .as_mut()
            .expect("Codex Peon capability")
            .command_override = Some("/custom/bin/codex".into());
        let harness = ResolvedHarness {
            compatibility: builtin_compatibility_metadata(&definition),
            definition,
            origin: DefinitionOrigin::Builtin,
            effective_capabilities: BTreeSet::new(),
        };

        let provider = provider_from_harness(&harness).expect("Codex Peon provider");

        assert_eq!(provider.command, "/custom/bin/codex");
        assert!(provider.is_codex_app_server());
        assert_eq!(
            provider.codex_app_server_command(),
            Some("/custom/bin/codex")
        );
    }

    #[test]
    fn provider_projection_preserves_every_builtin_harness_model_capability() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();

        for provider in registry.providers() {
            let harness = registry
                .get(&provider.id)
                .expect("every projected provider must correspond to a resolved harness");
            assert!(!harness.definition.retired);
            assert_eq!(provider.model_discovery, harness.definition.models);
            assert_eq!(provider.label, harness.definition.name);
        }
        // Inference-only standalone providers like Ollama must not have an artificial harness.
        assert!(registry.get("ollama").is_none());
    }

    #[test]
    fn codex_launch_renders_and_drops_the_model_flag() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("codex").unwrap();

        let explicit = harness.build_launch("/repo", Some("gpt-6.1-sol"));
        assert_eq!(explicit.program, "codex");
        assert_eq!(explicit.args, ["--model", "gpt-6.1-sol"]);
        assert_eq!(explicit.cwd, "/repo");
        assert_eq!(
            harness.build_launch("/repo", None).args,
            Vec::<String>::new()
        );
    }

    #[test]
    fn copilot_launch_renders_and_drops_the_model_flag() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("copilot").unwrap();

        assert_eq!(
            harness
                .build_launch("/repo", Some("claude-sonnet-4.6"))
                .args,
            ["--model", "claude-sonnet-4.6"]
        );
        // Without a model the `--model` flag and its standalone placeholder
        // are both dropped, so Copilot follows its own settings.json default.
        assert_eq!(
            harness.build_launch("/repo", None).args,
            Vec::<String>::new()
        );
    }

    #[test]
    fn copilot_exact_resume_builds_resume_flag() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("copilot").unwrap();

        let resume = harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("647ad3f9-0f01-4014-ae31-4f32add8ad89"),
                None,
                None,
            )
            .unwrap();

        assert_eq!(resume.program, "copilot");
        assert_eq!(
            resume.args,
            ["--resume", "647ad3f9-0f01-4014-ae31-4f32add8ad89"]
        );
    }

    // Copilot's `--continue` was verified locally (two non-interactive `-p`
    // sessions in unrelated, non-git directories on different days) to
    // recover the single most recently touched session machine-wide,
    // ignoring cwd entirely — unlike Claude's cwd-scoped `--continue` or
    // Codex's former `resume --last` behavior. Neither `latestCwd` nor `latestRepo` models
    // that "ignores location" behavior, and mapping to either would risk
    // silently resuming an unrelated project's session, so Copilot
    // declares no latest-fallback strategy at all: resume is exact-only.
    #[test]
    fn copilot_has_no_latest_fallback_resume_strategy() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("copilot").unwrap();

        assert_eq!(
            harness.select_resume_strategy(&crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: None,
                latest_fallback: true,
                last_seen_at: None,
            }),
            crate::harness::ResumeStrategy::None,
        );
    }

    #[test]
    fn retired_aider_keeps_history_without_reactivating_saved_overrides() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut user = HarnessUserDocument::default();
        user.overrides.insert(
            "aider".into(),
            serde_json::from_str::<HarnessPatch>(
                r#"{"resume":{"exact":{"command":"legacy","args":["{harnessSessionId}"]}}}"#,
            )
            .unwrap(),
        );
        let registry = resolve_document(&builtins, &user).unwrap();
        let aider = registry.get("aider").unwrap();
        assert_eq!(aider.definition.name, "Aider");
        assert_eq!(aider.origin, DefinitionOrigin::Override);
        assert!(aider.definition.retired);
        assert!(aider.effective_capabilities.is_empty());
        assert!(aider.definition.integration.is_none());
        assert!(aider.definition.session_signals.is_none());
        assert!(aider.session_model_catalog().is_none());
        assert_eq!(aider.resume_flags(), (false, false, false));
        assert!(aider
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("legacy-id"),
                None,
                None,
            )
            .is_none());
        assert!(registry
            .integration_groups(&["aider".into()])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn retired_tools_are_not_executable_peon_providers() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();

        assert!(registry
            .providers()
            .iter()
            .all(|provider| !matches!(provider.id.as_str(), "gemini" | "aider")));
    }

    #[test]
    fn signal_capabilities_follow_the_conservative_contract_evidence() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let codex = &registry.get("codex").unwrap().effective_capabilities;
        assert!(codex.contains(&CapabilityName::NativeSessionId));
        assert!(codex.contains(&CapabilityName::Attention));
        assert!(!codex.contains(&CapabilityName::Lifecycle));
        let opencode = &registry.get("opencode").unwrap().effective_capabilities;
        assert!(opencode.contains(&CapabilityName::NativeSessionId));
        assert!(opencode.contains(&CapabilityName::Attention));
        assert!(!opencode.contains(&CapabilityName::Lifecycle));
        let claude = &registry.get("claude-code").unwrap().effective_capabilities;
        assert!(claude.contains(&CapabilityName::NativeSessionId));
        assert!(!claude.contains(&CapabilityName::Attention));
        assert!(!claude.contains(&CapabilityName::Lifecycle));
    }

    #[test]
    fn false_voice_flags_do_not_advertise_voice_support() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        assert!(builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "claude-code")
            .expect("Claude Code builtin")
            .voice
            .is_none());

        let mut definition = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "codex")
            .expect("Codex builtin")
            .clone();
        definition.voice = Some(super::super::definition::VoiceCapability {
            native_voice: false,
            requires_microphone_permission: false,
            orkworks_dictation: false,
            orkworks_voice_commands: false,
        });

        assert!(!capability_names(&definition).contains(&CapabilityName::Voice));
    }

    #[test]
    fn copilot_declares_native_voice_capability() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let copilot = registry.get("copilot").expect("Copilot builtin");
        let voice = copilot
            .definition
            .voice
            .as_ref()
            .expect("Copilot voice capability");

        assert!(voice.native_voice);
        assert!(voice.requires_microphone_permission);
        assert!(!voice.orkworks_dictation);
        assert!(!voice.orkworks_voice_commands);
        assert!(copilot
            .effective_capabilities
            .contains(&CapabilityName::Voice));
    }

    #[test]
    fn antigravity_individual_quota_is_session_only() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let patterns = registry.get("antigravity").unwrap().capacity_patterns();
        let banner =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let raw = format!("\x1b[31m{banner} Resets in 1h56m55s.\x1b[m");
        let mut state = crate::capacity_state::CapacityState::default();
        let observation = state.observe(patterns, &[], &raw);
        assert!(observation.at_usage_limit && observation.session_only_latch);
        state.apply_observation(&observation);
        assert!(state.observe(patterns, &[], "idle").session_only_latch);
        assert!(crate::peon::detect_usage_limit(patterns, &[banner.into()]));
        for echo in [
            format!("> {banner}"),
            format!("Example: {banner}"),
            format!("{banner} in the docs"),
            format!("'{banner}'"),
        ] {
            assert!(!crate::peon::detect_usage_limit_raw(patterns, &echo));
        }
    }

    #[test]
    fn opencode_free_message_banner_requires_a_status_row_and_preserves_the_literal_hint() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let patterns = registry.get("opencode").unwrap().capacity_patterns();
        for (row, expected_hint) in [
            (
                "│ You've used today's free messages. They reset at 21:00.",
                Some("They reset at 21:00"),
            ),
            ("You've used today's free messages.", None),
            (
                "You've used today's free messages. They reset at 25:99.",
                None,
            ),
            (
                "You've used today's free messages. They reset at 21.00.",
                None,
            ),
            ("You've used today's free messages. They reset at ?.", None),
        ] {
            let lines = vec![row.to_string()];
            assert!(crate::peon::detect_usage_limit(patterns, &lines), "{row}");
            assert!(crate::peon::detect_usage_limit_raw(patterns, row), "{row}");
            assert_eq!(
                crate::peon::detect_usage_limit_hint_raw(patterns, row).as_deref(),
                expected_hint,
                "{row}"
            );
        }
        for row in [
            r#""You've used today's free messages. They reset at 21:00.""#,
            "The CLI said You've used today's free messages.",
            "You've used today's free messages. This is a parser fixture.",
            "You've used today's free messages. They reset at 21:00. That was yesterday.",
            "HTTP 429. Reset at 21:00.",
        ] {
            assert!(!crate::peon::detect_usage_limit_raw(patterns, row), "{row}");
        }
    }

    #[test]
    fn opencode_go_weekly_banner_latches_capacity() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let patterns = registry.get("opencode").unwrap().capacity_patterns();
        let banner = "│ OpenCode Go weekly usage limit reached";
        let lines = vec![
            banner.to_string(),
            "│ Resets Nov 9, 1:00 AM. Switch to a free model with ctrl+x m to continue.".into(),
        ];
        assert!(crate::peon::detect_usage_limit(patterns, &lines));
        let raw = format!("\x1b[90m{banner}\x1b[0m\r\n{}", lines[1]);
        assert!(crate::peon::detect_usage_limit_raw(patterns, &raw));

        let mut state = crate::capacity_state::CapacityState::default();
        let observation = state.observe(patterns, &lines, &raw);
        assert!(observation.at_usage_limit);
        state.apply_observation(&observation);
        assert!(state.at_usage_limit_latched);
    }

    #[test]
    fn opencode_go_weekly_mentions_do_not_latch_capacity() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let patterns = registry.get("opencode").unwrap().capacity_patterns();
        for text in [
            "The error says OpenCode Go weekly usage limit reached",
            "\"OpenCode Go weekly usage limit reached\"",
            "OpenCode Go weekly usage limit reached is the message to detect",
            "42: OpenCode Go weekly usage limit reached",
        ] {
            assert!(
                !crate::peon::detect_usage_limit(patterns, &[text.to_string()]),
                "{text}"
            );
            assert!(
                !crate::peon::detect_usage_limit_raw(patterns, text),
                "{text}"
            );
        }
    }

    #[test]
    fn opencode_launch_and_resume_keep_reporting_in_a_private_server() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("opencode").unwrap();

        let launch = harness.build_launch("/repo", Some("qwen3"));
        let resume = harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("ses_1"),
                None,
                None,
            )
            .unwrap();

        assert_eq!(launch.program, "opencode");
        assert_eq!(launch.args, ["--standalone", "--model", "ollama/qwen3"]);
        assert_eq!(resume.program, "opencode");
        assert_eq!(resume.args, ["--standalone", "--session", "ses_1"]);
        assert_eq!(launch.cwd, "/repo");
        assert_eq!(resume.cwd, "/repo");
        for strategy in [
            crate::harness::ResumeStrategy::LatestCwd,
            crate::harness::ResumeStrategy::LatestRepo,
        ] {
            let fallback = harness
                .build_resume(strategy, "/repo/subdir", None, Some("/repo"), None)
                .unwrap();
            assert_eq!(fallback.args, ["--standalone", "--continue"]);
        }
        assert!(harness
            .effective_capabilities
            .contains(&CapabilityName::Attention));
        assert!(!harness.initial_work_hook_active());
        assert!(!registry.get("codex").unwrap().initial_work_hook_active());
    }

    #[test]
    fn codex_exact_resume_builds_resume_subcommand() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("codex").unwrap();

        let resume = harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("ses_1"),
                None,
                None,
            )
            .unwrap();

        assert_eq!(resume.program, "codex");
        assert_eq!(resume.args, ["resume", "ses_1"]);
    }

    #[test]
    fn codex_resume_has_no_latest_fallback_without_an_exact_session_id() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("codex").unwrap();

        assert!(harness
            .definition
            .resume
            .as_ref()
            .unwrap()
            .latest_repo
            .is_none());
        assert_eq!(
            harness.select_resume_strategy(&crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::None,
                harness_session_id: None,
                latest_fallback: true,
                last_seen_at: None,
            }),
            crate::harness::ResumeStrategy::None,
        );
    }

    #[test]
    fn codex_resume_never_selects_custom_latest_fallback_for_a_captured_id() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let mut harness = registry.get("codex").unwrap().clone();
        let resume = harness.definition.resume.as_mut().unwrap();
        resume.exact = None;
        resume.latest_repo = Some(crate::harness::CommandTemplate {
            command: "codex".into(),
            args: vec!["resume".into(), "--last".into()],
        });
        let memory = crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: Some("saved-thread".into()),
            latest_fallback: true,
            last_seen_at: None,
        };

        assert_eq!(
            harness.select_resume_strategy(&memory),
            crate::harness::ResumeStrategy::None,
        );
        assert_eq!(harness.resume_flags(), (false, false, false));
        assert!(harness
            .build_resume(
                crate::harness::ResumeStrategy::LatestRepo,
                "/repo",
                Some("saved-thread"),
                None,
                None,
            )
            .is_none());

        harness.definition.resume.as_mut().unwrap().exact = Some(crate::harness::CommandTemplate {
            command: "sh".into(),
            args: vec![
                "-c".into(),
                "codex resume --last # {harnessSessionId}".into(),
            ],
        });
        assert!(harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("saved-thread"),
                None,
                None,
            )
            .is_none());

        harness.definition.resume.as_mut().unwrap().exact = Some(crate::harness::CommandTemplate {
            command: "codex".into(),
            args: vec![
                "resume".into(),
                "{harnessSessionId}".into(),
                "--last=true".into(),
            ],
        });
        assert_eq!(
            harness.select_resume_strategy(&memory),
            crate::harness::ResumeStrategy::None,
        );
        assert_eq!(harness.resume_flags(), (false, false, false));
        assert!(harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("saved-thread"),
                None,
                None,
            )
            .is_none());
    }

    #[test]
    fn antigravity_launch_and_resume_use_documented_commands() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let harness = registry.get("antigravity").unwrap();

        let launch = harness.build_launch("/repo", Some("ignored-model"));
        let exact = harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("conversation-1"),
                None,
                None,
            )
            .unwrap();
        let latest = harness
            .build_resume(
                crate::harness::ResumeStrategy::LatestCwd,
                "/repo",
                None,
                None,
                None,
            )
            .unwrap();

        assert_eq!(launch.program, "agy");
        assert_eq!(launch.args, ["--model", "ignored-model"]);
        assert!(harness.build_launch("/repo", None).args.is_empty());
        assert!(matches!(
            &harness.definition.models,
            Some(ModelCapability::Static { models }) if !models.is_empty()
        ));
        assert!(harness
            .session_model_catalog()
            .is_some_and(|m| !m.is_empty()));
        assert!(registry
            .get("gemini")
            .unwrap()
            .session_model_catalog()
            .is_none());
        assert_eq!(exact.program, "agy");
        assert_eq!(exact.args, ["--conversation=conversation-1"]);
        assert_eq!(latest.program, "agy");
        assert_eq!(latest.args, ["--continue"]);
        assert_eq!(
            harness.select_resume_strategy(&crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: Some("conversation-1".into()),
                latest_fallback: true,
                last_seen_at: None,
            }),
            crate::harness::ResumeStrategy::Exact,
        );
        assert_eq!(
            harness.select_resume_strategy(&crate::harness::ResumeMemory {
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                harness_session_id: None,
                latest_fallback: true,
                last_seen_at: None,
            }),
            crate::harness::ResumeStrategy::LatestCwd,
        );
    }

    #[test]
    fn builtin_launch_without_model_drops_model_flag_and_capacity_is_declarative() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let opencode = registry.get("opencode").unwrap();
        let claude = registry.get("claude-code").unwrap();

        assert_eq!(opencode.build_launch("/repo", None).args, ["--standalone"]);
        assert_eq!(
            claude.capacity_patterns(),
            ["you've hit your session limit"]
        );
    }

    #[test]
    fn combined_model_placeholder_is_omitted_without_dropping_the_prior_argument() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut definition = builtins
            .builtins
            .iter()
            .find(|definition| definition.id == "codex")
            .unwrap()
            .clone();
        definition.launch = LaunchCapability::CommandTemplate {
            command: "tool".into(),
            args: vec!["--keep".into(), "--model={model}".into()],
            model_prefix: None,
        };
        let harness = ResolvedHarness {
            compatibility: builtin_compatibility_metadata(&definition),
            definition,
            origin: DefinitionOrigin::Builtin,
            effective_capabilities: BTreeSet::new(),
        };

        assert_eq!(harness.build_launch("/repo", None).args, ["--keep"]);
        assert_eq!(
            harness.build_launch("/repo", Some("gpt-5")).args,
            ["--keep", "--model=gpt-5"]
        );
    }
    #[test]
    fn fallback_command_templates_cannot_receive_the_previous_native_id() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let registry = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let mut harness = registry.get("claude-code").unwrap().clone();
        harness
            .definition
            .resume
            .as_mut()
            .unwrap()
            .latest_cwd
            .as_mut()
            .unwrap()
            .args
            .push("{harnessSessionId}".into());
        let fallback = harness
            .build_resume(
                crate::harness::ResumeStrategy::LatestCwd,
                "/repo",
                Some("previous-native-id"),
                None,
                None,
            )
            .unwrap();
        assert_eq!(fallback.args, ["--continue", ""]);
        let exact = harness
            .build_resume(
                crate::harness::ResumeStrategy::Exact,
                "/repo",
                Some("previous-native-id"),
                None,
                None,
            )
            .unwrap();
        assert_eq!(exact.args, ["--resume", "previous-native-id"]);
    }
}
