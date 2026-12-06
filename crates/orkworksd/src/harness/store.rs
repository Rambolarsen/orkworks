//! Durable versioned harness-document storage.
//!
//! Legacy recognition is intentionally limited to the immediate pre-v2 main
//! baseline, `pre-v2-main@f13f460`. Its canonical serde JSON is hashed before
//! comparison. Older or unmatched entries are preserved conservatively with a
//! diagnostic rather than guessed to be stock.
//!
//! The HTTP CRUD and `AppState` catalog wiring are deliberately deferred to
//! Task 4. They must land atomically with runtime/provider migration so this
//! persistence core does not create an interim dual registry.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{de::Error as _, Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use super::definition::{
    parse_strict_json, BuiltinDocument, DefinitionOrigin, HarnessDefinition, HarnessDiagnostic,
    HarnessPatch, HarnessUserDocument, LaunchCapability, ModelCapability, PeonCapability,
    PeonPatch, VoiceCapability, VoicePatch,
};
use super::integration::atomic_replace;
use super::registry::{resolve_document, HarnessCatalog, ResolvedHarnessRegistry};

/// Opaque SHA-256 revision of the exact persisted harness document bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct HarnessDocumentRevision(String);

impl<'de> Deserialize<'de> for HarnessDocumentRevision {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        if value.len() != 64 || hex::decode(&value).is_err() {
            return Err(D::Error::custom(
                "revision must be a 64-character hexadecimal SHA-256 digest",
            ));
        }
        Ok(Self(value))
    }
}

impl HarnessDocumentRevision {
    fn from_bytes(bytes: &[u8]) -> Self {
        Self(hex::encode(hash_bytes(bytes)))
    }
}

pub(crate) struct HarnessSnapshot {
    pub registry: Arc<ResolvedHarnessRegistry>,
    pub document_revision: Option<HarnessDocumentRevision>,
    pub origins: BTreeMap<String, DefinitionOrigin>,
    pub stored_patches: BTreeMap<String, HarnessPatch>,
}

pub(crate) struct HarnessMutation {
    pub registry: Arc<ResolvedHarnessRegistry>,
    pub document_revision: HarnessDocumentRevision,
    pub stored_patches: BTreeMap<String, HarnessPatch>,
}

impl std::fmt::Debug for HarnessMutation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HarnessMutation")
            .field("document_revision", &self.document_revision)
            .finish_non_exhaustive()
    }
}

pub(crate) struct HarnessStore {
    path: PathBuf,
    builtins: Arc<BuiltinDocument>,
    write_lock: Mutex<()>,
    writer: Arc<dyn AtomicWriter>,
}

pub(crate) fn global_harnesses_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".orkworks")
        .join("harnesses.json")
}

pub(crate) trait AtomicWriter: Send + Sync {
    fn replace_if_revision(
        &self,
        target: &Path,
        expected_revision: Option<[u8; 32]>,
        contents: &[u8],
    ) -> Result<(), HarnessStoreError>;
}

pub(crate) struct HarnessCatalogState<'a> {
    pub registry: &'a ResolvedHarnessRegistry,
    pub stored_patches: &'a BTreeMap<String, HarnessPatch>,
}

#[derive(Debug)]
pub(crate) enum HarnessStoreError {
    Io(std::io::Error),
    Parse(serde_json::Error),
    RevisionChanged {
        current: Option<HarnessDocumentRevision>,
    },
    Validation(Vec<HarnessDiagnostic>),
    Mutation(HarnessDiagnostic),
    PrivacyRevocationRequired,
}

impl From<std::io::Error> for HarnessStoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<serde_json::Error> for HarnessStoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Parse(error)
    }
}

pub(crate) struct LoadedHarnesses {
    pub document: HarnessUserDocument,
    pub registry: Arc<ResolvedHarnessRegistry>,
    pub source_revision: Option<[u8; 32]>,
    pub migrated_from_v1: bool,
    pub migration_diagnostics: Vec<HarnessDiagnostic>,
}

