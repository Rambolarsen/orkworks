use super::knowledge::{self, KnowledgeIdentity, VerifiedKnowledge};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod inference;
pub(crate) use inference::NativePrivacyRouteExpectation;
#[cfg(test)]
mod knowledge_tests;

// Runtime instances are intentionally cheap views over durable state. This
// process-wide lock serializes the read-modify-write reservation path even
// when independent HTTP handlers construct separate views.
pub(super) static PERSISTENCE_LOCK: Mutex<()> = Mutex::new(());

/// Proof of the existing process/file locking order. Never construct outside `acquire`.
pub(super) struct PersistenceGuard<'a> {
    root: &'a Path,
    // Release the file lease before permitting another in-process acquisition.
    _file: std::fs::File,
    _process: std::sync::MutexGuard<'static, ()>,
}

impl<'a> PersistenceGuard<'a> {
    pub(super) fn acquire(root: &'a Path) -> Result<Self, String> {
        let process = PERSISTENCE_LOCK
            .lock()
            .map_err(|_| "taskmaster persistence lock unavailable")?;
        let file = persistence_file_lock(root)?;
        Ok(Self {
            root,
            _file: file,
            _process: process,
        })
    }
    pub(super) fn protects(&self, root: &Path) -> bool {
        self.root == root
    }
}

#[cfg(test)]
const MAX_PAGES: usize = 256;
#[cfg(test)]
const MAX_PAGE_BYTES: usize = 64 * 1024;
#[cfg(test)]
const MAX_BUNDLE_BYTES: usize = 2 * 1024 * 1024;
const MAX_EXCLUDED_PATHS: usize = 64;
#[cfg(test)]
const MAX_PATH_BYTES: usize = 512;
const MAX_DAILY_EVALUATIONS: u32 = 64;
const MAX_INTERVAL_MINUTES: u32 = 24 * 60;

const BRAIN_KNOWLEDGE_UNAVAILABLE: &str = "Brain analysis is unavailable until verified reference knowledge meets the privacy requirements. Observation recommendations remain available.";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ContextLevel {
    SessionObservations,
    WorkflowContext,
    SourceCode,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskmasterSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ollama_base_url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkspaceOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "SelectionOverride::is_unchanged")]
    pub selection: SelectionOverride,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_level: Option<ContextLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excluded_paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_interval_minutes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SelectionOverride {
    Unchanged,
    Clear,
    Set(TaskmasterSelection),
}

