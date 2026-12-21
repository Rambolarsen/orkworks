// These primitives become live when Task 6 wires the concrete handlers. Keep
// their staged boundary explicit without weakening crate-wide linting.
#![allow(dead_code)]

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{
        binding_for_key, integration_key, json_ownership, parse_json_object, ConfigFileTransaction,
        IntegrationBinding, IntegrationError, IntegrationKey, IntegrationOwnership,
        ValidatedWorkspaceTarget, WORKSPACE_TARGET_ID,
    };

    #[test]
    fn target_validation_accepts_a_missing_leaf_below_an_existing_workspace_directory() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join(".codex")).unwrap();

        let target =
            ValidatedWorkspaceTarget::new(workspace.path(), Path::new(".codex/hooks.json"))
                .unwrap();

        assert_eq!(target.relative_path(), Path::new(".codex/hooks.json"));
    }

    #[test]
    fn target_validation_rejects_an_absolute_or_parent_relative_path() {
        let workspace = tempfile::tempdir().unwrap();

        for path in [Path::new("../outside.json"), Path::new("/outside.json")] {
            let error = ValidatedWorkspaceTarget::new(workspace.path(), path).unwrap_err();
            assert_eq!(error.code(), "invalid_relative_path");
        }
    }

    #[cfg(unix)]
    #[test]
    fn target_validation_rejects_file_and_directory_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("hooks.json"), "{}").unwrap();
        symlink(
            outside.path().join("hooks.json"),
            workspace.path().join("file-link"),
        )
        .unwrap();
        symlink(outside.path(), workspace.path().join("directory-link")).unwrap();

        for path in [
            Path::new("file-link"),
            Path::new("directory-link/hooks.json"),
        ] {
            let error = ValidatedWorkspaceTarget::new(workspace.path(), path).unwrap_err();
            assert_eq!(error.code(), "workspace_escape");
        }
    }

    #[test]
    fn transaction_rejects_an_external_edit_before_replace() {
        let workspace = tempfile::tempdir().unwrap();
        let relative = Path::new(".codex/hooks.json");
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        let path = workspace.path().join(relative);
        fs::write(&path, "old").unwrap();
        let target = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        let transaction = ConfigFileTransaction::open(target)
            .unwrap()
            .with_before_replace(|path| fs::write(path, "external").unwrap());

        assert!(matches!(
            transaction.commit(b"replacement"),
            Err(IntegrationError::RevisionChanged)
        ));
        assert_eq!(fs::read_to_string(path).unwrap(), "external");
    }

    #[test]
    fn transaction_cleans_up_temp_file_when_replace_fails() {
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        let target =
            ValidatedWorkspaceTarget::new(workspace.path(), Path::new(".codex/hooks.json"))
                .unwrap();

        let error = ConfigFileTransaction::open(target)
            .unwrap()
            .with_replace(|_, _, _| Err(std::io::Error::other("injected failure")))
            .commit(b"replacement")
            .unwrap_err();

        assert!(matches!(error, IntegrationError::Io(_)));
        assert!(fs::read_dir(workspace.path().join(".codex"))
            .unwrap()
            .next()
            .is_none());
    }

    #[test]
    fn malformed_json_is_reported_without_a_panic() {
        assert!(matches!(
            parse_json_object(b"{not json"),
            Err(IntegrationError::InvalidConfig(_))
        ));
    }

    #[test]
    fn confirmation_constructor_never_accepts_absolute_or_parent_paths() {
        let error = super::IntegrationConfirmation::new(
            "Codex",
            Path::new("/workspace/demo"),
            "Limited metadata reporting",
            &[Path::new(".codex/hooks.json"), Path::new("../secret")],
            false,
        )
        .unwrap_err();
        assert_eq!(error.code(), "invalid_relative_path");
    }

    #[test]
    fn reporter_asset_resolver_copies_only_code_owned_file_names_to_stable_storage() {
        let source = tempfile::tempdir().unwrap();
        let stable = tempfile::tempdir().unwrap();
        fs::write(source.path().join("report.sh"), "#!/bin/sh\n").unwrap();
        let resolver = super::ReporterAssetResolver {
            source_dir: source.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };

        let resolved = resolver.reconcile("report.sh").unwrap();
        assert_eq!(resolved, stable.path().join("hook-scripts/report.sh"));
        assert_eq!(fs::read_to_string(resolved).unwrap(), "#!/bin/sh\n");
        assert_eq!(
            resolver.reconcile("../report.sh").unwrap_err().code(),
            "invalid_asset_name"
        );
    }

    #[test]
    fn reporter_reconcile_replaces_an_existing_outdated_script() {
        let source = tempfile::tempdir().unwrap();
        let stable = tempfile::tempdir().unwrap();
        fs::write(source.path().join("report.ps1"), "new reporter").unwrap();
        fs::write(stable.path().join("report.ps1"), "old reporter").unwrap();
        let resolver = super::ReporterAssetResolver {
            source_dir: source.path().to_path_buf(),
            stable_dir: stable.path().to_path_buf(),
        };

        let resolved = resolver.reconcile("report.ps1").unwrap();
        assert_eq!(fs::read_to_string(&resolved).unwrap(), "new reporter");
        assert_eq!(resolver.reconcile("report.ps1").unwrap(), resolved);
        assert_eq!(fs::read_dir(stable.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn reconciled_reporter_script_is_executable() {
        use std::os::unix::fs::PermissionsExt;

        let source = tempfile::tempdir().unwrap();
        let stable = tempfile::tempdir().unwrap();
        fs::write(source.path().join("report.sh"), "#!/bin/sh\n").unwrap();
        let resolver = super::ReporterAssetResolver {
            source_dir: source.path().to_path_buf(),
            stable_dir: stable.path().join("hook-scripts"),
        };

        let resolved = resolver.reconcile("report.sh").unwrap();
        let mode = fs::metadata(&resolved).unwrap().permissions().mode();
        assert_ne!(
            mode & 0o111,
            0,
            "reconciled reporter script must be executable, or the installed hook can never run it"
        );
    }

    #[test]
    fn ownership_requires_the_exact_expected_marker() {
        let exact = serde_json::json!({"marker": "orkworks:harness-integration:v2:codex"});
        let different =
            serde_json::json!({"marker": "orkworks:harness-integration:v2:claude-code"});
        let unrelated = serde_json::json!({"marker": "someone-else"});

        assert_eq!(
            json_ownership(&exact, "orkworks:harness-integration:v2:codex"),
            IntegrationOwnership::OrkWorks
        );
        assert_eq!(
            json_ownership(&different, "orkworks:harness-integration:v2:codex"),
            IntegrationOwnership::Ambiguous
        );
        assert_eq!(
            json_ownership(&unrelated, "orkworks:harness-integration:v2:codex"),
            IntegrationOwnership::None
        );
    }

    #[test]
    fn ownership_uses_only_the_selected_fragment_marker_field() {
        let conflicting_marker_with_expected_nested_text = serde_json::json!({
            "marker": "orkworks:harness-integration:v2:claude-code",
            "description": "orkworks:harness-integration:v2:codex",
            "nested": { "marker": "orkworks:harness-integration:v2:codex" },
        });
        let unrelated_nested_expected_text = serde_json::json!({
            "description": "orkworks:harness-integration:v2:codex",
            "nested": { "marker": "orkworks:harness-integration:v2:codex" },
        });

        assert_eq!(
            json_ownership(
                &conflicting_marker_with_expected_nested_text,
                "orkworks:harness-integration:v2:codex"
            ),
            IntegrationOwnership::Ambiguous
        );
        assert_eq!(
            json_ownership(
                &unrelated_nested_expected_text,
                "orkworks:harness-integration:v2:codex"
            ),
            IntegrationOwnership::None
        );
    }

    #[test]
    fn git_safety_rejects_tracked_and_unignored_targets_but_accepts_ignored_local_targets() {
        let workspace = tempfile::tempdir().unwrap();
        let repository = git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        let relative = Path::new(".codex/hooks.json");
        let path = workspace.path().join(relative);
        fs::write(&path, "{}").unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(relative).unwrap();
        index.write().unwrap();

        let tracked = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        assert_eq!(
            tracked
                .require_local_or_ignored_untracked()
                .unwrap_err()
                .code(),
            "tracked_target"
        );

        index.remove_path(relative).unwrap();
        index.write().unwrap();
        let unignored = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        assert_eq!(
            unignored
                .require_local_or_ignored_untracked()
                .unwrap_err()
                .code(),
            "not_ignored_target"
        );

        fs::write(workspace.path().join(".gitignore"), ".codex/hooks.json\n").unwrap();
        let ignored = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        ignored.require_local_or_ignored_untracked().unwrap();
    }

    #[test]
    fn git_safety_tracked_or_ignored_accepts_a_tracked_target_but_still_rejects_unignored_untracked(
    ) {
        let workspace = tempfile::tempdir().unwrap();
        let repository = git2::Repository::init(workspace.path()).unwrap();
        fs::create_dir(workspace.path().join(".codex")).unwrap();
        let relative = Path::new(".codex/hooks.json");
        let path = workspace.path().join(relative);
        fs::write(&path, "{}").unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(relative).unwrap();
        index.write().unwrap();

        // Unlike require_local_or_ignored_untracked, a tracked target is
        // now accepted — this is the whole point of the relaxation.
        let tracked = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        tracked.require_tracked_or_ignored_untracked().unwrap();

        // An untracked-and-unignored target is still refused, exactly as
        // for every other integration — the relaxation only widens the
        // tracked case, nothing else.
        index.remove_path(relative).unwrap();
        index.write().unwrap();
        let unignored = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        assert_eq!(
            unignored
                .require_tracked_or_ignored_untracked()
                .unwrap_err()
                .code(),
            "not_ignored_target"
        );
    }

    #[cfg(unix)]
    #[test]
    fn transaction_rejects_a_workspace_identity_change_before_replace() {
        let parent = tempfile::tempdir().unwrap();
        let workspace = parent.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(workspace.join(".codex")).unwrap();
        let target =
            ValidatedWorkspaceTarget::new(&workspace, Path::new(".codex/hooks.json")).unwrap();
        let transaction = ConfigFileTransaction::open(target).unwrap();
        fs::rename(&workspace, parent.path().join("replaced-workspace")).unwrap();
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(workspace.join(".codex")).unwrap();

        assert_eq!(
            transaction.commit(b"replacement").unwrap_err().code(),
            "workspace_changed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn transaction_rejects_a_parent_symlink_created_before_missing_parent_creation() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_path = outside.path().to_path_buf();
        let target =
            ValidatedWorkspaceTarget::new(workspace.path(), Path::new(".codex/hooks.json"))
                .unwrap();
        let transaction = ConfigFileTransaction::open(target)
            .unwrap()
            .with_before_parent_create(move |parent| symlink(&outside_path, parent).unwrap());

        let error = transaction.commit(b"replacement").unwrap_err();
        assert_eq!(error.code(), "workspace_escape");
        assert!(!outside.path().join("hooks.json").exists());
    }

    #[cfg(unix)]
    #[test]
    fn git_safety_revalidates_workspace_before_reading_repository_state() {
        let parent = tempfile::tempdir().unwrap();
        let workspace = parent.path().join("workspace");
        fs::create_dir(&workspace).unwrap();
        git2::Repository::init(&workspace).unwrap();
        let target =
            ValidatedWorkspaceTarget::new(&workspace, Path::new(".codex/hooks.json")).unwrap();
        fs::rename(&workspace, parent.path().join("moved-workspace")).unwrap();
        fs::create_dir(&workspace).unwrap();

        assert_eq!(
            target
                .require_local_or_ignored_untracked()
                .unwrap_err()
                .code(),
            "workspace_changed"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unix_publication_replaces_the_target_and_syncs_its_parent_best_effort() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("hooks.json");
        let source = directory.path().join("replacement.tmp");
        fs::write(&target, "old").unwrap();
        fs::write(&source, "new").unwrap();

        super::atomic_replace(&source, &target, true).unwrap();

        assert_eq!(fs::read_to_string(target).unwrap(), "new");
        assert!(!source.exists());
    }

    #[test]
    fn commit_removal_deletes_an_existing_target_and_is_idempotent_when_already_absent() {
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join(".opencode")).unwrap();
        let relative = Path::new(".opencode/plugin.js");
        let path = workspace.path().join(relative);
        fs::write(&path, "content").unwrap();
        let target = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();

        ConfigFileTransaction::open(target.clone())
            .unwrap()
            .commit_removal()
            .unwrap();

        assert!(!path.exists());

        // Idempotent: removing an already-absent target succeeds rather
        // than erroring, matching install/uninstall's idempotency contract.
        ConfigFileTransaction::open(target)
            .unwrap()
            .commit_removal()
            .unwrap();
    }

    #[test]
    fn commit_removal_rejects_an_external_edit_before_delete() {
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join(".opencode")).unwrap();
        let relative = Path::new(".opencode/plugin.js");
        let path = workspace.path().join(relative);
        fs::write(&path, "content").unwrap();
        let target = ValidatedWorkspaceTarget::new(workspace.path(), relative).unwrap();
        let transaction = ConfigFileTransaction::open(target).unwrap();
        fs::write(&path, "externally edited").unwrap();

        let error = transaction.commit_removal().unwrap_err();

        assert!(matches!(error, IntegrationError::RevisionChanged));
        assert_eq!(fs::read_to_string(path).unwrap(), "externally edited");
    }

    #[cfg(windows)]
    #[test]
    fn target_validation_rejects_windows_directory_reparse_escape_when_available() {
        use std::os::windows::fs::symlink_dir;

        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let link = workspace.path().join(".codex");
        if let Err(error) = symlink_dir(outside.path(), &link) {
            // Developer mode or junction permissions may be unavailable on a
            // local Windows host. The reparse-specific code still compiles in
            // Windows CI, and enabled hosts exercise the real rejection.
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                return;
            }
            panic!("failed to create Windows reparse-point fixture: {error}");
        }
        let error = ValidatedWorkspaceTarget::new(workspace.path(), Path::new(".codex/hooks.json"))
            .unwrap_err();
        assert_eq!(error.code(), "workspace_escape");
    }

    #[test]
    fn integration_keys_round_trip_through_binding_for_key() {
        // The key string must equal the binding's kebab-case `kind` in the
        // harness definitions: the Electron main process and the renderer
        // both derive the grouped integration key from
        // `harness.integration.kind`, so a key that only `integration_key`
        // produces (with no matching `binding_for_key` arm) makes the
        // grouped routes 404 for that adapter — Settings then reports
        // "integration status unavailable" and can never reconcile it.
        let builtins = crate::harness::definition::BuiltinDocument::parse(
            crate::harness::definition::EMBEDDED_BUILTINS,
        )
        .unwrap();
        for binding in [
            IntegrationBinding::Claude,
            IntegrationBinding::Codex,
            IntegrationBinding::OpenCode,
            IntegrationBinding::Gemini,
            IntegrationBinding::Copilot,
            IntegrationBinding::Antigravity,
        ]
        .into_iter()
        .chain(
            builtins
                .builtins
                .into_iter()
                .filter_map(|builtin| builtin.integration),
        ) {
            // Pin the key spelling to the binding's actual serde `kind`,
            // not just to binding_for_key's own acceptance — the original
            // bug was integration_key and binding_for_key agreeing on a
            // spelling the definitions never use.
            let serialized = serde_json::to_value(&binding).unwrap();
            let kind = serialized
                .get("kind")
                .and_then(|kind| kind.as_str())
                .expect("binding serializes as a kind-tagged enum");
            assert_eq!(integration_key(&binding).adapter_id, kind);
            let key = integration_key(&binding);
            assert_eq!(
                binding_for_key(&key),
                Some(binding.clone()),
                "key {}/{} does not round-trip",
                key.adapter_id,
                key.target_id
            );
        }
    }

    #[test]
    fn binding_for_key_accepts_the_kebab_case_open_code_kind() {
        let key = IntegrationKey {
            adapter_id: "open-code".into(),
            target_id: WORKSPACE_TARGET_ID.into(),
        };
        assert_eq!(binding_for_key(&key), Some(IntegrationBinding::OpenCode));
    }
}
// Shared safety boundaries for workspace-scoped harness integrations.
// Tool handlers may only mutate a [`ValidatedWorkspaceTarget`] through a
// [`ConfigFileTransaction`]. The final revision check narrows, but cannot
// eliminate the cross-process race between checking a path and replacing it.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::definition::IntegrationBinding;

/// The only target currently supported by the compiled integration adapters.
/// The path is resolved by the adapter; it is never accepted from an HTTP
/// request or user configuration.
pub(crate) const WORKSPACE_TARGET_ID: &str = "workspace";

#[derive(Clone, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationKey {
    pub adapter_id: String,
    pub target_id: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationConsumer {
    pub harness_id: String,
    pub harness_name: String,
}

pub(crate) fn integration_key(binding: &IntegrationBinding) -> IntegrationKey {
    IntegrationKey {
        adapter_id: match binding {
            IntegrationBinding::Claude => "claude",
            IntegrationBinding::Codex => "codex",
            // Must match the binding's kebab-case serde `kind` in the harness
            // definitions: both Electron main and the renderer derive the
            // grouped integration key from `harness.integration.kind`, so an
            // adapter-id spelling that differs from the definition kind makes
            // the grouped routes 404 for that adapter.
            IntegrationBinding::OpenCode => "open-code",
            IntegrationBinding::Gemini => "gemini",
            IntegrationBinding::Copilot => "copilot",
            IntegrationBinding::Antigravity => "antigravity",
        }
        .into(),
        target_id: WORKSPACE_TARGET_ID.into(),
    }
}

pub(crate) fn binding_for_key(key: &IntegrationKey) -> Option<IntegrationBinding> {
    if key.target_id != WORKSPACE_TARGET_ID {
        return None;
    }
    Some(match key.adapter_id.as_str() {
        "claude" => IntegrationBinding::Claude,
        "codex" => IntegrationBinding::Codex,
        // "opencode" is the pre-fix spelling integration_key used to emit;
        // accept it so a cached older client key still resolves.
        "open-code" | "opencode" => IntegrationBinding::OpenCode,
        "gemini" => IntegrationBinding::Gemini,
        "copilot" => IntegrationBinding::Copilot,
        "antigravity" => IntegrationBinding::Antigravity,
        _ => return None,
    })
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IntegrationRegistration {
    Unsupported,
    Absent,
    Installed,
    Drifted,
    Error,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IntegrationOwnership {
    None,
    OrkWorks,
    Ambiguous,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IntegrationActivation {
    Active,
    NeedsTrust,
    Disabled,
    Unknown,
    NotApplicable,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum IntegrationCoverage {
    Full,
    Limited,
    None,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationStatus {
    pub harness_id: String,
    pub enabled: bool,
    pub tool_detected: bool,
    pub registration: IntegrationRegistration,
    pub ownership: IntegrationOwnership,
    pub activation: IntegrationActivation,
    pub coverage: IntegrationCoverage,
    pub diagnostics: Vec<IntegrationDiagnostic>,
    pub confirmation: Option<IntegrationConfirmation>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationDiagnostic {
    pub code: String,
    pub message: String,
    pub action: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IntegrationConfirmation {
    pub tool_name: String,
    pub workspace_label: String,
    pub coverage_summary: String,
    pub relative_paths: Vec<String>,
    pub executable_code_warning: bool,
}

impl IntegrationConfirmation {
    /// Builds renderer-safe confirmation content from code-owned labels and
    /// workspace-relative paths. Absolute paths and handler identifiers are
    /// deliberately excluded from the confirmation surface.
    pub(crate) fn new(
        tool_name: &str,
        workspace: &Path,
        coverage_summary: &str,
        relative_paths: &[&Path],
        executable_code_warning: bool,
    ) -> Result<Self, IntegrationError> {
        let mut paths = Vec::with_capacity(relative_paths.len());
        for relative in relative_paths {
            validate_relative_path(relative)?;
            paths.push(relative.to_string_lossy().into_owned());
        }
        Ok(Self {
            tool_name: sanitized_label(tool_name, "Coding tool"),
            workspace_label: workspace
                .file_name()
                .and_then(OsStr::to_str)
                .map(|label| sanitized_label(label, "Workspace"))
                .unwrap_or_else(|| "Workspace".into()),
            coverage_summary: sanitized_label(coverage_summary, "Integration change"),
            relative_paths: paths,
            executable_code_warning,
        })
    }
}

pub(crate) trait IntegrationHandler: Send + Sync {
    fn status(&self, ctx: &IntegrationContext<'_>) -> Result<IntegrationStatus, IntegrationError>;
    fn install(&self, ctx: &IntegrationContext<'_>) -> Result<IntegrationStatus, IntegrationError>;
    fn uninstall(
        &self,
        ctx: &IntegrationContext<'_>,
    ) -> Result<IntegrationStatus, IntegrationError>;

    /// Augments a launch only for the closed binding that owns the behavior.
    /// Generic session launch code never switches on harness IDs.
    fn augment_launch(
        &self,
        _command: &mut crate::harness::CommandSpec,
        _enabled: bool,
        _reporter: Option<&Path>,
    ) -> Result<(), IntegrationError> {
        Ok(())
    }

    fn launch_enabled(&self, _metadata_root: Option<&Path>) -> Result<bool, IntegrationError> {
        Ok(false)
    }

    fn prompt_attention_ready(&self, _ctx: &IntegrationContext<'_>) -> bool {
        false
    }
}

pub(crate) fn prompt_attention_hook_ready(
    binding: &IntegrationBinding,
    ctx: &IntegrationContext<'_>,
) -> bool {
    if !ctx.enabled
        || !matches!(
            binding,
            IntegrationBinding::Claude | IntegrationBinding::Copilot
        )
    {
        return false;
    }
    handler(binding).prompt_attention_ready(ctx)
}

pub(crate) fn handler(binding: &IntegrationBinding) -> &'static dyn IntegrationHandler {
    super::integrations::handler(binding)
}

pub(crate) struct IntegrationContext<'a> {
    pub workspace: &'a Path,
    /// Global metadata already scoped to this workspace. Integration handlers
    /// may use it for OrkWorks-owned preferences, never for repository files.
    pub workspace_metadata: Option<crate::metadata::IntegrationMetadata>,
    pub orkworks_root: &'a Path,
    pub enabled: bool,
    pub detected_tool: Option<&'a DetectedTool>,
    pub reporter_assets: &'a ReporterAssetResolver,
}

#[derive(Clone)]
pub(crate) struct DetectedTool {
    pub executable: PathBuf,
    pub version: Option<String>,
    pub compatible: bool,
}

#[derive(Clone)]
pub(crate) struct ReporterAssetResolver {
    pub source_dir: PathBuf,
    pub stable_dir: PathBuf,
}

pub(crate) fn default_reporter_path() -> Option<PathBuf> {
    crate::workspace_runtime::worktree_and_reporter_home().map(|home| {
        home.join(".orkworks")
            .join("hook-scripts")
            .join(crate::harness::integrations::ReporterPlatform::current().asset_name())
    })
}

impl ReporterAssetResolver {
    pub(crate) fn stable_path(&self, asset_name: &str) -> Result<PathBuf, IntegrationError> {
        if !is_safe_asset_name(asset_name) {
            return Err(IntegrationError::UnsafeTarget {
                code: "invalid_asset_name",
                message: "Reporter asset name must be a single relative file name.".into(),
            });
        }
        Ok(self.stable_dir.join(asset_name))
    }

    // Ship the optional Claude comparison hook with the sidecar so existing
    // installations retain byte-identical shared notification reporters.
    fn source_bytes(&self, asset_name: &str) -> std::io::Result<Vec<u8>> {
        match asset_name {
            "report-claude-jobs.py" => {
                Ok(include_bytes!("../../scripts/report-claude-jobs.py").to_vec())
            }
            "report-claude-clear-end.sh" => {
                Ok(include_bytes!("../../scripts/report-claude-clear-end.sh").to_vec())
            }
            "report-claude-clear-end.ps1" => {
                Ok(include_bytes!("../../scripts/report-claude-clear-end.ps1").to_vec())
            }
            _ => fs::read(self.source_dir.join(asset_name)),
        }
    }

    /// Copies a code-owned reporter asset to the stable OrkWorks directory.
    ///
    /// Asset names must be a single safe file name; tool handlers cannot use
    /// this resolver to choose arbitrary source or destination paths.
    pub(crate) fn reconcile(&self, asset_name: &str) -> Result<PathBuf, IntegrationError> {
        self.stable_path(asset_name)?;
        let bytes = self.source_bytes(asset_name)?;
        fs::create_dir_all(&self.stable_dir)?;
        let destination = self.stable_path(asset_name)?;
        if fs::read(&destination).ok().as_deref() != Some(bytes.as_slice()) {
            write_new_file_atomically(&destination, &bytes)?;
        }
        // Reporter scripts are invoked directly (not via `sh script`), so the
        // stable copy must carry the executable bit. `write_new_file_atomically`
        // is shared with config-backup writes (`backup_path`, above) that must
        // NOT be executable, so this is set here rather than in that helper.
        // Only the owner-execute bit is added — not 0o755 — so this never
        // broadens group/other permissions beyond what the file already had.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&destination)?.permissions();
            perms.set_mode(perms.mode() | 0o100);
            fs::set_permissions(&destination, perms)?;
        }
        Ok(destination)
    }

    pub(crate) fn is_current(&self, asset_name: &str) -> Result<bool, IntegrationError> {
        self.stable_path(asset_name)?;
        let destination = self.stable_path(asset_name)?;
        let source_bytes = self.source_bytes(asset_name)?;
        Ok(fs::read(destination).ok().as_deref() == Some(source_bytes.as_slice()))
    }
}

#[derive(Debug)]
pub(crate) enum IntegrationError {
    NoWorkspace,
    UnsafeTarget { code: &'static str, message: String },
    InvalidConfig(String),
    OwnershipAmbiguous,
    LaunchConflict,
    RevisionChanged,
    Io(std::io::Error),
}

impl IntegrationError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::NoWorkspace => "no_workspace",
            Self::UnsafeTarget { code, .. } => code,
            Self::InvalidConfig(_) => "invalid_config",
            Self::OwnershipAmbiguous => "ownership_ambiguous",
            Self::LaunchConflict => "launch_conflict",
            Self::RevisionChanged => "revision_changed",
            Self::Io(_) => "io_error",
        }
    }
}

impl std::fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoWorkspace => write!(f, "Open a workspace first."),
            Self::UnsafeTarget { message, .. } => write!(f, "{message}"),
            Self::InvalidConfig(message) => write!(f, "{message}"),
            Self::OwnershipAmbiguous => write!(
                f,
                "This integration's config entry doesn't match what OrkWorks installed; resolve it manually."
            ),
            Self::LaunchConflict => write!(f, "Unexpected launch conflict."),
            Self::RevisionChanged => write!(f, "Configuration changed; retry the request."),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl From<std::io::Error> for IntegrationError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Debug)]
struct WorkspaceIdentity {
    canonical_root: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl WorkspaceIdentity {
    fn capture(workspace: &Path) -> Result<Self, IntegrationError> {
        let canonical_root = fs::canonicalize(workspace).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                IntegrationError::NoWorkspace
            } else {
                IntegrationError::Io(error)
            }
        })?;
        let metadata = fs::metadata(&canonical_root)?;
        if !metadata.is_dir() {
            return Err(IntegrationError::NoWorkspace);
        }
        Ok(Self {
            canonical_root,
            #[cfg(unix)]
            device: std::os::unix::fs::MetadataExt::dev(&metadata),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(&metadata),
        })
    }

    fn still_matches(&self, lexical_root: &Path) -> Result<(), IntegrationError> {
        let current = Self::capture(lexical_root)?;
        if current.canonical_root != self.canonical_root || {
            #[cfg(unix)]
            {
                current.device != self.device || current.inode != self.inode
            }
            #[cfg(not(unix))]
            {
                false
            }
        } {
            return Err(IntegrationError::UnsafeTarget {
                code: "workspace_changed",
                message:
                    "Workspace identity changed before integration configuration could be replaced."
                        .into(),
            });
        }
        Ok(())
    }
}

/// A workspace-relative path which was canonically confined at validation time.
#[derive(Clone, Debug)]
pub(crate) struct ValidatedWorkspaceTarget {
    lexical_workspace: PathBuf,
    identity: WorkspaceIdentity,
    relative: PathBuf,
    target: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GitTargetState {
    Tracked,
    IgnoredUntracked,
    UnignoredUntracked,
}

impl ValidatedWorkspaceTarget {
    pub(crate) fn new(workspace: &Path, relative: &Path) -> Result<Self, IntegrationError> {
        validate_relative_path(relative)?;
        let identity = WorkspaceIdentity::capture(workspace)?;
        let target = identity.canonical_root.join(relative);
        ensure_existing_ancestor_is_confined(&identity.canonical_root, &target)?;
        Ok(Self {
            lexical_workspace: workspace.to_path_buf(),
            identity,
            relative: relative.to_path_buf(),
            target,
        })
    }

    pub(crate) fn require_local_or_ignored_untracked(&self) -> Result<(), IntegrationError> {
        self.require_confined_git_target(false)
    }

    /// Codex-only relaxation: unlike Claude/Gemini/Copilot, Codex has no
    /// separate local-only hooks file, so a git-tracked `.codex/hooks.json`
    /// is an expected APM-managed-repo shape, not a misconfiguration (ADR
    /// 0036, issue #276). Safe only because the caller must write a
    /// `$HOME`-relative, machine-independent command
    /// (`portable_reporter_invocation`) rather than an absolute per-machine
    /// path. An untracked-and-unignored target is still refused, exactly as
    /// for every other integration — only the tracked case widens.
    pub(crate) fn require_tracked_or_ignored_untracked(&self) -> Result<(), IntegrationError> {
        self.require_confined_git_target(true)
    }

    pub(crate) fn git_target_state(&self) -> Result<GitTargetState, IntegrationError> {
        self.revalidate()?;
        let repository = git2::Repository::discover(&self.identity.canonical_root).map_err(|_| {
            IntegrationError::UnsafeTarget {
                code: "not_git_workspace",
                message: "Workspace integration files require a Git workspace so tracked files are never edited.".into(),
            }
        })?;
        let workdir = repository
            .workdir()
            .ok_or_else(|| IntegrationError::UnsafeTarget {
                code: "not_git_workspace",
                message: "Bare repositories cannot contain workspace integration files.".into(),
            })?;
        if fs::canonicalize(workdir)? != self.identity.canonical_root {
            return Err(IntegrationError::UnsafeTarget {
                code: "workspace_repository_mismatch",
                message: "Workspace root does not match the Git worktree root.".into(),
            });
        }
        let index = repository
            .index()
            .map_err(|error| IntegrationError::InvalidConfig(error.message().into()))?;
        if index.get_path(&self.relative, 0).is_some() {
            return Ok(GitTargetState::Tracked);
        }
        if repository
            .status_should_ignore(&self.relative)
            .map_err(|error| IntegrationError::InvalidConfig(error.message().into()))?
        {
            Ok(GitTargetState::IgnoredUntracked)
        } else {
            Ok(GitTargetState::UnignoredUntracked)
        }
    }

    fn require_confined_git_target(&self, allow_tracked: bool) -> Result<(), IntegrationError> {
        match self.git_target_state()? {
            GitTargetState::Tracked if allow_tracked => Ok(()),
            GitTargetState::Tracked => Err(IntegrationError::UnsafeTarget {
                code: "tracked_target",
                message: "Integration configuration is tracked by Git and will not be edited automatically.".into(),
            }),
            GitTargetState::IgnoredUntracked => Ok(()),
            GitTargetState::UnignoredUntracked => Err(IntegrationError::UnsafeTarget {
                code: "not_ignored_target",
                message: "Integration configuration is not ignored by Git and will not be edited automatically.".into(),
            }),
        }
    }

    pub(crate) fn relative_path(&self) -> &Path {
        &self.relative
    }

    fn revalidate(&self) -> Result<(), IntegrationError> {
        self.identity.still_matches(&self.lexical_workspace)?;
        ensure_existing_ancestor_is_confined(&self.identity.canonical_root, &self.target)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileRevision {
    hash: Option<[u8; 32]>,
    len: Option<u64>,
    modified: Option<SystemTime>,
}

impl FileRevision {
    fn read(path: &Path) -> Result<(Self, Vec<u8>), IntegrationError> {
        match fs::read(path) {
            Ok(bytes) => {
                let metadata = fs::metadata(path)?;
                Ok((
                    Self {
                        hash: Some(Sha256::digest(&bytes).into()),
                        len: Some(metadata.len()),
                        modified: metadata.modified().ok(),
                    },
                    bytes,
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((
                Self {
                    hash: None,
                    len: None,
                    modified: None,
                },
                Vec::new(),
            )),
            Err(error) => Err(error.into()),
        }
    }
}

/// A write transaction which only publishes after final containment and
/// optimistic revision checks. Missing parents are created one component at a
/// time with no-follow inspection and are rechecked after creation. A process
/// can still change the workspace or target after the final check and before
/// publication, so this is not portable CAS semantics.
pub(crate) struct ConfigFileTransaction {
    target: ValidatedWorkspaceTarget,
    original: FileRevision,
    current_bytes: Vec<u8>,
    retain_backup: bool,
    replace: fn(&Path, &Path, bool) -> std::io::Result<()>,
    #[cfg(test)]
    before_parent_create: Option<Box<dyn Fn(&Path) + Send + Sync>>,
    #[cfg(test)]
    before_replace: Option<fn(&Path)>,
}

impl ConfigFileTransaction {
    pub(crate) fn open(target: ValidatedWorkspaceTarget) -> Result<Self, IntegrationError> {
        target.revalidate()?;
        let (original, current_bytes) = FileRevision::read(&target.target)?;
        Ok(Self {
            target,
            original,
            current_bytes,
            retain_backup: false,
            replace: atomic_replace,
            #[cfg(test)]
            before_parent_create: None,
            #[cfg(test)]
            before_replace: None,
        })
    }

    pub(crate) fn current_bytes(&self) -> &[u8] {
        &self.current_bytes
    }

    /// Enables a same-directory recovery copy for an eligible local-only file.
    pub(crate) fn retain_recoverable_backup(mut self) -> Self {
        self.retain_backup = true;
        self
    }

    #[cfg(test)]
    fn with_before_replace(mut self, callback: fn(&Path)) -> Self {
        self.before_replace = Some(callback);
        self
    }

    #[cfg(test)]
    fn with_before_parent_create(
        mut self,
        callback: impl Fn(&Path) + Send + Sync + 'static,
    ) -> Self {
        self.before_parent_create = Some(Box::new(callback));
        self
    }

    #[cfg(test)]
    fn with_replace(mut self, replace: fn(&Path, &Path, bool) -> std::io::Result<()>) -> Self {
        self.replace = replace;
        self
    }

    /// Deletes the target after the same confinement and optimistic revision
    /// checks as [`commit`](Self::commit), instead of writing a replacement.
    /// For handlers whose owned content is a whole file (not a fragment
    /// merged into a shared document), presence of the file *is* the
    /// installed state, so uninstall must remove it rather than merely
    /// rewrite it. Idempotent: an already-absent target is a no-op success.
    pub(crate) fn commit_removal(self) -> Result<(), IntegrationError> {
        self.target.revalidate()?;
        if self.original.hash.is_none() {
            return Ok(());
        }
        let (current, _) = FileRevision::read(&self.target.target)?;
        if current != self.original {
            return Err(IntegrationError::RevisionChanged);
        }
        match fs::remove_file(&self.target.target) {
            Ok(()) => {
                #[cfg(not(windows))]
                sync_parent_directory_best_effort(self.target.target.parent());
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn commit(self, replacement: &[u8]) -> Result<(), IntegrationError> {
        self.target.revalidate()?;
        let parent = self
            .target
            .target
            .parent()
            .ok_or_else(|| IntegrationError::UnsafeTarget {
                code: "invalid_target",
                message: "Integration target has no parent directory.".into(),
            })?;
        #[cfg(test)]
        if let Some(callback) = &self.before_parent_create {
            callback(parent);
        }
        create_confined_parent(&self.target.identity.canonical_root, parent)?;
        self.target.revalidate()?;
        let temporary = temporary_path(&self.target.target);
        let result = (|| -> Result<(), IntegrationError> {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            file.write_all(replacement)?;
            file.flush()?;
            file.sync_all()?;
            drop(file);

            #[cfg(test)]
            if let Some(callback) = self.before_replace {
                callback(&self.target.target);
            }
            self.target.revalidate()?;
            let (current, _) = FileRevision::read(&self.target.target)?;
            if current != self.original {
                return Err(IntegrationError::RevisionChanged);
            }
            if self.retain_backup && self.original.hash.is_some() {
                write_new_file_atomically(&backup_path(&self.target.target), &self.current_bytes)?;
            }
            (self.replace)(
                &temporary,
                &self.target.target,
                self.original.hash.is_some(),
            )?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }
}

pub(crate) fn atomic_replace(
    source: &Path,
    target: &Path,
    target_existed: bool,
) -> std::io::Result<()> {
    #[cfg(not(windows))]
    {
        let _ = target_existed;
        fs::rename(source, target)?;
        sync_parent_directory_best_effort(target.parent());
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, ReplaceFileW, MOVEFILE_WRITE_THROUGH,
        };

        let source = wide_path(source.as_os_str());
        let target = wide_path(target.as_os_str());
        // SAFETY: both buffers are nul-terminated UTF-16 paths and remain
        // alive for the duration of the Windows API call.
        let result = unsafe {
            if target_existed {
                // SAFETY: source and target are nul-terminated UTF-16 paths;
                // optional backup/exclude/reserved pointers are null as
                // documented by ReplaceFileW and remain valid for this call.
                ReplaceFileW(
                    target.as_ptr(),
                    source.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } else {
                // SAFETY: source and target are nul-terminated UTF-16 paths
                // that remain valid for this call. Omitting REPLACE_EXISTING
                // refuses to clobber a target created after the final check.
                MoveFileExW(source.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH)
            }
        };
        if result == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(not(windows))]
fn sync_parent_directory_best_effort(parent: Option<&Path>) {
    let Some(parent) = parent else {
        return;
    };
    // A successful rename has already published the file. Directory sync is a
    // durability improvement only; filesystems that reject directory sync
    // must not make a successful replacement appear to have failed.
    let _ = File::open(parent).and_then(|directory| directory.sync_all());
}

#[cfg(windows)]
fn wide_path(path: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.encode_wide().chain(std::iter::once(0)).collect()
}

fn validate_relative_path(relative: &Path) -> Result<(), IntegrationError> {
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(IntegrationError::UnsafeTarget {
            code: "invalid_relative_path",
            message: "Integration configuration path must be a non-empty relative path without parent traversal.".into(),
        });
    }
    Ok(())
}

fn ensure_existing_ancestor_is_confined(
    root: &Path,
    target: &Path,
) -> Result<(), IntegrationError> {
    let mut ancestor = target;
    while !ancestor.exists() {
        ancestor = ancestor
            .parent()
            .ok_or_else(|| IntegrationError::UnsafeTarget {
                code: "workspace_escape",
                message: "Integration target has no existing ancestor inside the workspace.".into(),
            })?;
    }
    let canonical = fs::canonicalize(ancestor)?;
    if !canonical.starts_with(root) {
        return Err(IntegrationError::UnsafeTarget {
            code: "workspace_escape",
            message: "Integration target resolves outside the workspace.".into(),
        });
    }
    Ok(())
}

fn create_confined_parent(root: &Path, parent: &Path) -> Result<(), IntegrationError> {
    let relative = parent
        .strip_prefix(root)
        .map_err(|_| IntegrationError::UnsafeTarget {
            code: "workspace_escape",
            message: "Integration parent directory is outside the workspace.".into(),
        })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(component) = component else {
            return Err(IntegrationError::UnsafeTarget {
                code: "workspace_escape",
                message: "Integration parent directory is not safely contained in the workspace."
                    .into(),
            });
        };
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => ensure_confined_directory(root, &current, &metadata)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(&current) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error.into()),
                }
                let metadata = fs::symlink_metadata(&current)?;
                ensure_confined_directory(root, &current, &metadata)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn ensure_confined_directory(
    root: &Path,
    directory: &Path,
    metadata: &fs::Metadata,
) -> Result<(), IntegrationError> {
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(IntegrationError::UnsafeTarget {
            code: "workspace_escape",
            message: "Integration parent directory is a link or non-directory.".into(),
        });
    }
    if !fs::canonicalize(directory)?.starts_with(root) {
        return Err(IntegrationError::UnsafeTarget {
            code: "workspace_escape",
            message: "Integration parent directory resolves outside the workspace.".into(),
        });
    }
    Ok(())
}

fn temporary_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .unwrap_or_else(|| OsStr::new("integration"));
    target.with_file_name(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        uuid::Uuid::new_v4()
    ))
}

fn backup_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .unwrap_or_else(|| OsStr::new("integration"));
    target.with_file_name(format!(".{}.orkworks-backup", name.to_string_lossy()))
}

fn is_safe_asset_name(asset_name: &str) -> bool {
    let path = Path::new(asset_name);
    path.components().count() == 1 && matches!(path.components().next(), Some(Component::Normal(_)))
}

fn sanitized_label(value: &str, fallback: &str) -> String {
    let label: String = value
        .chars()
        .filter(|character| !character.is_control() && *character != '/' && *character != '\\')
        .take(120)
        .collect();
    let label = label.trim();
    if label.is_empty() {
        fallback.into()
    } else {
        label.into()
    }
}

/// Parses an integration configuration as an object, preserving unrelated
/// keys for a handler to merge without accepting malformed document shapes.
pub(crate) fn parse_json_object(
    bytes: &[u8],
) -> Result<serde_json::Map<String, serde_json::Value>, IntegrationError> {
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| IntegrationError::InvalidConfig(error.to_string()))?;
    value.as_object().cloned().ok_or_else(|| {
        IntegrationError::InvalidConfig("Integration configuration must be a JSON object.".into())
    })
}

/// Classifies a handler-owned JSON fragment by its exact OrkWorks marker.
/// A different OrkWorks integration marker is ambiguous and must not be
/// removed by the calling handler.
pub(crate) fn json_ownership(value: &serde_json::Value, marker: &str) -> IntegrationOwnership {
    let Some(actual) = value.get("marker").and_then(serde_json::Value::as_str) else {
        return IntegrationOwnership::None;
    };
    if actual == marker {
        IntegrationOwnership::OrkWorks
    } else if actual.starts_with("orkworks:harness-integration:") {
        IntegrationOwnership::Ambiguous
    } else {
        IntegrationOwnership::None
    }
}

fn write_new_file_atomically(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let temporary = temporary_path(path);
    let result = (|| -> std::io::Result<()> {
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(contents)?;
        file.flush()?;
        file.sync_all()?;
        // Windows ReplaceFileW cannot replace from a file still open for writing.
        drop(file);
        let target_existed = fs::symlink_metadata(path).map(|_| true).or_else(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Ok(false)
            } else {
                Err(error)
            }
        })?;
        atomic_replace(&temporary, path, target_existed)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