impl HarnessStore {
    pub(crate) fn new(path: PathBuf, builtins: Arc<BuiltinDocument>) -> Self {
        Self {
            path,
            builtins,
            write_lock: Mutex::new(()),
            writer: Arc::new(FileAtomicWriter),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_writer(
        path: PathBuf,
        builtins: Arc<BuiltinDocument>,
        writer: Arc<dyn AtomicWriter>,
    ) -> Self {
        Self {
            path,
            builtins,
            write_lock: Mutex::new(()),
            writer,
        }
    }

    pub(crate) fn load(&self) -> Result<LoadedHarnesses, HarnessStoreError> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let revision = bytes.as_deref().map(hash_bytes);
        let (document, migration_diagnostics, migrated_from_v1) = match bytes {
            None => (HarnessUserDocument::default(), Vec::new(), false),
            Some(bytes) => parse_document(&bytes, &self.builtins)?,
        };
        let registry = resolve_document(&self.builtins, &document)
            .map_err(HarnessStoreError::Validation)?
            .with_diagnostics(migration_diagnostics.clone());
        Ok(LoadedHarnesses {
            document,
            registry: Arc::new(registry),
            source_revision: revision,
            migrated_from_v1,
            migration_diagnostics,
        })
    }

    /// Startup variant of [`Self::load`] that never fails the process: when the
    /// persisted document cannot be read, parsed, or validated, it falls back to a
    /// builtins-only registry, marks the fallback with a transient
    /// `startup_harness_document_rejected` diagnostic, and reports the original
    /// error so the caller can surface it. The on-disk file is left untouched.
    pub(crate) fn load_for_startup(&self) -> (LoadedHarnesses, Option<HarnessStoreError>) {
        match self.load() {
            Ok(loaded) => (loaded, None),
            Err(error) => {
                let document = HarnessUserDocument::default();
                let registry = resolve_document(&self.builtins, &document)
                    .expect("default harness document must resolve")
                    .with_diagnostics(vec![HarnessDiagnostic::document(
                        "startup_harness_document_rejected",
                        "The harness configuration file was unreadable or invalid, so OrkWorks is \
                         running with built-in harnesses only. Stored harness changes are ignored \
                         until the file is fixed or removed.",
                        None,
                    )]);
                let fallback = LoadedHarnesses {
                    document,
                    registry: Arc::new(registry),
                    source_revision: None,
                    migrated_from_v1: false,
                    migration_diagnostics: Vec::new(),
                };
                (fallback, Some(error))
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn mutate<F>(
        &self,
        catalog: &HarnessCatalog,
        change: F,
    ) -> Result<Arc<ResolvedHarnessRegistry>, HarnessStoreError>
    where
        F: FnOnce(&mut HarnessUserDocument) -> Result<(), HarnessDiagnostic>,
    {
        let expected_revision = self.snapshot()?.document_revision;
        self.mutate_at(catalog, expected_revision, change)
            .map(|mutation| mutation.registry)
    }

    pub(crate) fn snapshot(&self) -> Result<HarnessSnapshot, HarnessStoreError> {
        let loaded = self.load()?;
        let origins = loaded
            .registry
            .ids()
            .filter_map(|id| {
                loaded
                    .registry
                    .get(id)
                    .map(|harness| (id.to_owned(), harness.origin))
            })
            .collect();
        Ok(HarnessSnapshot {
            registry: loaded.registry,
            document_revision: loaded
                .source_revision
                .map(|revision| HarnessDocumentRevision(hex::encode(revision))),
            origins,
            stored_patches: loaded.document.overrides,
        })
    }

    /// Serialize a snapshot-dependent application operation with harness mutations.
    /// Lock order: store mutex, document file lease, then consumer persistence locks.
    pub(crate) fn with_locked_snapshot<T>(
        &self,
        operation: impl FnOnce(HarnessSnapshot) -> T,
    ) -> Result<T, HarnessStoreError> {
        let _guard = self.write_lock.lock().expect("harness store lock poisoned");
        let _document_lock = self.document_lock()?;
        Ok(operation(self.snapshot()?))
    }

    #[cfg(test)]
    pub(crate) fn mutate_at<F>(
        &self,
        catalog: &HarnessCatalog,
        expected_revision: Option<HarnessDocumentRevision>,
        change: F,
    ) -> Result<HarnessMutation, HarnessStoreError>
    where
        F: FnOnce(&mut HarnessUserDocument) -> Result<(), HarnessDiagnostic>,
    {
        self.mutate_at_with_before_publish(catalog, expected_revision, change, |_, _| Ok(()))
    }

    pub(crate) fn mutate_at_with_before_publish<F, B>(
        &self,
        catalog: &HarnessCatalog,
        expected_revision: Option<HarnessDocumentRevision>,
        change: F,
        before_publish: B,
    ) -> Result<HarnessMutation, HarnessStoreError>
    where
        F: FnOnce(&mut HarnessUserDocument) -> Result<(), HarnessDiagnostic>,
        B: FnOnce(
            HarnessCatalogState<'_>,
            HarnessCatalogState<'_>,
        ) -> Result<(), HarnessStoreError>,
    {
        let _guard = self.write_lock.lock().expect("harness store lock poisoned");
        let _document_lock = self.document_lock()?;
        let loaded = self.load()?;
        let current_revision = loaded
            .source_revision
            .map(|revision| HarnessDocumentRevision(hex::encode(revision)));
        if expected_revision != current_revision {
            return Err(HarnessStoreError::RevisionChanged {
                current: current_revision,
            });
        }
        let mut document = loaded.document.clone();
        change(&mut document).map_err(HarnessStoreError::Mutation)?;
        let registry = Arc::new(
            resolve_document(&self.builtins, &document)
                .map_err(HarnessStoreError::Validation)?
                .with_diagnostics(loaded.migration_diagnostics),
        );
        let serialized = serde_json::to_vec_pretty(&document)?;
        before_publish(
            HarnessCatalogState {
                registry: &loaded.registry,
                stored_patches: &loaded.document.overrides,
            },
            HarnessCatalogState {
                registry: &registry,
                stored_patches: &document.overrides,
            },
        )?;
        if let Err(error) =
            self.writer
                .replace_if_revision(&self.path, loaded.source_revision, &serialized)
        {
            return match error {
                HarnessStoreError::RevisionChanged { .. } => {
                    Err(HarnessStoreError::RevisionChanged {
                        current: self.current_revision()?,
                    })
                }
                error => Err(error),
            };
        }
        *catalog.write().expect("harness catalog lock poisoned") = registry.clone();
        Ok(HarnessMutation {
            registry,
            document_revision: HarnessDocumentRevision::from_bytes(&serialized),
            stored_patches: document.overrides,
        })
    }

    /// Retain the lock file: unlinking it could let another process lock a different inode.
    fn document_lock(&self) -> Result<File, HarnessStoreError> {
        let parent = self.path.parent().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "harness path has no parent",
            )
        })?;
        let mut name = self
            .path
            .file_name()
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "harness path has no file name",
                )
            })?
            .to_os_string();
        name.push(".lock");
        fs::create_dir_all(parent)?;
        let mut options = File::options();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let file = options.open(parent.join(name))?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "harness lock is not a regular file",
            )
            .into());
        }
        fs2::FileExt::lock_exclusive(&file)?;
        Ok(file)
    }

    fn current_revision(&self) -> Result<Option<HarnessDocumentRevision>, HarnessStoreError> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(HarnessDocumentRevision::from_bytes(&bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

struct FileAtomicWriter;

impl AtomicWriter for FileAtomicWriter {
    fn replace_if_revision(
        &self,
        target: &Path,
        expected_revision: Option<[u8; 32]>,
        contents: &[u8],
    ) -> Result<(), HarnessStoreError> {
        let actual = match fs::read(target) {
            Ok(bytes) => Some(hash_bytes(&bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if actual != expected_revision {
            return Err(HarnessStoreError::RevisionChanged {
                current: actual.map(|revision| HarnessDocumentRevision(hex::encode(revision))),
            });
        }
        let parent = target.parent().ok_or_else(|| {
            HarnessStoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "harness path has no parent",
            ))
        })?;
        fs::create_dir_all(parent)?;
        let temporary = parent.join(format!(
            ".{}.{}.tmp",
            target
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("harnesses"),
            uuid::Uuid::new_v4()
        ));
        let write_result = (|| -> Result<(), HarnessStoreError> {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(contents)?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        let actual = match fs::read(target) {
            Ok(bytes) => Some(hash_bytes(&bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                return Err(error.into());
            }
        };
        if actual != expected_revision {
            let _ = fs::remove_file(&temporary);
            return Err(HarnessStoreError::RevisionChanged {
                current: actual.map(|revision| HarnessDocumentRevision(hex::encode(revision))),
            });
        }
        match atomic_replace(&temporary, target, expected_revision.is_some()) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = fs::remove_file(&temporary);
                Err(error.into())
            }
        }
    }
}

fn parse_document(
    bytes: &[u8],
    builtins: &BuiltinDocument,
) -> Result<(HarnessUserDocument, Vec<HarnessDiagnostic>, bool), HarnessStoreError> {
    match parse_strict_json::<serde_json::Value>(bytes, 256 * 1024)
        .map_err(|diagnostic| HarnessStoreError::Validation(vec![diagnostic]))?
    {
        serde_json::Value::Array(legacy) => {
            let (document, diagnostics) = migrate_v1(legacy, builtins);
            Ok((document, diagnostics, true))
        }
        value => {
            let mut document = super::definition::parse_stored_user_document(value)
                .map_err(HarnessStoreError::Validation)?;
            let migrated_from_v2 = document.version == 2;
            if migrated_from_v2 {
                document.version = 3;
                document.clear_compatibility_profiles();
            }
            Ok((document, Vec::new(), migrated_from_v2))
        }
    }
}

fn migrate_v1(
    legacy: Vec<serde_json::Value>,
    builtins: &BuiltinDocument,
) -> (HarnessUserDocument, Vec<HarnessDiagnostic>) {
    let baseline = legacy_baselines(builtins);
    let mut document = HarnessUserDocument::default();
    let mut diagnostics = Vec::new();
    for (index, raw_entry) in legacy.into_iter().enumerate() {
        let entry = match serde_json::from_value::<LegacyHarnessConfig>(raw_entry) {
            Ok(entry) => entry,
            Err(error) => {
                diagnostics.push(HarnessDiagnostic {
                    harness_id: None,
                    code: "invalid_legacy_entry".into(),
                    message: format!("Legacy harness entry {index} was skipped: {error}"),
                    path: Some(format!("$[{index}]")),
                });
                continue;
            }
        };
        let snapshot = baseline.get(&entry.id);
        let stock = snapshot.is_some_and(|candidate| candidate == &entry);
        if stock {
            continue;
        }
        if snapshot.is_some_and(|candidate| entry.attention != candidate.attention) {
            diagnostics.push(HarnessDiagnostic::for_id(
                &entry.id,
                "legacy_attention_unrepresentable",
                "Legacy active-work-hook configuration cannot be represented without granting a custom definition compiled authority.",
            ));
        }
        if entry.id == "gh-copilot" {
            let id = unique_legacy_id("gh-copilot-legacy", &document, builtins);
            let safe_adapter = safe_adapter_definition(builtins, &entry.harness);
            document
                .custom
                .push(legacy_definition(entry, id, safe_adapter));
            diagnostics.push(HarnessDiagnostic::for_id(
                "gh-copilot",
                "legacy_gh_copilot_custom",
                "Customized legacy gh-copilot was preserved as a custom harness; it does not override interactive Copilot.",
            ));
        } else if let Some(snapshot) = snapshot {
            if entry.harness != snapshot.harness {
                let id = unique_legacy_id(&format!("{}-legacy", entry.id), &document, builtins);
                let safe_adapter = safe_adapter_definition(builtins, &entry.harness);
                let original_id = entry.id.clone();
                document
                    .custom
                    .push(legacy_definition(entry, id, safe_adapter));
                diagnostics.push(HarnessDiagnostic::for_id(
                    &original_id,
                    "legacy_harness_binding_custom",
                    "Legacy adapter binding changed, so the harness was preserved as a custom declarative definition.",
                ));
            } else if builtins
                .builtins
                .iter()
                .any(|definition| definition.id == entry.id)
            {
                document
                    .overrides
                    .insert(entry.id.clone(), legacy_patch(&entry, snapshot));
            } else {
                let id = unique_legacy_id(&entry.id, &document, builtins);
                let safe_adapter = safe_adapter_definition(builtins, &entry.harness);
                let original_id = entry.id.clone();
                document
                    .custom
                    .push(legacy_definition(entry, id, safe_adapter));
                diagnostics.push(HarnessDiagnostic::for_id(
                    &original_id,
                    "unmatched_legacy_harness",
                    "Legacy harness did not match the current built-ins and was frozen as a custom definition.",
                ));
            }
        } else {
            let id = unique_legacy_id(&format!("{}-legacy", entry.id), &document, builtins);
            let safe_adapter = safe_adapter_definition(builtins, &entry.harness);
            let original_id = entry.id.clone();
            document
                .custom
                .push(legacy_definition(entry, id, safe_adapter));
            diagnostics.push(HarnessDiagnostic::for_id(
                &original_id,
                "unmatched_legacy_harness",
                "Legacy harness did not match the captured pre-v2 baseline and was frozen as a custom definition.",
            ));
        }
    }
    (document, diagnostics)
}

fn legacy_patch(entry: &LegacyHarnessConfig, baseline: &LegacyHarnessConfig) -> HarnessPatch {
    let launch_changed = entry.command != baseline.command
        || entry.args != baseline.args
        || entry.model_prefix != baseline.model_prefix;
    let legacy_models_changed = entry.peon.as_ref().and_then(legacy_models)
        != baseline.peon.as_ref().and_then(legacy_models);
    HarnessPatch {
        name: (entry.name != baseline.name).then(|| entry.name.clone()),
        launch: launch_changed.then(|| super::definition::LaunchPatch {
            kind: None,
            command: (entry.command != baseline.command).then(|| entry.command.clone()),
            args: (entry.args != baseline.args).then(|| entry.args.clone()),
            model_prefix: (entry.model_prefix != baseline.model_prefix)
                .then(|| (!entry.model_prefix.is_empty()).then(|| entry.model_prefix.clone())),
            login: None,
        }),
        default_model: (entry.default_model != baseline.default_model)
            .then(|| (!entry.default_model.is_empty()).then(|| entry.default_model.clone())),
        resume: None,
        models: legacy_models_changed.then(|| entry.peon.as_ref().and_then(legacy_models)),
        peon: legacy_peon_patch(entry.peon.as_ref(), baseline.peon.as_ref()),
        inference: None,
        capacity: None,
        session_signals: None,
        integration: None,
        voice: legacy_voice_patch(&entry.capabilities, &baseline.capabilities),
        min_version: None,
        label_reset_commands: None,
    }
}

fn legacy_peon_patch(
    entry: Option<&LegacyPeonConfig>,
    baseline: Option<&LegacyPeonConfig>,
) -> Option<Option<PeonPatch>> {
    match (entry, baseline) {
        (None, None) => None,
        (None, Some(_)) => Some(None),
        (Some(entry), None) => Some(Some(PeonPatch {
            command_override: Some(entry.command_override.clone()),
            args: Some(entry.args.clone()),
            model_arg_template: Some(entry.model_arg_template.clone()),
            supports_model: Some(entry.supports_model),
            timeout_secs: Some(entry.timeout_secs),
            prompt_transport: None,
            reasoning_effort_args: None,
        })),
        (Some(entry), Some(baseline)) => {
            let patch = PeonPatch {
                command_override: (entry.command_override != baseline.command_override)
                    .then(|| entry.command_override.clone()),
                args: (entry.args != baseline.args).then(|| entry.args.clone()),
                model_arg_template: (entry.model_arg_template != baseline.model_arg_template)
                    .then(|| entry.model_arg_template.clone()),
                supports_model: (entry.supports_model != baseline.supports_model)
                    .then_some(entry.supports_model),
                timeout_secs: (entry.timeout_secs != baseline.timeout_secs)
                    .then_some(entry.timeout_secs),
                prompt_transport: None,
                reasoning_effort_args: None,
            };
            (patch != PeonPatch::default()).then_some(Some(patch))
        }
    }
}

fn legacy_voice_patch(
    entry: &LegacyVoiceCapabilities,
    baseline: &LegacyVoiceCapabilities,
) -> Option<Option<VoicePatch>> {
    let patch = VoicePatch {
        native_voice: (entry.native_voice != baseline.native_voice).then_some(entry.native_voice),
        requires_microphone_permission: (entry.requires_microphone_permission
            != baseline.requires_microphone_permission)
            .then_some(entry.requires_microphone_permission),
        orkworks_dictation: (entry.orkworks_dictation != baseline.orkworks_dictation)
            .then_some(entry.orkworks_dictation),
        orkworks_voice_commands: (entry.orkworks_voice_commands
            != baseline.orkworks_voice_commands)
            .then_some(entry.orkworks_voice_commands),
    };
    (patch != VoicePatch::default()).then_some(Some(patch))
}

fn legacy_models(peon: &LegacyPeonConfig) -> Option<ModelCapability> {
    if peon.http_list_models {
        Some(ModelCapability::Http)
    } else if let Some(command) = &peon.list_models_command {
        Some(ModelCapability::Command {
            command: command.clone(),
            args: peon.list_models_args.clone(),
        })
    } else if !peon.static_models.is_empty() {
        Some(ModelCapability::Static {
            models: peon.static_models.clone(),
        })
    } else {
        None
    }
}

fn safe_adapter_definition<'a>(
    builtins: &'a BuiltinDocument,
    legacy_harness: &str,
) -> Option<&'a HarnessDefinition> {
    builtins
        .builtins
        .iter()
        .find(|definition| definition.id == legacy_harness)
}

fn legacy_definition(
    entry: LegacyHarnessConfig,
    id: String,
    safe_adapter: Option<&HarnessDefinition>,
) -> HarnessDefinition {
    HarnessDefinition {
        id,
        name: entry.name,
        retired: false,
        launch: LaunchCapability::CommandTemplate {
            command: entry.command,
            args: entry.args,
            model_prefix: (!entry.model_prefix.is_empty()).then_some(entry.model_prefix),
        },
        default_model: (!entry.default_model.is_empty()).then_some(entry.default_model),
        resume: safe_adapter.and_then(|definition| definition.resume.clone()),
        models: entry.peon.as_ref().and_then(legacy_models),
        inference: None,
        peon: entry.peon.map(|peon| PeonCapability {
            command_override: peon.command_override,
            args: peon.args,
            model_arg_template: peon.model_arg_template,
            supports_model: peon.supports_model,
            timeout_secs: peon.timeout_secs,
            prompt_transport: super::definition::PromptTransport::Stdin,
            reasoning_effort_args: Vec::new(),
        }),
        capacity: safe_adapter.and_then(|definition| definition.capacity.clone()),
        session_signals: None,
        integration: None,
        voice: legacy_voice(&entry.capabilities),
        min_version: safe_adapter.and_then(|definition| definition.min_version.clone()),
        label_reset_commands: Vec::new(),
        session_metadata_write_protocol: None,
    }
}

fn legacy_voice(capabilities: &LegacyVoiceCapabilities) -> Option<VoiceCapability> {
    (capabilities.native_voice
        || capabilities.requires_microphone_permission
        || capabilities.orkworks_dictation
        || capabilities.orkworks_voice_commands)
        .then_some(VoiceCapability {
            native_voice: capabilities.native_voice,
            requires_microphone_permission: capabilities.requires_microphone_permission,
            orkworks_dictation: capabilities.orkworks_dictation,
            orkworks_voice_commands: capabilities.orkworks_voice_commands,
        })
}

fn legacy_baselines(
    builtins: &BuiltinDocument,
) -> std::collections::HashMap<String, LegacyHarnessConfig> {
    builtins
        .legacy_snapshots
        .iter()
        .filter_map(|snapshot| {
            snapshot
                .definition
                .as_ref()
                .and_then(|definition| serde_json::from_value(definition.clone()).ok())
                .map(|definition| (snapshot.harness_id.clone(), definition))
        })
        .collect()
}

fn unique_legacy_id(
    preferred: &str,
    document: &HarnessUserDocument,
    builtins: &BuiltinDocument,
) -> String {
    let mut candidate = preferred.to_owned();
    let mut suffix = 2;
    while builtins
        .builtins
        .iter()
        .any(|definition| definition.id == candidate)
        || candidate == "gh-copilot"
        || document
            .custom
            .iter()
            .any(|definition| definition.id == candidate)
    {
        candidate = format!("{preferred}-{suffix}");
        suffix += 1;
    }
    candidate
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct LegacyHarnessConfig {
    id: String,
    name: String,
    harness: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    default_model: String,
    #[serde(default)]
    model_prefix: String,
    #[serde(default)]
    capabilities: LegacyVoiceCapabilities,
    #[serde(default)]
    attention: LegacyAttentionCapabilities,
    #[serde(default)]
    is_builtin: bool,
    #[serde(default)]
    peon: Option<LegacyPeonConfig>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct LegacyVoiceCapabilities {
    native_voice: bool,
    requires_microphone_permission: bool,
    orkworks_dictation: bool,
    orkworks_voice_commands: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct LegacyAttentionCapabilities {
    active_work_hook: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct LegacyPeonConfig {
    command_override: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    model_arg_template: Option<String>,
    #[serde(default)]
    supports_model: bool,
    #[serde(default = "default_legacy_peon_timeout")]
    timeout_secs: u64,
    list_models_command: Option<String>,
    #[serde(default)]
    list_models_args: Vec<String>,
    #[serde(default)]
    static_models: Vec<String>,
    #[serde(default)]
    http_list_models: bool,
}

fn default_legacy_peon_timeout() -> u64 {
    30
}
fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, RwLock};

    use super::*;
    use crate::harness::definition::EMBEDDED_BUILTINS;

    fn captured_legacy_entry(id: &str) -> LegacyHarnessConfig {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let raw = builtins
            .legacy_snapshots
            .iter()
            .find(|snapshot| snapshot.harness_id == id)
            .and_then(|snapshot| snapshot.definition.clone())
            .expect("captured legacy entry");
        serde_json::from_value(raw).unwrap()
    }

    fn captured_legacy_values() -> Vec<serde_json::Value> {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        builtins
            .legacy_snapshots
            .into_iter()
            .filter_map(|snapshot| snapshot.definition)
            .collect()
    }

    struct FailingWriter {
        fail: AtomicBool,
    }
    impl FailingWriter {
        fn new() -> Self {
            Self {
                fail: AtomicBool::new(false),
            }
        }
        fn fail_next_replace(&self) {
            self.fail.store(true, Ordering::SeqCst);
        }
    }
    impl AtomicWriter for FailingWriter {
        fn replace_if_revision(
            &self,
            target: &Path,
            expected: Option<[u8; 32]>,
            contents: &[u8],
        ) -> Result<(), HarnessStoreError> {
            if self.fail.swap(false, Ordering::SeqCst) {
                return Err(HarnessStoreError::RevisionChanged { current: None });
            }
            FileAtomicWriter.replace_if_revision(target, expected, contents)
        }
    }

    struct StoreFixture {
        _dir: tempfile::TempDir,
        path: PathBuf,
        store: HarnessStore,
        catalog: HarnessCatalog,
        writer: Arc<FailingWriter>,
    }
    impl StoreFixture {
        fn v2() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("harnesses.json");
            let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
            let registry =
                Arc::new(resolve_document(&builtins, &HarnessUserDocument::default()).unwrap());
            let writer = Arc::new(FailingWriter::new());
            Self {
                _dir: dir,
                path: path.clone(),
                store: HarnessStore::with_writer(path, builtins, writer.clone()),
                catalog: Arc::new(RwLock::new(registry)),
                writer,
            }
        }
        fn read_document(&self) -> HarnessUserDocument {
            super::super::definition::parse_stored_user_document(
                serde_json::from_slice(&fs::read(&self.path).unwrap_or_else(|_| {
                    serde_json::to_vec(&HarnessUserDocument::default()).unwrap()
                }))
                .unwrap(),
            )
            .unwrap()
        }
    }

    #[test]
    fn failed_replace_leaves_disk_and_live_catalog_unchanged() {
        let fixture = StoreFixture::v2();
        let before = fixture.catalog.read().unwrap().clone();
        fixture.writer.fail_next_replace();
        assert!(fixture
            .store
            .mutate(&fixture.catalog, |document| {
                document.overrides.entry("codex".into()).or_default().name = Some("Changed".into());
                Ok(())
            })
            .is_err());
        assert!(Arc::ptr_eq(&before, &fixture.catalog.read().unwrap()));
        assert_eq!(
            fixture.read_document().overrides,
            HarnessUserDocument::default().overrides
        );
    }

    #[test]
    fn inference_definition_persists_without_projecting_an_executable_provider() {
        let fixture = StoreFixture::v2();
        let definition = super::super::definition::parse_custom_definition(
            br#"{"id":"custom-infer","name":"Custom","launch":{"kind":"platform-shell","login":false},"inference":{"kind":"command","command":"not-an-installed-executable","args":["{model}"],"input":"stdin","output":"result-json-v1"}}"#,
        ).unwrap();
        fixture
            .store
            .mutate(&fixture.catalog, |document| {
                document.custom.push(definition);
                Ok(())
            })
            .unwrap();
        let loaded = fixture.store.load().unwrap();
        let registered = &loaded.registry.get("custom-infer").unwrap().definition;
        assert_eq!(
            serde_json::to_value(registered).unwrap()["inference"]["command"],
            "not-an-installed-executable"
        );
        assert!(registered.peon.is_none());
        assert!(!loaded
            .registry
            .providers()
            .iter()
            .any(|provider| provider.id == "custom-infer"));
        assert_eq!(loaded.document.version, 3);
        fixture
            .store
            .mutate(&fixture.catalog, |document| {
                document.custom[0].name = "Renamed".into();
                Ok(())
            })
            .unwrap();
        assert!(fixture
            .store
            .load()
            .unwrap()
            .registry
            .get("custom-infer")
            .unwrap()
            .definition
            .inference
            .is_some());
    }

    #[test]
    fn sequential_mutate_calls_round_trip_the_written_document() {
        let fixture = StoreFixture::v2();

        fixture
            .store
            .mutate(&fixture.catalog, |document| {
                document.overrides.entry("codex".into()).or_default().name = Some("First".into());
                Ok(())
            })
            .unwrap();
        fixture
            .store
            .mutate(&fixture.catalog, |document| {
                document.overrides.entry("codex".into()).or_default().name = Some("Second".into());
                Ok(())
            })
            .unwrap();

        let loaded = fixture.store.load().unwrap();
        assert_eq!(
            loaded
                .document
                .overrides
                .get("codex")
                .and_then(|patch| patch.name.as_deref()),
            Some("Second")
        );
    }

    #[test]
    fn mutate_at_rejects_a_stale_snapshot_without_overwriting_the_first_change() {
        let fixture = StoreFixture::v2();
        let first_snapshot = fixture.store.snapshot().unwrap();
        let second_snapshot = fixture.store.snapshot().unwrap();

        let first_mutation = fixture
            .store
            .mutate_at(
                &fixture.catalog,
                first_snapshot.document_revision.clone(),
                |document| {
                    document.overrides.entry("codex".into()).or_default().name =
                        Some("First".into());
                    Ok(())
                },
            )
            .unwrap();
        let stale_error = fixture
            .store
            .mutate_at(
                &fixture.catalog,
                second_snapshot.document_revision,
                |document| {
                    document.overrides.entry("codex".into()).or_default().name =
                        Some("Stale".into());
                    Ok(())
                },
            )
            .expect_err("a stale revision must not replace the first change");

        assert!(matches!(
            stale_error,
            HarnessStoreError::RevisionChanged { current: Some(current) } if current == first_mutation.document_revision
        ));
        assert_eq!(
            fixture
                .read_document()
                .overrides
                .get("codex")
                .and_then(|patch| patch.name.as_deref()),
            Some("First")
        );
    }

    #[test]
    fn mutate_at_persists_a_v2_document_as_version_three() {
        let fixture = StoreFixture::v2();
        fs::write(
            &fixture.path,
            br#"{"version":2,"overrides":{"codex":{"name":"Configured Codex"}},"custom":[]}"#,
        )
        .unwrap();
        let revision = fixture.store.snapshot().unwrap().document_revision;

        fixture
            .store
            .mutate_at(&fixture.catalog, revision, |_| Ok(()))
            .unwrap();

        assert_eq!(fixture.read_document().version, 3);
    }

    #[test]
    fn missing_file_loads_an_empty_v2_document() {
        let fixture = StoreFixture::v2();
        let loaded = fixture.store.load().unwrap();
        assert!(!loaded.migrated_from_v1);
        assert_eq!(loaded.document.version, 3);
        assert!(loaded.document.compatibility_profiles().is_empty());
    }

    #[test]
    fn strict_json_rejects_duplicate_keys_and_oversized_documents() {
        let duplicate = parse_strict_json::<serde_json::Value>(br#"{"id":1,"id":2}"#, 256 * 1024)
            .expect_err("duplicate object keys must be rejected");
        assert_eq!(duplicate.code, "duplicate_key");

        let trailing = parse_strict_json::<serde_json::Value>(br#"{} {}"#, 256 * 1024)
            .expect_err("trailing JSON values must be rejected");
        assert_eq!(trailing.code, "invalid_json");

        let oversized = vec![b' '; 256 * 1024 + 1];
        let error = parse_strict_json::<serde_json::Value>(&oversized, 256 * 1024)
            .expect_err("oversized documents must be rejected");
        assert_eq!(error.code, "document_too_large");
    }

    #[test]
    fn v2_documents_migrate_to_v3_with_an_empty_profile_map() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let (document, diagnostics, migrated) = parse_document(
            br#"{"version":2,"overrides":{"codex":{"name":"Configured Codex"}},"custom":[]}"#,
            &builtins,
        )
        .expect("v2 document migrates");

        assert!(diagnostics.is_empty());
        assert!(migrated);
        assert_eq!(document.version, 3);
        assert_eq!(
            document
                .overrides
                .get("codex")
                .and_then(|patch| patch.name.as_deref()),
            Some("Configured Codex")
        );
        assert!(document.compatibility_profiles().is_empty());
    }

    #[test]
    fn v2_migration_ignores_any_profile_map_from_the_old_document() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let (document, diagnostics, migrated) = parse_document(
            br#"{"version":2,"overrides":{},"custom":[],"compatibilityProfiles":{"missing":"copilot"}}"#,
            &builtins,
        )
        .expect("v2 migration must discard profile metadata");

        assert!(diagnostics.is_empty());
        assert!(migrated);
        assert!(document.compatibility_profiles().is_empty());
    }

    #[test]
    fn v3_documents_reject_code_owned_custom_bindings_at_the_document_boundary() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let error = parse_document(
            br#"{"version":3,"overrides":{},"custom":[{"id":"copilot-local","name":"Copilot Local","launch":{"kind":"command-template","command":"copilot-local","args":[],"modelPrefix":null},"integration":{"kind":"copilot"}}],"compatibilityProfiles":{}}"#,
            &builtins,
        )
        .expect_err("v3 custom definitions must not select compiled bindings");

        let HarnessStoreError::Validation(diagnostics) = error else {
            panic!("expected custom-definition validation diagnostics");
        };
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "custom_authority_binding"
                && diagnostic.path.as_deref() == Some("$.custom[0].integration")
        }));
    }

    #[test]
    fn v3_documents_reject_unknown_custom_fields_at_the_document_boundary() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let error = parse_document(
            br#"{"version":3,"overrides":{},"custom":[{"id":"copilot-local","name":"Copilot Local","launch":{"kind":"command-template","command":"copilot-local","args":[],"modelPrefix":null},"reporterCommand":"untrusted"}],"compatibilityProfiles":{}}"#,
            &builtins,
        )
        .expect_err("v3 custom definitions must reject unknown fields");

        let HarnessStoreError::Validation(diagnostics) = error else {
            panic!("expected custom-definition validation diagnostics");
        };
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "unknown_field"
                && diagnostic.path.as_deref() == Some("$.custom[0].reporterCommand")
        }));
    }

    #[test]
    fn v3_documents_reject_profiles_without_a_custom_target() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let error = parse_document(
            br#"{"version":3,"overrides":{},"custom":[],"compatibilityProfiles":{"missing":"copilot"}}"#,
            &builtins,
        )
        .expect_err("profiles must target custom harness IDs");

        let HarnessStoreError::Validation(diagnostics) = error else {
            panic!("expected profile-target validation diagnostics");
        };
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "unknown_compatibility_profile_target"
                && diagnostic.path.as_deref() == Some("$.compatibilityProfiles.missing")
        }));
    }

    #[test]
    fn exact_pre_v2_stock_is_unmodified_and_gh_copilot_is_replaced() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let (migrated, diagnostics) = migrate_v1(captured_legacy_values(), &builtins);
        assert!(migrated.overrides.is_empty());
        assert!(migrated.custom.is_empty());
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn command_only_legacy_builtin_override_inherits_new_v2_capabilities() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.command = "codex-wrapper".into();

        let (migrated, _) = migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);
        let resolved = resolve_document(&builtins, &migrated).unwrap();
        let codex = &resolved.get("codex").expect("resolved codex").definition;

        assert_eq!(
            codex.launch,
            LaunchCapability::CommandTemplate {
                command: "codex-wrapper".into(),
                args: vec!["--model".into(), "{model}".into()],
                model_prefix: None,
            }
        );
        assert!(
            codex.models.is_some(),
            "current model discovery must remain"
        );
        assert!(
            codex.session_signals.is_some(),
            "current signals must remain"
        );
        assert!(
            codex.integration.is_some(),
            "current integration must remain"
        );
        assert!(codex.peon.is_some(), "current Peon config must remain");
    }

    #[test]
    fn changed_legacy_adapter_binding_freezes_a_known_builtin_as_custom() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.harness = "claude-code".into();

        let (document, diagnostics) =
            migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);
        let custom = document.custom.first().expect("frozen custom definition");

        assert!(document.overrides.is_empty());
        assert_eq!(custom.id, "codex-legacy");
        assert!(custom.resume.is_some());
        assert!(custom.capacity.is_some());
        assert!(custom.session_signals.is_none());
        assert!(custom.integration.is_none());
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "legacy_harness_binding_custom"));
    }

    #[test]
    fn unmatched_legacy_entry_inherits_safe_adapter_resume_and_capacity() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.id = "old-wrapper".into();
        legacy.harness = "claude-code".into();

        let (document, _) = migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);
        let custom = document.custom.first().expect("frozen custom definition");

        assert!(custom.resume.is_some());
        assert!(custom.capacity.is_some());
        assert!(custom.session_signals.is_none());
        assert!(custom.integration.is_none());
    }

    #[test]
    fn changed_legacy_attention_is_reported_without_granting_authority() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.attention.active_work_hook = true;

        let (document, diagnostics) =
            migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);

        assert!(document.custom.is_empty());
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "legacy_attention_unrepresentable"));
    }

    #[test]
    fn legacy_peon_execution_change_does_not_replace_unchanged_model_discovery() {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let mut legacy = captured_legacy_entry("opencode");
        legacy
            .peon
            .as_mut()
            .expect("legacy Peon config")
            .args
            .push("--quiet".into());
        let baseline = legacy_baselines(&builtins)
            .remove("opencode")
            .expect("captured baseline");

        let patch = legacy_patch(&legacy, &baseline);

        assert!(patch.models.is_none());
        assert!(patch.peon.is_some());
    }

    #[test]
    fn customized_legacy_gh_copilot_becomes_a_custom_harness() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("gh-copilot");
        legacy.command = "gh-wrapper".into();

        let (migrated, diagnostics) =
            migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);

        assert!(!migrated.overrides.contains_key("copilot"));
        assert!(migrated
            .custom
            .iter()
            .any(|definition| definition.id == "gh-copilot-legacy"));
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "legacy_gh_copilot_custom"));
    }

    #[test]
    fn invalid_legacy_entry_does_not_block_a_valid_one() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let valid = captured_legacy_entry("codex");
        let bytes = serde_json::to_vec(&vec![
            serde_json::json!({"id": 7}),
            serde_json::to_value(valid).unwrap(),
        ])
        .unwrap();

        let (document, diagnostics, migrated) =
            parse_document(&bytes, &builtins).expect("partial migration");

        assert!(migrated);
        assert!(document.overrides.is_empty());
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "invalid_legacy_entry"));
    }

    #[test]
    fn unmatched_legacy_entry_freezes_models_peon_and_voice_with_a_diagnostic() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.id = "historic-codex".into();
        legacy.name = "Historic Codex".into();
        legacy.capabilities.native_voice = true;

        let (document, diagnostics) =
            migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);
        let custom = document.custom.first().expect("frozen custom definition");

        assert_eq!(custom.id, "historic-codex-legacy");
        assert!(matches!(
            custom.models,
            Some(ModelCapability::Static { .. })
        ));
        assert!(custom.peon.is_some());
        assert_eq!(
            custom.voice.as_ref().map(|voice| voice.native_voice),
            Some(true)
        );
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "unmatched_legacy_harness"));
    }

    #[test]
    fn legacy_all_false_voice_is_not_frozen_as_voice_support() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.id = "voice-less-legacy".into();

        let (document, _) = migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);

        assert!(document
            .custom
            .first()
            .expect("custom definition")
            .voice
            .is_none());
    }

    #[test]
    fn environment_dependent_generic_shell_is_never_treated_as_stock() {
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let mut legacy = captured_legacy_entry("codex");
        legacy.id = "generic-shell".into();
        legacy.name = "Shell".into();
        legacy.harness = "generic-shell".into();
        legacy.command = "/bin/zsh".into();
        legacy.args = vec!["-i".into(), "-l".into()];
        legacy.peon = None;

        let (document, diagnostics) =
            migrate_v1(vec![serde_json::to_value(legacy).unwrap()], &builtins);

        assert!(document
            .custom
            .iter()
            .any(|definition| definition.id == "generic-shell-legacy"));
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "unmatched_legacy_harness"));
    }

    #[test]
    fn published_registry_includes_transient_migration_diagnostics() {
        let fixture = StoreFixture::v2();
        fs::write(
            &fixture.path,
            serde_json::to_vec(&vec![serde_json::json!({"id": 7})]).unwrap(),
        )
        .unwrap();

        let loaded = fixture.store.load().expect("legacy file loads");

        assert!(loaded
            .registry
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code == "invalid_legacy_entry" }));
        assert_eq!(loaded.document.version, 3);
        assert!(!serde_json::to_string(&loaded.document)
            .unwrap()
            .contains("invalid_legacy_entry"));
    }

    #[test]
    fn document_revision_deserialization_rejects_malformed_values() {
        assert!(serde_json::from_str::<HarnessDocumentRevision>(r#""short""#).is_err());
        assert!(serde_json::from_str::<HarnessDocumentRevision>(&format!(
            "\"{}\"",
            "z".repeat(64)
        ))
        .is_err());
    }

    #[test]
    fn healthy_document_starts_without_a_fallback() {
        let fixture = StoreFixture::v2();
        fs::write(
            &fixture.path,
            br#"{"version":3,"overrides":{"codex":{"name":"Configured Codex"}},"custom":[]}"#,
        )
        .unwrap();

        let (loaded, fallback_error) = fixture.store.load_for_startup();

        assert!(fallback_error.is_none());
        assert_eq!(
            loaded
                .document
                .overrides
                .get("codex")
                .and_then(|patch| patch.name.as_deref()),
            Some("Configured Codex")
        );
        assert!(!loaded
            .registry
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code == "startup_harness_document_rejected" }));
    }

    #[test]
    fn corrupt_json_document_falls_back_to_builtins_at_startup() {
        let fixture = StoreFixture::v2();
        fs::write(&fixture.path, b"{ not json").unwrap();

        let (loaded, fallback_error) = fixture.store.load_for_startup();

        assert!(matches!(
            fallback_error,
            Some(HarnessStoreError::Validation(_))
        ));
        assert!(
            loaded.registry.get("codex").is_some(),
            "built-ins must remain"
        );
        assert!(loaded.document.overrides.is_empty() && loaded.document.custom.is_empty());
        assert_eq!(loaded.source_revision, None);
        assert!(loaded
            .registry
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code == "startup_harness_document_rejected" }));
    }

    #[test]
    fn schema_invalid_document_falls_back_to_builtins_at_startup() {
        let fixture = StoreFixture::v2();
        fs::write(
            &fixture.path,
            br#"{"version":3,"overrides":{},"custom":[{"id":"copilot-local","name":"Copilot Local","launch":{"kind":"command-template","command":"copilot-local","args":[],"modelPrefix":null},"integration":{"kind":"copilot"}}],"compatibilityProfiles":{}}"#,
        )
        .unwrap();

        let (loaded, fallback_error) = fixture.store.load_for_startup();

        assert!(matches!(
            fallback_error,
            Some(HarnessStoreError::Validation(_))
        ));
        assert!(
            loaded.registry.get("codex").is_some(),
            "built-ins must remain"
        );
        assert!(loaded.document.overrides.is_empty() && loaded.document.custom.is_empty());
        assert!(loaded
            .registry
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code == "startup_harness_document_rejected" }));
    }

    #[test]
    fn unreadable_document_falls_back_to_builtins_at_startup() {
        let dir = tempfile::tempdir().unwrap();
        let directory_path = dir.path().join("harnesses.json");
        std::fs::create_dir(&directory_path).unwrap();
        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let store = HarnessStore::new(directory_path, builtins);

        let (loaded, fallback_error) = store.load_for_startup();

        assert!(matches!(fallback_error, Some(HarnessStoreError::Io(_))));
        assert!(
            loaded.registry.get("codex").is_some(),
            "built-ins must remain"
        );
        assert!(loaded.document.overrides.is_empty() && loaded.document.custom.is_empty());
        assert!(loaded
            .registry
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code == "startup_harness_document_rejected" }));
    }
}