impl Default for SelectionOverride {
    fn default() -> Self {
        Self::Unchanged
    }
}
impl SelectionOverride {
    fn is_unchanged(value: &Self) -> bool {
        matches!(value, Self::Unchanged)
    }
}
impl Serialize for SelectionOverride {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Unchanged | Self::Clear => serializer.serialize_none(),
            Self::Set(value) => value.serialize(serializer),
        }
    }
}
impl<'de> Deserialize<'de> for SelectionOverride {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(
            match Option::<TaskmasterSelection>::deserialize(deserializer)? {
                Some(value) => Self::Set(value),
                None => Self::Clear,
            },
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskmasterSettings {
    pub enabled: bool,
    #[serde(default)]
    pub background_brain_analysis: bool,
    pub selection: Option<TaskmasterSelection>,
    pub context_level: ContextLevel,
    pub excluded_paths: Vec<String>,
    pub daily_evaluation_limit: u32,
    pub min_interval_minutes: u32,
    pub automatic_knowledge_updates: bool,
    pub workspace_overrides: BTreeMap<String, WorkspaceOverride>,
}

impl Default for TaskmasterSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            background_brain_analysis: false,
            selection: None,
            context_level: ContextLevel::WorkflowContext,
            excluded_paths: Vec::new(),
            daily_evaluation_limit: 8,
            min_interval_minutes: 60,
            automatic_knowledge_updates: true,
            workspace_overrides: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnowledgePage {
    pub id: String,
    pub title: String,
    #[serde(rename = "type")]
    pub page_type: String,
    pub status: String,
    pub content: String,
    pub sha256: String,
    pub related_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnowledgeBundle {
    pub format_version: u8,
    pub version: String,
    pub sequence: u64,
    pub published_at: String,
    pub pages: Vec<KnowledgePage>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TaskmasterStatus {
    pub workspace_path: Option<String>,
    pub settings: TaskmasterSettings,
    pub effective_settings: TaskmasterSettings,
    pub remaining_evaluations: u32,
    pub analysis_status: String,
    pub knowledge_version: Option<String>,
    pub last_evaluated_at: Option<String>,
    #[serde(skip_serializing)]
    #[allow(dead_code)]
    pub last_error: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct EvaluationLedger {
    day: String,
    reservations: u32,
    #[serde(default)]
    workspace_last_evaluated: BTreeMap<String, String>,
    // Older versions cached reservations, not accepted results. Ignore those keys.
    #[serde(default, rename = "acceptedWorkspaceCacheKeys")]
    workspace_cache_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "omit_legacy_error")]
    last_error: Option<String>,
    #[serde(default)]
    generation: u64,
}

struct RuntimeData {
    settings: TaskmasterSettings,
    settings_durable: bool,
    knowledge: Option<KnowledgeBundle>,
    verified_knowledge: Option<VerifiedKnowledge>,
    trusted_key_sha256: Option<String>,
    #[cfg(test)]
    test_key: Option<String>,
    ledger: EvaluationLedger,
    ledger_readable: bool,
}

#[derive(Clone)]
pub(crate) struct EvaluationSnapshot {
    pub settings: TaskmasterSettings,
    pub knowledge_identity: Option<KnowledgeIdentity>,
    pub generation: u64,
    pub custom_inference: Option<inference::CapturedInference>,
    pub native_revision: Option<super::provider_catalog::NativeRevision>,
}

pub(crate) struct TaskmasterRuntime {
    root: PathBuf,
    data: Mutex<RuntimeData>,
}

impl TaskmasterRuntime {
    pub(crate) fn open(root: PathBuf) -> Self {
        Self::open_inner(
            root,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    pub(crate) fn open_with_test_key(root: PathBuf, key: &str) -> Self {
        Self::open_inner(root, Some(key.to_owned()))
    }

    #[cfg(test)]
    pub(crate) fn open_fixture(root: PathBuf) -> Self {
        Self::open_with_test_key(root, knowledge::test_support::TEST_PUBLIC_KEY)
    }

    fn open_inner(root: PathBuf, #[cfg(test)] test_key: Option<String>) -> Self {
        let _persistence = PERSISTENCE_LOCK
            .lock()
            .expect("taskmaster persistence lock poisoned");
        let file_lock = persistence_file_lock(&root);
        let settings_file = read_json(root.join("settings.json"));
        let settings_durable = file_lock.is_ok() && settings_file.is_some();
        let settings = settings_file.unwrap_or_default();
        let trusted_key_sha256 = knowledge::trusted_key_sha256().ok();
        #[cfg(test)]
        let trusted_key_sha256 = test_key.as_deref().map_or(trusted_key_sha256, |key| {
            knowledge::test_key_sha256(key).ok()
        });
        let ledger = read_json(root.join("evaluations.json"));
        let ledger_readable =
            file_lock.is_ok() && (ledger.is_some() || !root.join("evaluations.json").exists());
        let mut data = RuntimeData {
            settings,
            settings_durable,
            knowledge: None,
            verified_knowledge: None,
            trusted_key_sha256,
            #[cfg(test)]
            test_key,
            ledger: ledger.unwrap_or_default(),
            ledger_readable,
        };
        reload_knowledge(&root, &mut data);
        Self {
            root,
            data: Mutex::new(data),
        }
    }

    /// Re-read the bounded durable proof; memory alone never authorizes analysis.
    pub(crate) fn brain_knowledge_availability(&self) -> Result<(), &'static str> {
        let reason = BRAIN_KNOWLEDGE_UNAVAILABLE;
        let _guard = PersistenceGuard::acquire(&self.root).map_err(|_| reason)?;
        let mut data = self.data.lock().map_err(|_| reason)?;
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable || data.verified_knowledge.is_none() {
            return Err(reason);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn knowledge_path(&self) -> PathBuf {
        proof_path(&self.root, &self.data.lock().unwrap()).unwrap()
    }

    pub(crate) fn root_path(&self) -> &Path {
        &self.root
    }

    /// Global opt-in flag for automatic background Brain analysis (#3045).
    pub(crate) fn is_background_brain_analysis_enabled(&self) -> bool {
        let Ok(_guard) = PersistenceGuard::acquire(&self.root) else {
            return false;
        };
        let Ok(mut data) = self.data.lock() else {
            return false;
        };
        reload_durable(&self.root, &mut data);
        data.settings.background_brain_analysis
    }

    /// Re-read the verified signed Brain knowledge bundle from durable storage.
    pub(crate) fn verified_brain_knowledge(&self) -> Result<VerifiedKnowledge, String> {
        let _guard = PersistenceGuard::acquire(&self.root)?;
        let mut data = self
            .data
            .lock()
            .map_err(|_| "taskmaster runtime lock unavailable")?;
        reload_durable(&self.root, &mut data);
        data.verified_knowledge
            .clone()
            .ok_or_else(|| "Verified Brain knowledge bundle is unavailable".into())
    }

    pub(crate) fn status(&self, workspace: Option<&Path>) -> TaskmasterStatus {
        let data = self.data.lock().expect("taskmaster runtime lock poisoned");
        let workspace = workspace.and_then(canonical_workspace_key);
        let effective = workspace.as_deref().map_or_else(
            || data.settings.clone(),
            |key| effective_settings(&data.settings, key),
        );
        let today = utc_day();
        let used = (data.ledger.day == today)
            .then_some(data.ledger.reservations)
            .unwrap_or(0);
        let last_evaluated_at = workspace
            .as_deref()
            .and_then(|key| data.ledger.workspace_last_evaluated.get(key).cloned());
        TaskmasterStatus {
            workspace_path: workspace,
            remaining_evaluations: data
                .ledger_readable
                .then_some(effective.daily_evaluation_limit.saturating_sub(used))
                .unwrap_or(0),
            analysis_status: if data.ledger_readable {
                analysis_status(&effective)
            } else {
                "ledger_unavailable".into()
            },
            knowledge_version: data.knowledge.as_ref().map(|bundle| bundle.version.clone()),
            last_error: data.ledger.last_error.clone(),
            settings: data.settings.clone(),
            effective_settings: effective,
            last_evaluated_at,
        }
    }

    #[cfg(test)]
    pub(crate) fn replace_settings(&self, settings: TaskmasterSettings) -> Result<(), String> {
        self.replace_settings_with_reconcile(settings, |_, _| Ok(()))
    }

    #[cfg(test)]
    pub(crate) fn replace_settings_with_reconcile(
        &self,
        settings: TaskmasterSettings,
        reconcile: impl FnOnce(&TaskmasterSettings, &TaskmasterSettings) -> Result<(), String>,
    ) -> Result<(), String> {
        self.replace_settings_with_durable_reconcile(settings, |previous, next| {
            let fallback = TaskmasterSettings::default();
            reconcile(previous.unwrap_or(&fallback), next).map_err(SettingsReplaceError::Validation)
        })
        .map_err(SettingsReplaceError::into_message)
    }

    pub(crate) fn replace_settings_with_durable_reconcile(
        &self,
        settings: TaskmasterSettings,
        reconcile: impl FnOnce(
            Option<&TaskmasterSettings>,
            &TaskmasterSettings,
        ) -> Result<(), SettingsReplaceError>,
    ) -> Result<(), SettingsReplaceError> {
        let _guard =
            PersistenceGuard::acquire(&self.root).map_err(SettingsReplaceError::Unavailable)?;
        validate_settings(&settings).map_err(SettingsReplaceError::Validation)?;
        let mut data = self.data.lock().map_err(|_| {
            SettingsReplaceError::Unavailable("taskmaster runtime lock unavailable".into())
        })?;
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable {
            return Err(SettingsReplaceError::Unavailable(
                "Taskmaster evaluation ledger is unreadable".into(),
            ));
        }
        reconcile(data.settings_durable.then_some(&data.settings), &settings)?;
        data.ledger.generation = data.ledger.generation.saturating_add(1);
        data.ledger.workspace_cache_keys.clear();
        write_json(&self.root.join("evaluations.json"), &data.ledger)
            .map_err(SettingsReplaceError::Unavailable)?;
        write_json(&self.root.join("settings.json"), &settings)
            .map_err(SettingsReplaceError::Unavailable)?;
        data.settings = settings;
        data.settings_durable = true;
        Ok(())
    }

    pub(crate) fn activate_knowledge(&self, bytes: &[u8]) -> Result<(), String> {
        let _guard = PersistenceGuard::acquire(&self.root)?;
        let mut data = self
            .data
            .lock()
            .map_err(|_| "taskmaster runtime lock unavailable")?;
        // Verify raw bytes, preserving duplicate-field and lexical validation.
        let verified = verify_knowledge(&data, bytes)?;
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable {
            return Err("Taskmaster evaluation ledger is unreadable".into());
        }
        if let Some(current) = &data.verified_knowledge {
            if verified.identity() == current.identity() {
                return Ok(());
            }
            if verified.identity().sequence < current.identity().sequence {
                // Stable recoverable error consumed by Electron synchronization before its feed check.
                return Err("knowledge bundle sequence is older than the active bundle".into());
            }
            if verified.identity().sequence == current.identity().sequence {
                return Err("knowledge bundle sequence equivocation at the active sequence".into());
            }
        }
        data.ledger.generation = data
            .ledger
            .generation
            .checked_add(1)
            .ok_or("Taskmaster generation exhausted")?;
        data.ledger.workspace_cache_keys.clear();
        // Invalidate old work first. A crash here may discard work, never accept stale work.
        write_json(&self.root.join("evaluations.json"), &data.ledger)?;
        let path = proof_path(&self.root, &data).ok_or("trusted knowledge key unavailable")?;
        write_proof(&path, verified.activation_bytes())?;
        reload_knowledge(&self.root, &mut data);
        if data
            .verified_knowledge
            .as_ref()
            .map(VerifiedKnowledge::identity)
            != Some(verified.identity())
        {
            return Err("knowledge activation could not be confirmed".into());
        }
        Ok(())
    }

    pub(crate) fn evaluation_snapshot(&self, workspace: &Path) -> Option<EvaluationSnapshot> {
        self.evaluation_snapshot_with_disabled(workspace, false)
    }

    pub(crate) fn manual_evaluation_snapshot(
        &self,
        workspace: &Path,
    ) -> Option<EvaluationSnapshot> {
        self.evaluation_snapshot_with_disabled(workspace, true)
    }

    /// Durable snapshot for CLI Brain analysis (`codex` / `claude-code`), which
    /// uses global `settings.selection` and `settings.background_brain_analysis`
    /// rather than legacy `enabled` / workspace override settings.
    pub(crate) fn brain_analysis_privacy_snapshot(
        &self,
        workspace: &Path,
        allow_background_disabled: bool,
    ) -> Option<EvaluationSnapshot> {
        let _workspace = canonical_workspace_key(workspace)?;
        let _guard = PersistenceGuard::acquire(&self.root).ok()?;
        let mut data = self.data.lock().expect("taskmaster runtime lock poisoned");
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable || !data.settings_durable {
            return None;
        }
        let mut settings = data.settings.clone();
        settings.workspace_overrides.clear();
        ((allow_background_disabled || settings.background_brain_analysis)
            && settings.selection.is_some())
        .then(|| EvaluationSnapshot {
            settings,
            knowledge_identity: data
                .verified_knowledge
                .as_ref()
                .map(|proof| proof.identity().clone()),
            generation: data.ledger.generation,
            custom_inference: None,
            native_revision: None,
        })
    }

    fn evaluation_snapshot_with_disabled(
        &self,
        workspace: &Path,
        allow_disabled: bool,
    ) -> Option<EvaluationSnapshot> {
        let workspace = canonical_workspace_key(workspace)?;
        let _guard = PersistenceGuard::acquire(&self.root).ok()?;
        let mut data = self.data.lock().expect("taskmaster runtime lock poisoned");
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable || !data.settings_durable {
            return None;
        }
        let settings = effective_settings(&data.settings, &workspace);
        ((allow_disabled || settings.enabled) && settings.selection.is_some()).then(|| {
            EvaluationSnapshot {
                settings,
                knowledge_identity: data
                    .verified_knowledge
                    .as_ref()
                    .map(|proof| proof.identity().clone()),
                generation: data.ledger.generation,
                custom_inference: None,
                native_revision: None,
            }
        })
    }
}

#[cfg(not(test))]
pub(crate) fn taskmaster_global_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".orkworks").join("taskmaster"))
}

#[cfg(test)]
pub(crate) fn validate_bundle(bundle: &KnowledgeBundle) -> Result<(), String> {
    if bundle.format_version != 1
        || bundle.version.trim().is_empty()
        || bundle
            .published_at
            .parse::<chrono::DateTime<chrono::FixedOffset>>()
            .is_err()
    {
        return Err("knowledge bundle format is invalid".into());
    }
    if bundle.pages.len() > MAX_PAGES {
        return Err("knowledge bundle has too many pages".into());
    }
    let mut total = 0usize;
    let mut ids = std::collections::HashSet::new();
    for page in &bundle.pages {
        if !valid_relative_markdown_path(&page.id)
            || page.title.trim().is_empty()
            || page.content.len() > MAX_PAGE_BYTES
            || page.related_ids.len() > MAX_PAGES
            || !ids.insert(&page.id)
        {
            return Err("knowledge page is out of bounds".into());
        }
        total = total.saturating_add(page.content.len());
        if total > MAX_BUNDLE_BYTES {
            return Err("knowledge bundle is too large".into());
        }
        let digest = hex::encode(Sha256::digest(page.content.as_bytes()));
        if digest != page.sha256 {
            return Err("knowledge page digest does not match content".into());
        }
    }
    if bundle.pages.iter().any(|page| {
        page.related_ids
            .iter()
            .any(|related| !ids.contains(related))
    }) {
        return Err("knowledge page references an excluded page".into());
    }
    Ok(())
}

fn validate_settings(settings: &TaskmasterSettings) -> Result<(), String> {
    if settings.daily_evaluation_limit == 0
        || settings.daily_evaluation_limit > MAX_DAILY_EVALUATIONS
        || settings.min_interval_minutes == 0
        || settings.min_interval_minutes > MAX_INTERVAL_MINUTES
        || settings.excluded_paths.len() > MAX_EXCLUDED_PATHS
    {
        return Err("Taskmaster settings are out of bounds".into());
    }
    for (workspace, override_) in &settings.workspace_overrides {
        if canonical_workspace_key(Path::new(workspace)).as_deref() != Some(workspace.as_str())
            || override_
                .excluded_paths
                .as_ref()
                .is_some_and(|paths| paths.len() > MAX_EXCLUDED_PATHS)
            || override_
                .min_interval_minutes
                .is_some_and(|minutes| minutes == 0 || minutes > MAX_INTERVAL_MINUTES)
        {
            return Err("Taskmaster workspace override is invalid".into());
        }
    }
    if let Some(selection) = &settings.selection {
        validate_selection(selection)?
    }
    for override_ in settings.workspace_overrides.values() {
        if let SelectionOverride::Set(selection) = &override_.selection {
            validate_selection(selection)?;
        }
    }
    Ok(())
}

fn validate_selection(selection: &TaskmasterSelection) -> Result<(), String> {
    if selection.provider.trim().is_empty()
        || !crate::harness::inference::valid_selection_value(&selection.model)
        || selection
            .reasoning_effort
            .as_deref()
            .is_some_and(|effort| !crate::harness::inference::valid_selection_value(effort))
    {
        return Err("Taskmaster selection requires a provider and nonempty model/effort values of at most 256 bytes without control characters".into());
    }
    if selection.provider == "ollama" {
        let url = selection
            .ollama_base_url
            .as_deref()
            .unwrap_or("http://127.0.0.1:11434");
        crate::providers::normalize_ollama_base_url(url)?;
    }
    Ok(())
}

#[cfg(test)]
mod selection_tests {
    use super::*;

    #[test]
    fn settings_status_exposes_the_canonical_workspace_override_key() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().join("runtime"));
        let path = directory.path().join(".");
        let value = serde_json::to_value(runtime.status(Some(&path))).unwrap();
        assert_eq!(
            value["workspacePath"],
            path.canonicalize().unwrap().display().to_string()
        );
        assert!(serde_json::to_value(runtime.status(None)).unwrap()["workspacePath"].is_null());
        let mut settings = TaskmasterSettings::default();
        settings.enabled = true;
        settings.workspace_overrides.insert(
            value["workspacePath"].as_str().unwrap().into(),
            serde_json::from_value(serde_json::json!({"enabled": false})).unwrap(),
        );
        runtime.replace_settings(settings).unwrap();
        assert!(runtime.status(None).effective_settings.enabled);
        assert!(!runtime.status(Some(&path)).effective_settings.enabled);
    }

    #[test]
    fn stored_custom_overrides_keep_opaque_model_ids() {
        for provider in ["codex", "claude-code"] {
            let directory = tempfile::tempdir().unwrap();
            let runtime = TaskmasterRuntime::open(directory.path().into());
            for model in ["model ", "vendor/模型", "model;other"] {
                let mut settings = TaskmasterSettings::default();
                settings.selection = Some(TaskmasterSelection {
                    provider: provider.into(),
                    model: model.into(),
                    reasoning_effort: None,
                    ollama_base_url: None,
                });
                assert!(
                    runtime.replace_settings(settings).is_ok(),
                    "rejected opaque {provider}: {model}"
                );
                assert_eq!(
                    runtime.status(None).settings.selection.unwrap().model,
                    model
                );
            }
        }
    }

    #[test]
    fn selection_rejects_unbounded_or_control_values_without_rewriting_opaque_models() {
        let mut selection = TaskmasterSelection {
            provider: "custom".into(),
            model: " vendor/opaque model ".into(),
            reasoning_effort: None,
            ollama_base_url: None,
        };
        assert!(validate_selection(&selection).is_ok());
        assert_eq!(selection.model, " vendor/opaque model ");
        for model in [
            String::new(),
            "x".repeat(257),
            "é".repeat(129),
            "model\nother".into(),
            "model\u{7f}".into(),
        ] {
            selection.model = model;
            assert!(
                validate_selection(&selection).is_err(),
                "invalid model accepted"
            );
        }
        selection.model = "é".repeat(128);
        assert!(validate_selection(&selection).is_ok());
        for effort in [String::new(), "x".repeat(257), "high\n".into()] {
            selection.reasoning_effort = Some(effort);
            assert!(
                validate_selection(&selection).is_err(),
                "invalid effort accepted"
            );
        }
    }
}

pub(crate) enum SettingsReplaceError {
    Validation(String),
    Unavailable(String),
}

#[cfg(test)]
impl SettingsReplaceError {
    fn into_message(self) -> String {
        match self {
            Self::Validation(error) | Self::Unavailable(error) => error,
        }
    }
}

pub(crate) fn effective_settings(base: &TaskmasterSettings, workspace: &str) -> TaskmasterSettings {
    let mut effective = base.clone();
    if let Some(override_) = base.workspace_overrides.get(workspace) {
        if let Some(enabled) = override_.enabled {
            effective.enabled = enabled;
        }
        match &override_.selection {
            SelectionOverride::Unchanged => {}
            SelectionOverride::Clear => effective.selection = None,
            SelectionOverride::Set(selection) => effective.selection = Some(selection.clone()),
        }
        if let Some(level) = override_.context_level {
            effective.context_level = level;
        }
        if let Some(paths) = &override_.excluded_paths {
            effective.excluded_paths = paths.clone();
        }
        if let Some(minutes) = override_.min_interval_minutes {
            effective.min_interval_minutes = minutes;
        }
    }
    effective.workspace_overrides.clear();
    effective
}

fn analysis_status(settings: &TaskmasterSettings) -> String {
    if !settings.enabled {
        "disabled".into()
    } else if settings.selection.is_none() {
        "unconfigured".into()
    } else {
        "ready".into()
    }
}

fn canonical_workspace_key(path: &Path) -> Option<String> {
    fs::canonicalize(path)
        .ok()
        .map(|path| path.display().to_string())
}
fn utc_day() -> String {
    chrono::Utc::now().format("%F").to_string()
}
fn omit_legacy_error(_: &Option<String>) -> bool {
    true
}
#[cfg(test)]
fn valid_relative_markdown_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && path.ends_with(".md")
        && !Path::new(path).is_absolute()
        && !path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
}
fn read_json<T: for<'a> Deserialize<'a>>(path: PathBuf) -> Option<T> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}
fn reload_durable(root: &Path, data: &mut RuntimeData) {
    let settings = read_json(root.join("settings.json"));
    data.settings_durable = settings.is_some();
    if let Some(settings) = settings {
        data.settings = settings;
    }
    let ledger = read_json(root.join("evaluations.json"));
    data.ledger_readable = ledger.is_some() || !root.join("evaluations.json").exists();
    if let Some(ledger) = ledger {
        data.ledger = ledger;
    }
    reload_knowledge(root, data);
}
fn proof_path(root: &Path, data: &RuntimeData) -> Option<PathBuf> {
    Some(
        root.join("knowledge")
            .join(data.trusted_key_sha256.as_ref()?)
            .join("activation.json"),
    )
}

fn verify_knowledge(data: &RuntimeData, bytes: &[u8]) -> Result<VerifiedKnowledge, String> {
    #[cfg(test)]
    if let Some(key) = &data.test_key {
        return knowledge::verify_activation_with_key(bytes, key);
    }
    let _ = data;
    knowledge::verify_activation(bytes)
}

fn reload_knowledge(root: &Path, data: &mut RuntimeData) {
    use std::io::Read;
    // Bound allocation as well as parsing, including files enlarged after metadata inspection.
    data.verified_knowledge = proof_path(root, data).and_then(|path| {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take((knowledge::MAX_ACTIVATION_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        verify_knowledge(data, &bytes).ok()
    });
    data.knowledge = data.verified_knowledge.as_ref().and_then(|proof| {
        // Prompt DTO is a projection; the full signed hierarchy/provenance stays in the proof.
        serde_json::from_slice::<KnowledgeBundle>(&serde_json::to_vec(proof.bundle()).ok()?).ok()
    });
}

fn proof_matches(data: &RuntimeData, identity: Option<&KnowledgeIdentity>) -> bool {
    identity.is_some()
        && data
            .verified_knowledge
            .as_ref()
            .map(VerifiedKnowledge::identity)
            == identity
}

fn write_proof(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("knowledge path has no parent")?;
    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    temporary
        .write_all(bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    let temporary = temporary.into_temp_path();
    crate::harness::integration::atomic_replace(&temporary, path, path.exists())
        .map_err(|error| error.to_string())
}

pub(super) fn persistence_file_lock(root: &Path) -> Result<std::fs::File, String> {
    fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(root.join(".evaluation.lock"))
        .map_err(|error| error.to_string())?;
    fs2::FileExt::lock_exclusive(&file).map_err(|error| error.to_string())?;
    Ok(file)
}
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    write_proof(
        path,
        &serde_json::to_vec(value).map_err(|error| error.to_string())?,
    )
}

impl TaskmasterRuntime {
    /// Read-only settings guard for consumers when inference transport is unavailable.
    pub(crate) fn with_workspace_settings<T>(
        &self,
        workspace: &Path,
        apply: impl FnOnce(&TaskmasterSettings) -> T,
    ) -> Result<T, String> {
        let key = canonical_workspace_key(workspace).ok_or("Workspace identity is unavailable")?;
        let _guard = PersistenceGuard::acquire(&self.root)?;
        let mut data = self
            .data
            .lock()
            .map_err(|_| "Taskmaster policy is unavailable")?;
        reload_durable(&self.root, &mut data);
        if !data.ledger_readable {
            return Err("Taskmaster policy ledger is unavailable".into());
        }
        Ok(apply(&effective_settings(&data.settings, &key)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumer_settings_guard_reloads_durable_policy_and_fails_closed_on_corrupt_ledger() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().into());
        let mut settings = TaskmasterSettings::default();
        settings.context_level = ContextLevel::SessionObservations;
        TaskmasterRuntime::open(directory.path().into())
            .replace_settings(settings.clone())
            .unwrap();
        assert_eq!(
            runtime
                .with_workspace_settings(workspace.path(), |current| current.context_level)
                .unwrap(),
            settings.context_level
        );
        std::fs::write(directory.path().join("evaluations.json"), "broken").unwrap();
        assert!(runtime
            .with_workspace_settings(workspace.path(), |_| panic!(
                "unreadable policy must not expose assessment data"
            ))
            .is_err());
    }

    #[test]
    fn unsigned_knowledge_cannot_be_activated() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(dir.path().to_path_buf());
        let starter =
            include_bytes!("../../../../tests/fixtures/taskmaster-knowledge/unsigned-bundle.json");
        assert!(
            runtime.activate_knowledge(starter).is_err(),
            "unsigned starter must not establish server proof"
        );
        assert!(!dir.path().join("knowledge.json").exists());
    }

    #[test]
    fn settings_default_to_a_safe_unconfigured_runtime() {
        let settings = TaskmasterSettings::default();
        assert!(settings.enabled);
        assert!(!settings.background_brain_analysis);
        assert!(settings.selection.is_none());
        assert_eq!(settings.daily_evaluation_limit, 8);
        assert_eq!(settings.min_interval_minutes, 60);
        assert_eq!(settings.context_level, ContextLevel::WorkflowContext);
    }

    #[test]
    fn knowledge_rejects_a_page_with_an_incorrect_digest() {
        let bundle = KnowledgeBundle {
            format_version: 1,
            version: "v1".into(),
            sequence: 1,
            published_at: "2026-09-09T00:00:00Z".into(),
            pages: vec![KnowledgePage {
                id: "guide.md".into(),
                title: "Guide".into(),
                page_type: "concept".into(),
                status: "active".into(),
                content: "bounded content".into(),
                sha256: "0".repeat(64),
                related_ids: vec![],
            }],
        };

        assert!(validate_bundle(&bundle).is_err());
    }

    #[test]
    fn corrupted_ledger_fails_closed_without_resetting_the_daily_budget() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("evaluations.json"), "not json").unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().to_path_buf());
        let status = runtime.status(Some(directory.path()));

        assert_eq!(status.remaining_evaluations, 0);
        assert_eq!(status.analysis_status, "ledger_unavailable");
        assert!(runtime.evaluation_snapshot(directory.path()).is_none());
    }

    #[test]
    fn null_workspace_selection_clears_the_inherited_selection() {
        let directory = tempfile::tempdir().unwrap();
        let key = directory
            .path()
            .canonicalize()
            .unwrap()
            .display()
            .to_string();
        let settings: TaskmasterSettings = serde_json::from_value(serde_json::json!({
            "enabled": true, "selection": {"provider":"ollama", "model":"llama"},
            "contextLevel":"workflow_context", "excludedPaths": [], "dailyEvaluationLimit": 8,
            "minIntervalMinutes": 60, "automaticKnowledgeUpdates": true,
            "workspaceOverrides": { (key.clone()): { "selection": null } }
        }))
        .unwrap();

        assert!(effective_settings(&settings, &key).selection.is_none());
    }

    fn configured() -> TaskmasterSettings {
        TaskmasterSettings {
            selection: Some(TaskmasterSelection {
                provider: "ollama".into(),
                model: "test".into(),
                reasoning_effort: None,
                ollama_base_url: None,
            }),
            min_interval_minutes: 1,
            ..TaskmasterSettings::default()
        }
    }

    #[test]
    fn corrupt_ledger_cannot_be_repaired_by_settings_updates() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().into());
        fs::write(directory.path().join("evaluations.json"), "corrupt").unwrap();
        assert!(runtime.replace_settings(configured()).is_err());
        assert_eq!(
            fs::read_to_string(directory.path().join("evaluations.json")).unwrap(),
            "corrupt"
        );
    }

    #[test]
    fn settings_reconciliation_failure_leaves_settings_and_generation_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().into());
        let before = runtime.status(Some(directory.path())).settings;
        let generation = runtime.data.lock().unwrap().ledger.generation;
        let mut changed = before.clone();
        changed.context_level = ContextLevel::SourceCode;
        assert!(runtime
            .replace_settings_with_reconcile(changed, |old, new| {
                assert_eq!(old, &before);
                assert_eq!(new.context_level, ContextLevel::SourceCode);
                Err("reconciliation rejected".into())
            })
            .unwrap_err()
            .contains("reconciliation rejected"));
        assert_eq!(runtime.status(Some(directory.path())).settings, before);
        assert_eq!(runtime.data.lock().unwrap().ledger.generation, generation);
    }

    #[test]
    fn legacy_analysis_error_and_run_fields_remain_readable_without_re_serialization() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("evaluations.json"),
            r#"{"day":"2026-09-30","reservations":2,"lastError":"old failure","workspaceRuns":{"/repo":{"activeAttempt":{"id":4,"state":"running","queuedAt":"2026-09-30T00:00:00Z","startedAt":"2026-09-30T00:00:01Z","trigger":"manual","provider":"codex","model":"gpt-6-luna"},"latestOutcome":{"state":"succeeded","startedAt":"2026-09-30T00:00:00Z","completedAt":"2026-09-30T00:01:00Z","trigger":"manual","provider":"codex","model":"gpt-6-luna","errorSummary":null}}},"nextRunId":4}"#,
        )
        .unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().into());
        assert_eq!(
            runtime.status(None).last_error.as_deref(),
            Some("old failure")
        );
        assert!(!serde_json::to_string(&runtime.status(None))
            .unwrap()
            .contains("lastError"));
        let encoded = serde_json::to_string(&runtime.data.lock().unwrap().ledger).unwrap();
        assert!(!encoded.contains("lastError"));
        assert!(!encoded.contains("workspaceRuns"));
        assert!(!encoded.contains("nextRunId"));
    }

    #[test]
    fn manual_snapshot_allows_disabled_background_discovery() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = TaskmasterRuntime::open(directory.path().into());
        let mut settings = configured();
        settings.enabled = false;
        runtime.replace_settings(settings).unwrap();

        assert!(runtime.evaluation_snapshot(directory.path()).is_none());
        let snapshot = runtime
            .manual_evaluation_snapshot(directory.path())
            .expect("manual analysis should work while background discovery is disabled");
        assert!(!snapshot.settings.enabled);
    }

    #[test]
    fn legacy_settings_json_without_background_brain_analysis_defaults_to_false() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("runtime");
        fs::create_dir_all(&root).unwrap();
        let workspace = directory.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let key = workspace.canonicalize().unwrap().display().to_string();
        fs::write(
            root.join("settings.json"),
            serde_json::json!({
                "enabled": true,
                "selection": { "provider": "codex", "model": "gpt-6-luna" },
                "contextLevel": "session_observations",
                "excludedPaths": ["dist"],
                "dailyEvaluationLimit": 6,
                "minIntervalMinutes": 45,
                "automaticKnowledgeUpdates": false,
                "workspaceOverrides": { (key): { "enabled": true } }
            })
            .to_string(),
        )
        .unwrap();

        let runtime = TaskmasterRuntime::open(root);
        let status = runtime.status(Some(&workspace));
        assert!(status.settings.enabled);
        assert!(!status.settings.background_brain_analysis);
        assert!(!status.effective_settings.background_brain_analysis);
        assert!(!runtime.is_background_brain_analysis_enabled());
    }

    #[test]
    fn saving_background_brain_analysis_round_trips_while_preserving_existing_fields() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("runtime");
        let workspace = directory.path().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        let key = workspace.canonicalize().unwrap().display().to_string();

        let runtime = TaskmasterRuntime::open(root.clone());
        let mut settings = TaskmasterSettings::default();
        settings.enabled = false;
        settings.background_brain_analysis = true;
        settings.selection = Some(TaskmasterSelection {
            provider: "codex".into(),
            model: "gpt-6-luna".into(),
            reasoning_effort: Some("medium".into()),
            ollama_base_url: None,
        });
        settings.context_level = ContextLevel::SourceCode;
        settings.excluded_paths = vec!["target".into(), "dist".into()];
        settings.daily_evaluation_limit = 5;
        settings.min_interval_minutes = 30;
        settings.automatic_knowledge_updates = false;
        settings.workspace_overrides.insert(
            key.clone(),
            serde_json::from_value(serde_json::json!({ "enabled": true })).unwrap(),
        );
        runtime.replace_settings(settings.clone()).unwrap();

        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("settings.json")).unwrap()).unwrap();
        assert_eq!(raw["backgroundBrainAnalysis"], serde_json::json!(true));
        assert_eq!(raw["enabled"], serde_json::json!(false));
        assert_eq!(raw["dailyEvaluationLimit"], serde_json::json!(5));

        let reopened = TaskmasterRuntime::open(root);
        assert!(reopened.is_background_brain_analysis_enabled());
        let status = reopened.status(Some(&workspace));
        assert_eq!(status.settings, settings);
        assert!(status.effective_settings.background_brain_analysis);

        settings.background_brain_analysis = false;
        reopened.replace_settings(settings).unwrap();
        assert!(!runtime.is_background_brain_analysis_enabled());
    }
}
