//! Private offline coordinated workspace backup, inert validation, isolated
//! same-version restore, damaged-destination preservation-only capture, and
//! durable `restore-fence.json` replacement (ADR 0103 / #1250).
//!
//! Strictly offline/private qualification. No production startup wiring,
//! live-user mutation, automatic retention, or process/native-resume adoption
//! belongs here.

use super::activation::{
    decode_activation_marker_accepting_v3_or_v4, inspect_workspace_storage_format,
    is_canonical_uuid, is_sha256_hex, read_regular_bounded_file, remove_if_present_no_follow,
    revalidate_lease_and_root, validate_retained_import_record, verify_lease_and_root,
    write_regular_file_synced, ActivationError, RetainedImportRecord, WorkspaceStorageInspection,
    ACTIVATION_MARKER_FILE, ACTIVATION_MARKER_TMP_FILE, FINAL_DATABASE_FILE, IMPORT_MANIFEST_FILE,
    MAX_ACTIVATION_MARKER_BYTES, MAX_RETAINED_MANIFEST_BYTES, RESTORE_FENCE_FILE,
    RESTORE_FENCE_TMP_FILE, SESSION_STORE_DIR,
};
use super::org_parity::{
    compute_transfer_fences_digest, is_valid_rfc3339_timestamp, SchemaV3ParityStore,
    ORDINARY_ORG_PARITY_SCHEMA_V3, ORDINARY_ORG_PARITY_SCHEMA_VERSION,
};
use super::org_parity_protection::precheck_sqlite_file_accepting_v3_or_v4;
use super::org_parity_staging::{
    compute_organization_digest, hash_file_streaming_with_prefix, is_safe_relative_path,
    BackupError as StagingBackupError, InventoryFileEntry, MAX_HANDOVER_BYTES,
};
use super::StoreError;
use crate::durable_file;
use crate::http::quota_handlers::{is_claude_quota_staging_filename, CLAUDE_QUOTA_FILENAME};
use crate::session_archive::{decode_organization_record_bytes, is_valid_session_id};
use crate::taskmaster::brain_analysis_store::BRAIN_ANALYSIS_FILENAME;
use crate::workspace_runtime::{ensure_single_link_regular_file, WorkspaceLease};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

pub(crate) const WORKSPACE_BACKUP_BUNDLE_VERSION: &str = "orkworks.workspace-backup.v1";
pub(crate) const RESTORE_FENCE_VERSION: u32 = 1;
const CODEX_HOOK_OBSERVATION_FILE: &str = "codex-hook-observation.json";
const ORIGIN_FILE: &str = "origin.json";
const IMAGE_STORE_LOCK_REL: &str = "session-images/.lock";
const ROLLUP_TRANSACTION_DIR: &str = ".rollup-transactions";
const MAX_HOOK_OBSERVATION_BYTES: u64 = 16 * 1024;
pub(crate) const BUNDLE_MANIFEST_FILE: &str = "manifest.json";
pub(crate) const BUNDLE_SEAL_FILE: &str = "seal.json";
pub(crate) const BUNDLE_OBJECTS_DIR: &str = "objects";
pub(crate) const MAX_BACKUP_MANIFEST_BYTES: u64 = MAX_RETAINED_MANIFEST_BYTES;
pub(crate) const MAX_BACKUP_SEAL_BYTES: u64 = 16 * 1024;
pub(crate) const MAX_RESTORE_FENCE_BYTES: u64 = 16 * 1024;

pub(crate) const EXTERNAL_EXCLUSION_CLASSES: [&str; 3] = [
    "global_tool_settings",
    "native_conversations",
    "repository_and_worktree_content",
];

const OPTIONAL_DURABLE_NAMESPACES: [&str; 7] = [
    "events",
    "session-images",
    "recommendations",
    "workflow-observations",
    "branch-documents",
    "capacity",
    "skills",
];

const KNOWN_DURABLE_DIRS: [&str; 10] = [
    SESSION_STORE_DIR,
    "sessions",
    "session-state",
    "events",
    "session-images",
    "recommendations",
    "workflow-observations",
    "branch-documents",
    "capacity",
    "skills",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum BackupPurpose {
    #[serde(rename = "recoverable-workspace")]
    RecoverableWorkspace,
    #[serde(rename = "retained-evidence")]
    RetainedEvidence,
    #[serde(rename = "preservation-only")]
    PreservationOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ExclusionReason {
    Lock,
    RuntimeCredential,
    TransientRelay,
    ProcessHandle,
    ActionGrant,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BackupExclusionEntry {
    pub(crate) relative_path: String,
    pub(crate) reason: ExclusionReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum BackupIssueDisposition {
    ExcludeOnly,
    ReportedAbsence,
    RetainedEvidence,
    Block,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BackupIssue {
    pub(crate) relative_path: String,
    pub(crate) code: String,
    pub(crate) disposition: BackupIssueDisposition,
    pub(crate) detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum BackupFormatSummary {
    LegacyFormat1 {
        #[serde(rename = "sessionFiles")]
        session_files: usize,
        #[serde(rename = "organizationFiles")]
        organization_files: usize,
    },
    Format2Sqlite {
        #[serde(rename = "schemaVersion")]
        schema_version: i64,
        epoch: String,
        generation: i64,
        #[serde(rename = "importDigest")]
        import_digest: String,
        #[serde(rename = "totalSessions")]
        total_sessions: usize,
        #[serde(rename = "organizationCount")]
        organization_count: usize,
        #[serde(rename = "deletionJobCount")]
        deletion_job_count: usize,
        #[serde(rename = "organizationDigest")]
        organization_digest: String,
        #[serde(
            rename = "transferFenceCount",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        transfer_fence_count: Option<usize>,
        #[serde(
            rename = "transferFencesDigest",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        transfer_fences_digest: Option<String>,
    },
    Unresolved {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkspaceBackupManifest {
    pub(crate) bundle_version: String,
    pub(crate) attempt_id: String,
    pub(crate) purpose: BackupPurpose,
    pub(crate) workspace: String,
    pub(crate) format: BackupFormatSummary,
    #[serde(default)]
    pub(crate) directories: Vec<String>,
    pub(crate) entries: Vec<InventoryFileEntry>,
    pub(crate) exclusions: Vec<BackupExclusionEntry>,
    pub(crate) external_exclusions: Vec<String>,
    pub(crate) missing_optional_namespaces: Vec<String>,
    pub(crate) issues: Vec<BackupIssue>,
    pub(crate) total_object_bytes: u64,
    pub(crate) action_grants_restorable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkspaceBackupSeal {
    pub(crate) bundle_version: String,
    pub(crate) attempt_id: String,
    pub(crate) purpose: BackupPurpose,
    pub(crate) workspace: String,
    pub(crate) manifest_bytes: u64,
    pub(crate) manifest_sha256: String,
    pub(crate) entry_count: usize,
    pub(crate) total_object_bytes: u64,
    pub(crate) sealed_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RestoreFenceRecord {
    pub(crate) fence_version: u32,
    pub(crate) attempt_id: String,
    pub(crate) workspace: String,
    pub(crate) backup_attempt_id: String,
    pub(crate) backup_seal_sha256: String,
    pub(crate) preservation_attempt_id: String,
    pub(crate) preservation_seal_sha256: String,
    pub(crate) started_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedWorkspaceBackup {
    pub(crate) bundle_dir: PathBuf,
    pub(crate) manifest: WorkspaceBackupManifest,
    pub(crate) seal: WorkspaceBackupSeal,
    pub(crate) seal_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IsolatedWorkspaceRestore {
    pub(crate) manifest: WorkspaceBackupManifest,
    pub(crate) seal: WorkspaceBackupSeal,
    pub(crate) restored_root: PathBuf,
    pub(crate) restored_files: usize,
    pub(crate) inspection: WorkspaceStorageInspection,
    pub(crate) action_grants_restored: bool,
    pub(crate) live_runtime_authority_granted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplacedWorkspaceRestore {
    pub(crate) selected_backup: ValidatedWorkspaceBackup,
    pub(crate) preservation_backup: ValidatedWorkspaceBackup,
    pub(crate) restored_files: usize,
    pub(crate) inspection: WorkspaceStorageInspection,
    pub(crate) action_grants_restored: bool,
    pub(crate) live_runtime_authority_granted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureBoundary {
    AfterCopyBeforeDriftRecheck,
    BeforeSeal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceBoundary {
    AfterPreservationBeforeFence,
    AfterFenceTempBeforePublish,
    AfterFenceBeforeReplace,
    DuringReplacementBeforeMarker,
    AfterReplaceBeforeFenceRelease,
}

#[derive(Debug)]
pub(crate) enum WorkspaceBackupError {
    InvalidArgument(String),
    LeaseMismatch(String),
    UnsafeFilesystemEntry(String),
    UnexpectedWorkspaceEntry(String),
    UnsettledState(String),
    SourceDrift { changed_paths: Vec<String> },
    InvalidPurpose(String),
    UnsupportedVersion(String),
    WorkspaceMismatch(String),
    MissingSeal(String),
    CorruptBundle(String),
    Conflict(String),
    CaptureFault(CaptureBoundary),
    ReplaceFault(ReplaceBoundary),
    Store(StoreError),
    Io(io::Error),
}

impl From<StoreError> for WorkspaceBackupError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::Unsupported => {
                Self::UnsupportedVersion("unsupported schema version".into())
            }
            StoreError::Corrupt => Self::CorruptBundle("corrupt schema-3 store".into()),
            StoreError::Conflict => {
                Self::WorkspaceMismatch("store workspace or state conflict".into())
            }
            other => Self::Store(other),
        }
    }
}

impl From<StagingBackupError> for WorkspaceBackupError {
    fn from(err: StagingBackupError) -> Self {
        match err {
            StagingBackupError::UnsupportedSchema(msg) => Self::UnsupportedVersion(msg),
            StagingBackupError::InvalidManifest(msg) | StagingBackupError::CorruptBackup(msg) => {
                Self::CorruptBundle(msg)
            }
            StagingBackupError::Conflict(msg) => Self::Conflict(msg),
            StagingBackupError::Store(err) => Self::from(err),
            StagingBackupError::Io(err) => Self::Io(err),
        }
    }
}

impl From<ActivationError> for WorkspaceBackupError {
    fn from(err: ActivationError) -> Self {
        match err {
            ActivationError::LeaseMismatch(msg) => Self::LeaseMismatch(msg),
            ActivationError::InvalidMarker(msg) => Self::CorruptBundle(msg),
            ActivationError::Store(err) => Self::from(err),
            ActivationError::Io(err) => Self::Io(err),
            other => Self::CorruptBundle(format!("{other:?}")),
        }
    }
}

impl From<io::Error> for WorkspaceBackupError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

struct RemoveDirOnDrop(Option<PathBuf>);

impl RemoveDirOnDrop {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for RemoveDirOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn resolve_non_symlink_logical_path(
    path: &Path,
) -> std::result::Result<PathBuf, WorkspaceBackupError> {
    if path.as_os_str().is_empty() {
        return Err(WorkspaceBackupError::InvalidArgument(
            "path must not be empty".into(),
        ));
    }
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(WorkspaceBackupError::InvalidArgument(format!(
                "path must not contain parent traversal: {}",
                path.display()
            )));
        }
    }
    // Walk ancestors until we find an existing path to canonicalize, while rejecting symlinks
    // on the target itself.
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "path must not be a symlink: {}",
                path.display()
            )));
        }
        return std::fs::canonicalize(path).map_err(WorkspaceBackupError::Io);
    }
    let mut existing = path.to_path_buf();
    let mut suffix = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(WorkspaceBackupError::InvalidArgument(format!(
                "unable to resolve ancestor for {}",
                path.display()
            )));
        };
        suffix.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            return Err(WorkspaceBackupError::InvalidArgument(format!(
                "unable to resolve parent for {}",
                path.display()
            )));
        };
        existing = if parent.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            parent.to_path_buf()
        };
    }
    let meta = std::fs::symlink_metadata(&existing)?;
    if meta.file_type().is_symlink() {
        return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
            "ancestor directory must not be a symlink: {}",
            existing.display()
        )));
    }
    let mut resolved = std::fs::canonicalize(&existing)?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn ensure_disjoint_paths(
    left: &Path,
    right: &Path,
    label: &str,
) -> std::result::Result<(), WorkspaceBackupError> {
    let left = resolve_non_symlink_logical_path(left)?;
    let right = resolve_non_symlink_logical_path(right)?;
    if left == right || left.starts_with(&right) || right.starts_with(&left) {
        return Err(WorkspaceBackupError::Conflict(format!(
            "{label} paths must be disjoint"
        )));
    }
    Ok(())
}

/// Top-level files a complete backup carries. An unknown name stops the capture
/// instead of being left out.
fn is_workspace_owned_file(name: &str) -> bool {
    matches!(
        name,
        ACTIVATION_MARKER_FILE
            | "workspace.json"
            | CODEX_HOOK_OBSERVATION_FILE
            | ORIGIN_FILE
            | BRAIN_ANALYSIS_FILENAME
            | CLAUDE_QUOTA_FILENAME
    )
}

fn classify_excluded_name(name: &str, inside_durable_dir: bool) -> Option<ExclusionReason> {
    let lower = name.to_ascii_lowercase();
    if name == ".sidecar.lock" || lower.ends_with(".lock") {
        return Some(ExclusionReason::Lock);
    }
    if lower.ends_with(".pid") || lower.ends_with(".sock") || lower.ends_with(".socket") {
        return Some(ExclusionReason::ProcessHandle);
    }
    if inside_durable_dir
        && (lower.ends_with(".ndjson")
            || lower.ends_with(".terminal")
            || lower.ends_with(".terminal-size")
            || lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".json"))
    {
        // Only treat explicit grant/credential/secret/relay filenames as excluded inside durable
        // directories when they are not ordinary session-ID-named files.
        if lower == "action-grants.json"
            || lower == "action_grants.json"
            || lower == "credentials.json"
            || lower == "runtime-credentials.json"
        {
            return Some(if lower.contains("grant") {
                ExclusionReason::ActionGrant
            } else {
                ExclusionReason::RuntimeCredential
            });
        }
        return None;
    }
    if lower.contains("action-grant") || lower.contains("action_grant") {
        return Some(ExclusionReason::ActionGrant);
    }
    if !inside_durable_dir && is_claude_quota_staging_filename(name) {
        return Some(ExclusionReason::TransientRelay);
    }
    if lower.contains("relay") || lower.contains("mailbox") {
        return Some(ExclusionReason::TransientRelay);
    }
    if lower.starts_with(".env")
        || lower.contains("credential")
        || lower.contains("secret")
        || lower.contains("token")
    {
        return Some(ExclusionReason::RuntimeCredential);
    }
    None
}

fn ensure_dir_all_with_privacy(dir: &Path, private_root: Option<&Path>) -> io::Result<()> {
    let Some(priv_root) = private_root else {
        return std::fs::create_dir_all(dir);
    };
    if !dir.starts_with(priv_root) {
        return std::fs::create_dir_all(dir);
    }
    if let Some(parent) = priv_root.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let rel = dir
        .strip_prefix(priv_root)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
    let mut current = priv_root.to_path_buf();
    create_or_enforce_private_dir(&current)?;
    for comp in rel.components() {
        current.push(comp);
        create_or_enforce_private_dir(&current)?;
    }
    Ok(())
}

fn create_private_dir_exclusive(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        std::fs::DirBuilder::new().mode(0o700).create(path)?;
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)?;
        if !dir.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "private directory target is not a regular directory",
            ));
        }
        dir.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir(path)
    }
}

fn create_or_enforce_private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        // Open with O_NOFOLLOW | O_DIRECTORY and fchmod on the open descriptor to avoid any
        // symlink-swap TOCTOU between metadata checks and permission enforcement.
        let dir = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)?;
        if !dir.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "private directory target is not a regular directory",
            ));
        }
        dir.set_permissions(std::fs::Permissions::from_mode(0o700))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

fn write_private_file_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "private file target is not a regular file",
            ));
        }
        file.write_all(bytes)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.sync_all()?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        write_regular_file_synced(path, bytes)
    }
}

fn copy_file_single_link_synced(
    src: &Path,
    dst: &Path,
    private_root: Option<&Path>,
) -> std::result::Result<(u64, String), WorkspaceBackupError> {
    let src_meta = std::fs::symlink_metadata(src)?;
    if src_meta.file_type().is_symlink() || !src_meta.is_file() {
        return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
            "source path is not a regular non-symlink file: {}",
            src.display()
        )));
    }
    ensure_single_link_regular_file(src).map_err(|err| {
        WorkspaceBackupError::UnsafeFilesystemEntry(format!(
            "source path failed single-link check ({}): {err}",
            src.display()
        ))
    })?;
    if let Some(parent) = dst.parent() {
        ensure_dir_all_with_privacy(parent, private_root)?;
    }
    let enforce_private_file = private_root.is_some_and(|root| dst.starts_with(root));

    #[cfg(unix)]
    let mut reader = {
        use std::os::unix::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(src)?;
        if !f.metadata()?.is_file() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "source path is not a regular file: {}",
                src.display()
            )));
        }
        f
    };
    #[cfg(not(unix))]
    let mut reader = durable_file::open_metadata_file(src)?;

    #[cfg(unix)]
    let mut writer = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        if enforce_private_file {
            opts.mode(0o600);
        }
        opts.open(dst)?
    };
    #[cfg(not(unix))]
    let mut writer = {
        let _ = enforce_private_file;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)?
    };

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        writer.write_all(&buf[..read])?;
        hasher.update(&buf[..read]);
        total = total.checked_add(read as u64).ok_or_else(|| {
            WorkspaceBackupError::CorruptBundle("copied byte count overflow".into())
        })?;
    }
    if total != src_meta.len() {
        return Err(WorkspaceBackupError::SourceDrift {
            changed_paths: vec![src.display().to_string()],
        });
    }
    #[cfg(unix)]
    if enforce_private_file {
        use std::os::unix::fs::PermissionsExt;
        writer.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    writer.sync_all()?;
    Ok((total, hex::encode(hasher.finalize())))
}

fn sync_dir_tree(root: &Path) -> io::Result<()> {
    let mut stack = vec![root.to_path_buf()];
    let mut dirs = Vec::new();
    while let Some(dir) = stack.pop() {
        dirs.push(dir.clone());
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let meta = std::fs::symlink_metadata(entry.path())?;
            if meta.is_dir() && !meta.file_type().is_symlink() {
                stack.push(entry.path());
            }
        }
    }
    for dir in dirs.into_iter().rev() {
        durable_file::sync_directory(&dir)?;
    }
    Ok(())
}

struct EnumeratedSourceTree {
    directories: Vec<String>,
    entries: Vec<InventoryFileEntry>,
    exclusions: Vec<BackupExclusionEntry>,
    missing_optional_namespaces: Vec<String>,
    issues: Vec<BackupIssue>,
}

fn enumerate_dir_files_checked(
    base_dir: &Path,
    rel_prefix: &str,
    purpose: BackupPurpose,
    directories: &mut Vec<String>,
    entries: &mut Vec<InventoryFileEntry>,
    exclusions: &mut Vec<BackupExclusionEntry>,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(), WorkspaceBackupError> {
    let dir_path = base_dir.join(rel_prefix);
    let mut children: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(&dir_path)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "non-UTF-8 entry under {rel_prefix}"
            )));
        };
        children.push((name_str.to_owned(), entry.path()));
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));

    for (name_str, path) in children {
        let rel = format!("{rel_prefix}/{name_str}");
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "symlink is not permitted in workspace backup: {rel}"
            )));
        }
        if meta.is_dir() {
            directories.push(rel.clone());
            if rel_prefix == "recommendations" && name_str == ROLLUP_TRANSACTION_DIR {
                // `commit_replacements` removes the transaction child and leaves an empty
                // `.rollup-transactions` parent until a later `recover_transactions` sweep.
                // Only reject when pending child entries remain inside the journal directory.
                let has_pending_children = std::fs::read_dir(&path)?.next().is_some();
                if has_pending_children {
                    match purpose {
                        BackupPurpose::RecoverableWorkspace => {
                            return Err(WorkspaceBackupError::UnsettledState(format!(
                                "unsettled recommendation transaction directory present: {rel}"
                            )));
                        }
                        BackupPurpose::RetainedEvidence => {
                            return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                                "unexpected directory in retained evidence: {rel}"
                            )));
                        }
                        BackupPurpose::PreservationOnly => {
                            issues.push(BackupIssue {
                                relative_path: rel.clone(),
                                code: "unresolved-work".into(),
                                disposition: BackupIssueDisposition::RetainedEvidence,
                                detail: "unsettled recommendation rollup transaction preserved"
                                    .into(),
                            });
                        }
                    }
                }
            }
            enumerate_dir_files_checked(
                base_dir,
                &rel,
                purpose,
                directories,
                entries,
                exclusions,
                issues,
            )?;
            continue;
        }
        if !meta.is_file() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "special non-regular file is not permitted in workspace backup: {rel}"
            )));
        }
        if rel == IMAGE_STORE_LOCK_REL {
            // Persistent lock file created by image_context/storage.rs::Directory::lock; record
            // as an explicit lock exclusion without copying or failing capture.
            exclusions.push(BackupExclusionEntry {
                relative_path: rel,
                reason: ExclusionReason::Lock,
            });
            continue;
        }
        ensure_single_link_regular_file(&path).map_err(|err| {
            WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "multi-linked file is not permitted in workspace backup ({rel}): {err}"
            ))
        })?;
        if let Some(reason) = classify_excluded_name(&name_str, true) {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "excluded {reason:?} file inside durable namespace blocks capture: {rel}"
            )));
        }
        if rel_prefix == SESSION_STORE_DIR {
            let is_allowed_sql_file = matches!(
                name_str.as_str(),
                FINAL_DATABASE_FILE | IMPORT_MANIFEST_FILE
            );
            if !is_allowed_sql_file {
                match purpose {
                    BackupPurpose::RecoverableWorkspace => {
                        return Err(WorkspaceBackupError::UnsettledState(format!(
                            "unsettled SQLite auxiliary or staging artifact present: {rel}"
                        )));
                    }
                    BackupPurpose::RetainedEvidence => {
                        return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                            "format-2 session-store artifact present in retained-evidence capture: {rel}"
                        )));
                    }
                    BackupPurpose::PreservationOnly => {
                        issues.push(BackupIssue {
                            relative_path: rel.clone(),
                            code: "unresolved-work".into(),
                            disposition: BackupIssueDisposition::RetainedEvidence,
                            detail: "unsettled session-store artifact preserved".into(),
                        });
                    }
                }
            }
        }
        if rel_prefix == "recommendations" && name_str.ends_with(".tmp") {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::UnsettledState(format!(
                        "unsettled recommendation temp file present: {rel}"
                    )));
                }
                BackupPurpose::RetainedEvidence => {
                    return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                        "unexpected recommendation temp file in retained evidence: {rel}"
                    )));
                }
                BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: rel.clone(),
                        code: "unresolved-work".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unsettled recommendation temp file preserved".into(),
                    });
                }
            }
        }
        let (byte_len, sha256, _) = hash_file_streaming_with_prefix(&path)?;
        entries.push(InventoryFileEntry {
            relative_path: rel,
            byte_len,
            sha256,
        });
    }
    Ok(())
}

fn enumerate_workspace_source(
    workspace_root: &Path,
    purpose: BackupPurpose,
) -> std::result::Result<EnumeratedSourceTree, WorkspaceBackupError> {
    let mut top_level: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(workspace_root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(
                "non-UTF-8 entry in workspace root".into(),
            ));
        };
        top_level.push((name_str.to_owned(), entry.path()));
    }
    top_level.sort_by(|a, b| a.0.cmp(&b.0));

    let mut directories = Vec::new();
    let mut entries = Vec::new();
    let mut exclusions = Vec::new();
    let mut issues = Vec::new();
    let mut seen_dirs = BTreeSet::new();

    for (name_str, path) in top_level {
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "symlink is not permitted in workspace root: {name_str}"
            )));
        }
        if let Some(reason) = classify_excluded_name(&name_str, false) {
            exclusions.push(BackupExclusionEntry {
                relative_path: name_str,
                reason,
            });
            continue;
        }
        if meta.is_dir() {
            seen_dirs.insert(name_str.clone());
            let allowed_dir = match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    KNOWN_DURABLE_DIRS.contains(&name_str.as_str())
                }
                BackupPurpose::RetainedEvidence => matches!(
                    name_str.as_str(),
                    "sessions" | "session-state" | "events" | "session-images"
                ),
                BackupPurpose::PreservationOnly => true,
            };
            if !allowed_dir {
                return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                    "unexpected directory in workspace root for {purpose:?}: {name_str}"
                )));
            }
            directories.push(name_str.clone());
            if purpose == BackupPurpose::PreservationOnly
                && !KNOWN_DURABLE_DIRS.contains(&name_str.as_str())
            {
                issues.push(BackupIssue {
                    relative_path: name_str.clone(),
                    code: "unknown".into(),
                    disposition: BackupIssueDisposition::RetainedEvidence,
                    detail: "unknown top-level directory preserved before replacement".into(),
                });
            }
            enumerate_dir_files_checked(
                workspace_root,
                &name_str,
                purpose,
                &mut directories,
                &mut entries,
                &mut exclusions,
                &mut issues,
            )?;
            continue;
        }
        if !meta.is_file() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "special non-regular file in workspace root: {name_str}"
            )));
        }
        ensure_single_link_regular_file(&path).map_err(|err| {
            WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "multi-linked file in workspace root ({name_str}): {err}"
            ))
        })?;

        let allowed_file = match purpose {
            BackupPurpose::RecoverableWorkspace => is_workspace_owned_file(&name_str),
            BackupPurpose::RetainedEvidence => {
                matches!(name_str.as_str(), "workspace.json" | ORIGIN_FILE)
            }
            BackupPurpose::PreservationOnly => true,
        };
        if !allowed_file {
            if matches!(
                name_str.as_str(),
                ACTIVATION_MARKER_TMP_FILE | RESTORE_FENCE_FILE | RESTORE_FENCE_TMP_FILE
            ) {
                return Err(WorkspaceBackupError::UnsettledState(format!(
                    "unsettled cutover or restore artifact present: {name_str}"
                )));
            }
            return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                "unexpected file in workspace root for {purpose:?}: {name_str}"
            )));
        }
        if purpose == BackupPurpose::PreservationOnly && !is_workspace_owned_file(&name_str) {
            let code = if matches!(
                name_str.as_str(),
                ACTIVATION_MARKER_TMP_FILE | RESTORE_FENCE_FILE | RESTORE_FENCE_TMP_FILE
            ) {
                "unresolved-work"
            } else {
                "unknown"
            };
            issues.push(BackupIssue {
                relative_path: name_str.clone(),
                code: code.into(),
                disposition: BackupIssueDisposition::RetainedEvidence,
                detail: "non-standard top-level file preserved before replacement".into(),
            });
        }
        let (byte_len, sha256, _) = hash_file_streaming_with_prefix(&path)?;
        entries.push(InventoryFileEntry {
            relative_path: name_str,
            byte_len,
            sha256,
        });
    }

    directories.sort();
    entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    exclusions.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let missing_optional_namespaces = OPTIONAL_DURABLE_NAMESPACES
        .iter()
        .filter(|ns| {
            purpose != BackupPurpose::RetainedEvidence
                || matches!(**ns, "events" | "session-images")
        })
        .filter(|ns| !seen_dirs.contains(**ns))
        .map(|ns| (*ns).to_owned())
        .collect();

    Ok(EnumeratedSourceTree {
        directories,
        entries,
        exclusions,
        missing_optional_namespaces,
        issues,
    })
}

fn validate_legacy_json_records(
    objects_root: &Path,
    entries: &[InventoryFileEntry],
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(usize, usize), WorkspaceBackupError> {
    let mut session_files = 0usize;
    let mut organization_files = 0usize;

    for entry in entries {
        if let Some(file_name) = entry.relative_path.strip_prefix("sessions/") {
            if file_name.contains('/') || !file_name.ends_with(".json") {
                if purpose == BackupPurpose::RecoverableWorkspace {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected non-session file under sessions/: {}",
                        entry.relative_path
                    )));
                }
                continue;
            }
            session_files += 1;
            let stem = file_name.trim_end_matches(".json");
            let full_path = objects_root.join(&entry.relative_path);
            let valid = if entry.byte_len > super::MAX_RECORD as u64 {
                false
            } else {
                let bytes = read_regular_bounded_file(&full_path, super::MAX_RECORD as u64)
                    .map_err(WorkspaceBackupError::CorruptBundle)?;
                match serde_json::from_slice::<crate::metadata::SessionMetadata>(&bytes) {
                    Ok(meta) => {
                        is_valid_session_id(stem) && meta.id == stem && !meta.created_at.is_empty()
                    }
                    Err(_) => false,
                }
            };
            if !valid {
                let reason = if entry.byte_len > super::MAX_RECORD as u64 {
                    "oversized"
                } else {
                    "malformed"
                };
                match purpose {
                    BackupPurpose::RecoverableWorkspace => {
                        return Err(WorkspaceBackupError::CorruptBundle(format!(
                            "{reason} session record in recoverable backup: {}",
                            entry.relative_path
                        )));
                    }
                    BackupPurpose::RetainedEvidence => {
                        issues.push(BackupIssue {
                            relative_path: entry.relative_path.clone(),
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::ExcludeOnly,
                            detail: format!(
                                "{reason} legacy session record retained as raw evidence"
                            ),
                        });
                    }
                    BackupPurpose::PreservationOnly => {
                        issues.push(BackupIssue {
                            relative_path: entry.relative_path.clone(),
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::RetainedEvidence,
                            detail: format!("{reason} session record preserved"),
                        });
                    }
                }
            }
        } else if let Some(file_name) = entry.relative_path.strip_prefix("session-state/") {
            if let Some(stem) = (!file_name.contains('/'))
                .then(|| file_name.strip_suffix(".handover"))
                .flatten()
            {
                let full_path = objects_root.join(&entry.relative_path);
                let valid = if entry.byte_len > MAX_HANDOVER_BYTES || !is_valid_session_id(stem) {
                    false
                } else {
                    let bytes = read_regular_bounded_file(&full_path, MAX_HANDOVER_BYTES)
                        .map_err(WorkspaceBackupError::CorruptBundle)?;
                    std::str::from_utf8(&bytes).is_ok_and(is_valid_session_id)
                };
                if !valid {
                    let reason = if entry.byte_len > MAX_HANDOVER_BYTES {
                        "oversized"
                    } else {
                        "malformed"
                    };
                    match purpose {
                        BackupPurpose::RecoverableWorkspace => {
                            return Err(WorkspaceBackupError::CorruptBundle(format!(
                                "{reason} handover marker in recoverable backup: {}",
                                entry.relative_path
                            )));
                        }
                        BackupPurpose::RetainedEvidence => {
                            issues.push(BackupIssue {
                                relative_path: entry.relative_path.clone(),
                                code: "malformed".into(),
                                disposition: BackupIssueDisposition::ExcludeOnly,
                                detail: format!(
                                    "{reason} legacy handover marker retained as raw evidence"
                                ),
                            });
                        }
                        BackupPurpose::PreservationOnly => {
                            issues.push(BackupIssue {
                                relative_path: entry.relative_path.clone(),
                                code: "malformed".into(),
                                disposition: BackupIssueDisposition::RetainedEvidence,
                                detail: format!("{reason} handover marker preserved"),
                            });
                        }
                    }
                }
                continue;
            }
            if file_name.contains('/') || !file_name.ends_with(".json") {
                if purpose == BackupPurpose::RecoverableWorkspace {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected non-organization file under session-state/: {}",
                        entry.relative_path
                    )));
                }
                continue;
            }
            organization_files += 1;
            let stem = file_name.trim_end_matches(".json");
            let full_path = objects_root.join(&entry.relative_path);
            let valid = if entry.byte_len > 4096 {
                false
            } else {
                let bytes = read_regular_bounded_file(&full_path, 4096)
                    .map_err(WorkspaceBackupError::CorruptBundle)?;
                let decoded = decode_organization_record_bytes(&bytes, stem);
                matches!(decoded, Ok(ref rec) if is_valid_session_id(stem) && rec.session_id == stem)
            };
            if !valid {
                let reason = if entry.byte_len > 4096 {
                    "oversized"
                } else {
                    "malformed"
                };
                match purpose {
                    BackupPurpose::RecoverableWorkspace => {
                        return Err(WorkspaceBackupError::CorruptBundle(format!(
                            "{reason} organization record in recoverable backup: {}",
                            entry.relative_path
                        )));
                    }
                    BackupPurpose::RetainedEvidence => {
                        issues.push(BackupIssue {
                            relative_path: entry.relative_path.clone(),
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::ExcludeOnly,
                            detail: format!(
                                "{reason} organization record retained as raw evidence"
                            ),
                        });
                    }
                    BackupPurpose::PreservationOnly => {
                        issues.push(BackupIssue {
                            relative_path: entry.relative_path.clone(),
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::RetainedEvidence,
                            detail: format!("{reason} organization record preserved"),
                        });
                    }
                }
            }
        }
    }

    Ok((session_files, organization_files))
}

fn validate_hook_observation_if_present(
    objects_root: &Path,
    entry_paths: &BTreeSet<&str>,
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(), WorkspaceBackupError> {
    if !entry_paths.contains(CODEX_HOOK_OBSERVATION_FILE) {
        return Ok(());
    }
    let path = objects_root.join(CODEX_HOOK_OBSERVATION_FILE);
    let parsed = read_regular_bounded_file(&path, MAX_HOOK_OBSERVATION_BYTES)
        .ok()
        .and_then(|bytes| {
            serde_json::from_slice::<crate::metadata::CodexHookObservation>(&bytes).ok()
        });
    let valid = matches!(
        parsed,
        Some(ref obs) if !obs.fingerprint.is_empty() && is_valid_rfc3339_timestamp(&obs.observed_at)
    );
    if !valid {
        match purpose {
            BackupPurpose::RecoverableWorkspace => {
                return Err(WorkspaceBackupError::CorruptBundle(format!(
                    "malformed {CODEX_HOOK_OBSERVATION_FILE} in recoverable backup"
                )));
            }
            BackupPurpose::RetainedEvidence => {
                return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                    "unexpected {CODEX_HOOK_OBSERVATION_FILE} in retained-evidence backup"
                )));
            }
            BackupPurpose::PreservationOnly => {
                issues.push(BackupIssue {
                    relative_path: CODEX_HOOK_OBSERVATION_FILE.into(),
                    code: "malformed".into(),
                    disposition: BackupIssueDisposition::RetainedEvidence,
                    detail: "malformed codex-hook-observation.json preserved".into(),
                });
            }
        }
    }
    Ok(())
}

fn validate_recommendations_if_present(
    objects_root: &Path,
    entries: &[InventoryFileEntry],
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(), WorkspaceBackupError> {
    let mut parsed_recs = Vec::new();
    for entry in entries {
        let Some(file_name) = entry.relative_path.strip_prefix("recommendations/") else {
            continue;
        };
        if file_name.contains('/') || !file_name.ends_with(".json") {
            continue;
        }
        let full_path = objects_root.join(&entry.relative_path);
        let parsed = if entry.byte_len > super::MAX_RECORD as u64 {
            None
        } else {
            read_regular_bounded_file(&full_path, super::MAX_RECORD as u64)
                .ok()
                .and_then(|bytes| {
                    serde_json::from_slice::<crate::taskmaster::Recommendation>(&bytes).ok()
                })
                .filter(|rec| {
                    file_name == crate::taskmaster::store::recommendation_filename(&rec.id)
                })
        };
        match parsed {
            Some(rec) => parsed_recs.push(rec),
            None => match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "malformed or oversized recommendation record in recoverable backup: {}",
                        entry.relative_path
                    )));
                }
                BackupPurpose::RetainedEvidence => {
                    return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                        "unexpected recommendation record in retained-evidence backup: {}",
                        entry.relative_path
                    )));
                }
                BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: entry.relative_path.clone(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "malformed or oversized recommendation record preserved".into(),
                    });
                }
            },
        }
    }
    if !parsed_recs.is_empty() {
        if let Err(err) = crate::taskmaster::store::validate_graph_records(&parsed_recs) {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "invalid recommendation graph in recoverable backup: {err:?}"
                    )));
                }
                BackupPurpose::RetainedEvidence => {
                    return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(
                        "unexpected recommendation graph in retained-evidence backup".into(),
                    ));
                }
                BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: "recommendations".into(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: format!("invalid recommendation graph preserved: {err:?}"),
                    });
                }
            }
        }
    }
    Ok(())
}

fn validate_workflow_observation_sequence_if_present(
    objects_root: &Path,
    entry_paths: &BTreeSet<&str>,
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(), WorkspaceBackupError> {
    const SEQ_REL: &str = "workflow-observations/sequence";
    if !entry_paths.contains(SEQ_REL) {
        return Ok(());
    }
    let path = objects_root.join(SEQ_REL);
    let valid = read_regular_bounded_file(&path, 64)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| text.trim().parse::<u64>().is_ok());
    if !valid {
        match purpose {
            BackupPurpose::RecoverableWorkspace => {
                return Err(WorkspaceBackupError::CorruptBundle(format!(
                    "malformed {SEQ_REL} counter in recoverable backup"
                )));
            }
            BackupPurpose::RetainedEvidence => {
                return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                    "unexpected {SEQ_REL} in retained-evidence backup"
                )));
            }
            BackupPurpose::PreservationOnly => {
                issues.push(BackupIssue {
                    relative_path: SEQ_REL.into(),
                    code: "malformed".into(),
                    disposition: BackupIssueDisposition::RetainedEvidence,
                    detail: "malformed workflow-observations/sequence counter preserved".into(),
                });
            }
        }
    }
    Ok(())
}

const IMAGE_OWNER_MANIFEST_FILE: &str = "owner.json";
const IMAGE_OWNER_TAG: &str = "orkworks-image-context-v1";
const MAX_IMAGE_OWNER_MANIFEST_BYTES: u64 = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageOwnerManifest {
    owner: String,
    session: String,
}

fn validate_image_bundles_if_present(
    objects_root: &Path,
    directories: &[String],
    entries: &[InventoryFileEntry],
    entry_paths: &BTreeSet<&str>,
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<(), WorkspaceBackupError> {
    let mut bundle_dirs: BTreeSet<String> = BTreeSet::new();
    let mut unsettled_dirs: BTreeSet<String> = BTreeSet::new();
    let mut invalid_dirs: BTreeSet<String> = BTreeSet::new();
    let mut image_counts: BTreeMap<String, (usize, u64)> = BTreeMap::new();

    for dir in directories {
        let Some(rest) = dir.strip_prefix("session-images/") else {
            continue;
        };
        if rest.contains('/') {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected nested directory under session-images/: {dir}"
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: dir.clone(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unexpected nested directory under session-images preserved".into(),
                    });
                }
            }
            continue;
        }
        if rest.starts_with(".staging-")
            || rest.starts_with(".cleanup-")
            || rest.starts_with(".cleanup-draft-")
        {
            unsettled_dirs.insert(rest.to_owned());
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::UnsettledState(format!(
                        "unsettled image staging/cleanup directory present: {dir}"
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: dir.clone(),
                        code: "unresolved-work".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unsettled image staging/cleanup directory preserved".into(),
                    });
                }
            }
            continue;
        }
        if !crate::image_context::is_canonical_session_id(rest) {
            invalid_dirs.insert(rest.to_owned());
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "non-canonical session-images bundle directory: {dir}"
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: dir.clone(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "non-canonical session-images bundle directory preserved".into(),
                    });
                }
            }
            continue;
        }
        bundle_dirs.insert(rest.to_owned());
    }

    for entry in entries {
        let Some(rest) = entry.relative_path.strip_prefix("session-images/") else {
            continue;
        };
        let Some((bundle_dir, file_name)) = rest.split_once('/') else {
            let is_unsettled = rest.starts_with(".staging-")
                || rest.starts_with(".cleanup-")
                || rest.starts_with(".cleanup-draft-");
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    if is_unsettled {
                        return Err(WorkspaceBackupError::UnsettledState(format!(
                            "unsettled image cleanup/staging file present: {}",
                            entry.relative_path
                        )));
                    }
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected top-level file in session-images/: {}",
                        entry.relative_path
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: entry.relative_path.clone(),
                        code: if is_unsettled {
                            "unresolved-work"
                        } else {
                            "malformed"
                        }
                        .into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unexpected top-level file in session-images preserved".into(),
                    });
                }
            }
            continue;
        };
        if unsettled_dirs.contains(bundle_dir) || invalid_dirs.contains(bundle_dir) {
            continue;
        }
        if file_name.contains('/') {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected nested file under session-images/: {}",
                        entry.relative_path
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: entry.relative_path.clone(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unexpected nested file under session-images preserved".into(),
                    });
                }
            }
            continue;
        }
        if !bundle_dirs.contains(bundle_dir) {
            if crate::image_context::is_canonical_session_id(bundle_dir) {
                bundle_dirs.insert(bundle_dir.to_owned());
            } else {
                match purpose {
                    BackupPurpose::RecoverableWorkspace => {
                        return Err(WorkspaceBackupError::CorruptBundle(format!(
                            "non-canonical session-images bundle directory for file: {}",
                            entry.relative_path
                        )));
                    }
                    BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                        issues.push(BackupIssue {
                            relative_path: entry.relative_path.clone(),
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::RetainedEvidence,
                            detail: "non-canonical session-images bundle entry preserved".into(),
                        });
                    }
                }
                continue;
            }
        }
        if file_name == IMAGE_OWNER_MANIFEST_FILE {
            continue;
        }
        if !crate::image_context::is_valid_bundle_image_name(std::ffi::OsStr::new(file_name)) {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "unexpected non-image file inside session-images bundle: {}",
                        entry.relative_path
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: entry.relative_path.clone(),
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "unexpected entry inside session-images bundle preserved".into(),
                    });
                }
            }
            continue;
        }
        let stats = image_counts.entry(bundle_dir.to_owned()).or_insert((0, 0));
        stats.0 += 1;
        stats.1 = stats.1.saturating_add(entry.byte_len);
    }

    for bundle_dir in bundle_dirs {
        let owner_rel = format!("session-images/{bundle_dir}/{IMAGE_OWNER_MANIFEST_FILE}");
        let owner_valid = entry_paths.contains(owner_rel.as_str())
            && read_regular_bounded_file(
                &objects_root.join(&owner_rel),
                MAX_IMAGE_OWNER_MANIFEST_BYTES,
            )
            .ok()
            .and_then(|bytes| serde_json::from_slice::<ImageOwnerManifest>(&bytes).ok())
            .is_some_and(|manifest| {
                manifest.owner == IMAGE_OWNER_TAG && manifest.session == bundle_dir
            });
        if !owner_valid {
            match purpose {
                BackupPurpose::RecoverableWorkspace => {
                    return Err(WorkspaceBackupError::CorruptBundle(format!(
                        "missing or invalid image ownership manifest: {owner_rel}"
                    )));
                }
                BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                    issues.push(BackupIssue {
                        relative_path: owner_rel,
                        code: "malformed".into(),
                        disposition: BackupIssueDisposition::RetainedEvidence,
                        detail: "missing or invalid image ownership manifest preserved".into(),
                    });
                }
            }
        }
        if let Some((count, bytes)) = image_counts.get(&bundle_dir) {
            if *count > crate::image_context::MAX_SESSION_IMAGES
                || *bytes > crate::image_context::MAX_SESSION_IMAGE_BYTES
            {
                let bundle_rel = format!("session-images/{bundle_dir}");
                match purpose {
                    BackupPurpose::RecoverableWorkspace => {
                        return Err(WorkspaceBackupError::CorruptBundle(format!(
                            "image bundle exceeds session image count/byte limit: {bundle_rel}"
                        )));
                    }
                    BackupPurpose::RetainedEvidence | BackupPurpose::PreservationOnly => {
                        issues.push(BackupIssue {
                            relative_path: bundle_rel,
                            code: "malformed".into(),
                            disposition: BackupIssueDisposition::RetainedEvidence,
                            detail: "oversized session-images bundle preserved".into(),
                        });
                    }
                }
            }
        }
    }

    Ok(())
}

fn inspect_objects_format_and_validate(
    objects_root: &Path,
    directories: &[String],
    entries: &[InventoryFileEntry],
    expected_workspace: &str,
    purpose: BackupPurpose,
    issues: &mut Vec<BackupIssue>,
) -> std::result::Result<BackupFormatSummary, WorkspaceBackupError> {
    let entry_paths: BTreeSet<&str> = entries.iter().map(|e| e.relative_path.as_str()).collect();
    validate_hook_observation_if_present(objects_root, &entry_paths, purpose, issues)?;
    validate_recommendations_if_present(objects_root, entries, purpose, issues)?;
    validate_workflow_observation_sequence_if_present(objects_root, &entry_paths, purpose, issues)?;
    validate_image_bundles_if_present(
        objects_root,
        directories,
        entries,
        &entry_paths,
        purpose,
        issues,
    )?;
    let has_marker = entry_paths.contains(ACTIVATION_MARKER_FILE);
    let has_marker_tmp = entry_paths.contains(ACTIVATION_MARKER_TMP_FILE);
    let has_restore_fence =
        entry_paths.contains(RESTORE_FENCE_FILE) || entry_paths.contains(RESTORE_FENCE_TMP_FILE);
    let has_session_store_dir = directories
        .iter()
        .any(|d| d == SESSION_STORE_DIR || d.starts_with("session-store/"));
    let session_store_entries: Vec<&str> = entry_paths
        .iter()
        .copied()
        .filter(|p| p.starts_with("session-store/"))
        .collect();
    let has_any_sql_or_cutover = has_marker
        || has_marker_tmp
        || has_restore_fence
        || has_session_store_dir
        || !session_store_entries.is_empty();

    if !has_any_sql_or_cutover {
        let (session_files, organization_files) =
            validate_legacy_json_records(objects_root, entries, purpose, issues)?;
        return Ok(BackupFormatSummary::LegacyFormat1 {
            session_files,
            organization_files,
        });
    }

    if purpose == BackupPurpose::RetainedEvidence {
        return Err(WorkspaceBackupError::UnsettledState(
            "retained-evidence capture cannot include format-2 or cutover artifacts".into(),
        ));
    }

    // Check format-2 completeness and semantic validity.
    let db_rel = format!("{SESSION_STORE_DIR}/{FINAL_DATABASE_FILE}");
    let import_manifest_rel = format!("{SESSION_STORE_DIR}/{IMPORT_MANIFEST_FILE}");
    let format2_result: std::result::Result<BackupFormatSummary, WorkspaceBackupError> = (|| {
        if has_restore_fence {
            return Err(WorkspaceBackupError::UnsettledState(
                "restore-fence.json present in workspace".into(),
            ));
        }
        if has_marker_tmp {
            return Err(WorkspaceBackupError::UnsettledState(
                "format.json.tmp present in workspace".into(),
            ));
        }
        if !has_marker {
            return Err(WorkspaceBackupError::UnsettledState(
                "session-store artifacts present without format.json".into(),
            ));
        }
        if !entry_paths.contains(db_rel.as_str()) {
            return Err(WorkspaceBackupError::CorruptBundle(
                "format.json present without session-store/v1.sqlite".into(),
            ));
        }
        for sql_dir in directories {
            if sql_dir.starts_with("session-store/") {
                return Err(WorkspaceBackupError::UnsettledState(format!(
                    "unexpected child directory inside session-store: {sql_dir}"
                )));
            }
        }
        for sql_entry in &session_store_entries {
            if *sql_entry != db_rel && *sql_entry != import_manifest_rel {
                return Err(WorkspaceBackupError::UnsettledState(format!(
                    "unsettled or unexpected session-store entry: {sql_entry}"
                )));
            }
        }

        let marker_bytes = read_regular_bounded_file(
            &objects_root.join(ACTIVATION_MARKER_FILE),
            MAX_ACTIVATION_MARKER_BYTES as u64,
        )
        .map_err(WorkspaceBackupError::CorruptBundle)?;
        let marker = decode_activation_marker_accepting_v3_or_v4(&marker_bytes).map_err(|err| {
            let msg = format!("{err:?}");
            if msg.contains("unsupported") {
                WorkspaceBackupError::UnsupportedVersion(msg)
            } else {
                WorkspaceBackupError::CorruptBundle(msg)
            }
        })?;
        if marker.workspace != expected_workspace {
            return Err(WorkspaceBackupError::WorkspaceMismatch(
                "format.json workspace does not match expected workspace".into(),
            ));
        }

        let db_path = objects_root.join(&db_rel);
        precheck_sqlite_file_accepting_v3_or_v4(&db_path).map_err(|err| {
            if err.contains("unsupported") {
                WorkspaceBackupError::UnsupportedVersion(err)
            } else {
                WorkspaceBackupError::CorruptBundle(err)
            }
        })?;

        let store = SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(
            &db_path,
            expected_workspace,
        )?;
        let header = store.header_snapshot()?;
        if !matches!(
            header.schema_version,
            ORDINARY_ORG_PARITY_SCHEMA_V3 | ORDINARY_ORG_PARITY_SCHEMA_VERSION
        ) || header.schema_version != marker.schema_version
        {
            return Err(WorkspaceBackupError::UnsupportedVersion(
                "SQLite store_header schema_version mismatch".into(),
            ));
        }
        if header.epoch != marker.epoch
            || header.import_digest.as_deref() != Some(marker.import_digest.as_str())
        {
            return Err(WorkspaceBackupError::CorruptBundle(
                "SQLite store_header epoch or importDigest does not match format.json".into(),
            ));
        }
        store.validate_all_canonical_sessions()?;
        store.validate_all_deletion_jobs()?;
        let (total_sessions, deletion_job_count) = store.total_session_and_deletion_job_counts()?;
        let org_rows = store.export_all_organization_rows()?;
        let organization_digest = compute_organization_digest(&org_rows)?;
        let (transfer_fence_count, transfer_fences_digest) =
            if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
                let (count, digest) = compute_transfer_fences_digest(store.conn())?;
                (Some(count), Some(digest))
            } else {
                (None, None)
            };
        drop(store);

        if entry_paths.contains(import_manifest_rel.as_str()) {
            let manifest_bytes = read_regular_bounded_file(
                &objects_root.join(&import_manifest_rel),
                MAX_RETAINED_MANIFEST_BYTES,
            )
            .map_err(WorkspaceBackupError::CorruptBundle)?;
            let retained: RetainedImportRecord =
                serde_json::from_slice(&manifest_bytes).map_err(|err| {
                    WorkspaceBackupError::CorruptBundle(format!(
                        "malformed retained import-manifest.json: {err}"
                    ))
                })?;
            validate_retained_import_record(&retained, expected_workspace)
                .map_err(WorkspaceBackupError::CorruptBundle)?;
            if retained.manifest.schema_version > marker.schema_version
                || retained.manifest.epoch != marker.epoch
                || retained.manifest.import_digest != marker.import_digest
            {
                return Err(WorkspaceBackupError::CorruptBundle(
                    "retained import-manifest.json does not match format.json".into(),
                ));
            }
        }

        Ok(BackupFormatSummary::Format2Sqlite {
            schema_version: header.schema_version,
            epoch: header.epoch,
            generation: header.generation,
            import_digest: marker.import_digest,
            total_sessions,
            organization_count: org_rows.len(),
            deletion_job_count,
            organization_digest,
            transfer_fence_count,
            transfer_fences_digest,
        })
    })();

    match format2_result {
        Ok(summary) => Ok(summary),
        Err(err) => {
            if purpose == BackupPurpose::PreservationOnly {
                let reason = format!("{err:?}");
                issues.push(BackupIssue {
                    relative_path: ACTIVATION_MARKER_FILE.into(),
                    code: "unresolved-work".into(),
                    disposition: BackupIssueDisposition::RetainedEvidence,
                    detail: reason.clone(),
                });
                Ok(BackupFormatSummary::Unresolved { reason })
            } else {
                Err(err)
            }
        }
    }
}

fn diff_source_entries(before: &[InventoryFileEntry], after: &[InventoryFileEntry]) -> Vec<String> {
    let mut before_map: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
    for entry in before {
        before_map.insert(&entry.relative_path, (&entry.sha256, entry.byte_len));
    }
    let mut after_map: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
    for entry in after {
        after_map.insert(&entry.relative_path, (&entry.sha256, entry.byte_len));
    }
    let mut changed = BTreeSet::new();
    for (path, val) in &before_map {
        if after_map.get(path) != Some(val) {
            changed.insert((*path).to_owned());
        }
    }
    for (path, val) in &after_map {
        if before_map.get(path) != Some(val) {
            changed.insert((*path).to_owned());
        }
    }
    changed.into_iter().collect()
}

fn diff_source_trees(
    before_dirs: &[String],
    before_entries: &[InventoryFileEntry],
    after_dirs: &[String],
    after_entries: &[InventoryFileEntry],
) -> Vec<String> {
    let mut changed = diff_source_entries(before_entries, after_entries);
    if before_dirs != after_dirs {
        let before_set: BTreeSet<&str> = before_dirs.iter().map(String::as_str).collect();
        let after_set: BTreeSet<&str> = after_dirs.iter().map(String::as_str).collect();
        for dir in before_set.symmetric_difference(&after_set) {
            changed.push((*dir).to_owned());
        }
        changed.sort();
        changed.dedup();
    }
    changed
}

fn check_destination_matches_preservation(
    dest_root: &Path,
    preservation_dirs: &[String],
    preservation_entries: &[InventoryFileEntry],
    published_fence: Option<(u64, &str)>,
) -> std::result::Result<(), WorkspaceBackupError> {
    let current = enumerate_workspace_source(dest_root, BackupPurpose::PreservationOnly)?;
    let changed_paths = match published_fence {
        None => diff_source_trees(
            preservation_dirs,
            preservation_entries,
            &current.directories,
            &current.entries,
        ),
        Some((fence_len, fence_sha256)) => {
            let mut expected_entries: Vec<InventoryFileEntry> = preservation_entries
                .iter()
                .filter(|entry| {
                    entry.relative_path != RESTORE_FENCE_FILE
                        && entry.relative_path != RESTORE_FENCE_TMP_FILE
                })
                .cloned()
                .collect();
            expected_entries.push(InventoryFileEntry {
                relative_path: RESTORE_FENCE_FILE.to_owned(),
                byte_len: fence_len,
                sha256: fence_sha256.to_owned(),
            });
            expected_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            diff_source_trees(
                preservation_dirs,
                &expected_entries,
                &current.directories,
                &current.entries,
            )
        }
    };
    if !changed_paths.is_empty() {
        return Err(WorkspaceBackupError::SourceDrift { changed_paths });
    }
    Ok(())
}

/// Captures a quiescent complete workspace backup (`orkworks.workspace-backup.v1`)
/// under an active `WorkspaceLease`, publishing `seal.json` strictly last after
/// read-back validation and end-of-capture source drift verification.
pub(crate) fn capture_workspace_backup(
    workspace_root: &Path,
    expected_workspace: &str,
    lease: &WorkspaceLease,
    backup_parent: &Path,
    purpose: BackupPurpose,
    now_rfc3339: &str,
) -> std::result::Result<ValidatedWorkspaceBackup, WorkspaceBackupError> {
    capture_workspace_backup_with_hook(
        workspace_root,
        expected_workspace,
        lease,
        backup_parent,
        purpose,
        now_rfc3339,
        |_| Ok(()),
    )
}

pub(crate) fn capture_workspace_backup_with_hook<F>(
    workspace_root: &Path,
    expected_workspace: &str,
    lease: &WorkspaceLease,
    backup_parent: &Path,
    purpose: BackupPurpose,
    now_rfc3339: &str,
    mut on_boundary: F,
) -> std::result::Result<ValidatedWorkspaceBackup, WorkspaceBackupError>
where
    F: FnMut(CaptureBoundary) -> std::result::Result<(), WorkspaceBackupError>,
{
    if expected_workspace.is_empty() || expected_workspace.chars().any(char::is_control) {
        return Err(WorkspaceBackupError::InvalidArgument(
            "invalid expected workspace".into(),
        ));
    }
    if !is_valid_rfc3339_timestamp(now_rfc3339) {
        return Err(WorkspaceBackupError::InvalidArgument(
            "invalid RFC3339 timestamp".into(),
        ));
    }
    let root_identity = verify_lease_and_root(lease, workspace_root)?;
    ensure_disjoint_paths(workspace_root, backup_parent, "workspace and backup parent")?;
    // Enumerate and classify source BEFORE creating backup_parent or the bundle directory
    // so rejected pre-capture inputs never create directories in backup_parent or workspace_root.
    let mut enumerated = enumerate_workspace_source(workspace_root, purpose)?;
    std::fs::create_dir_all(backup_parent)?;

    let attempt_id = uuid::Uuid::new_v4().to_string();
    let bundle_dir = backup_parent.join(format!("backup-{attempt_id}"));
    // Exclusive owner-only creation (0o700 on Unix): never overwrite an existing bundle or
    // expose private session attachments through a traversable parent directory.
    create_private_dir_exclusive(&bundle_dir).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            WorkspaceBackupError::Conflict("backup bundle directory already exists".into())
        } else {
            WorkspaceBackupError::Io(err)
        }
    })?;
    let objects_root = bundle_dir.join(BUNDLE_OBJECTS_DIR);
    create_private_dir_exclusive(&objects_root)?;

    // Copy every included regular file independently into objects/ under owner-only permissions
    // (0o700 dirs, 0o600 files on Unix) and verify copy digest.
    let mut total_object_bytes = 0u64;
    for entry in &enumerated.entries {
        let src = workspace_root.join(&entry.relative_path);
        let dst = objects_root.join(&entry.relative_path);
        let (copied_bytes, copied_sha256) =
            copy_file_single_link_synced(&src, &dst, Some(bundle_dir.as_path()))?;
        if copied_bytes != entry.byte_len || copied_sha256 != entry.sha256 {
            return Err(WorkspaceBackupError::SourceDrift {
                changed_paths: vec![entry.relative_path.clone()],
            });
        }
        total_object_bytes = total_object_bytes
            .checked_add(copied_bytes)
            .ok_or_else(|| {
                WorkspaceBackupError::CorruptBundle("total backup bytes overflow".into())
            })?;
    }
    sync_dir_tree(&objects_root)?;

    let format = inspect_objects_format_and_validate(
        &objects_root,
        &enumerated.directories,
        &enumerated.entries,
        expected_workspace,
        purpose,
        &mut enumerated.issues,
    )?;
    enumerated.issues.sort_by(|a, b| {
        (&a.relative_path, &a.code, &a.detail).cmp(&(&b.relative_path, &b.code, &b.detail))
    });

    let manifest = WorkspaceBackupManifest {
        bundle_version: WORKSPACE_BACKUP_BUNDLE_VERSION.to_owned(),
        attempt_id: attempt_id.clone(),
        purpose,
        workspace: expected_workspace.to_owned(),
        format,
        directories: enumerated.directories.clone(),
        entries: enumerated.entries.clone(),
        exclusions: enumerated.exclusions,
        external_exclusions: EXTERNAL_EXCLUSION_CLASSES
            .iter()
            .map(|c| (*c).to_owned())
            .collect(),
        missing_optional_namespaces: enumerated.missing_optional_namespaces,
        issues: enumerated.issues,
        total_object_bytes,
        action_grants_restorable: false,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| WorkspaceBackupError::CorruptBundle(err.to_string()))?;
    if manifest_bytes.len() as u64 > MAX_BACKUP_MANIFEST_BYTES {
        return Err(WorkspaceBackupError::CorruptBundle(
            "serialized backup manifest exceeds byte cap".into(),
        ));
    }
    let manifest_sha256 = sha256_hex(&manifest_bytes);
    write_private_file_synced(&bundle_dir.join(BUNDLE_MANIFEST_FILE), &manifest_bytes)?;

    on_boundary(CaptureBoundary::AfterCopyBeforeDriftRecheck)?;

    // End-of-capture consistency point Q verification: lease, root identity, and complete source
    // inventory (files and directories) must remain unchanged before seal publication.
    revalidate_lease_and_root(
        lease,
        &root_identity,
        workspace_root,
        "before sealing backup",
    )?;
    let rechecked = enumerate_workspace_source(workspace_root, purpose)?;
    let changed_paths = diff_source_trees(
        &enumerated.directories,
        &enumerated.entries,
        &rechecked.directories,
        &rechecked.entries,
    );
    if !changed_paths.is_empty() {
        return Err(WorkspaceBackupError::SourceDrift { changed_paths });
    }

    on_boundary(CaptureBoundary::BeforeSeal)?;

    let seal = WorkspaceBackupSeal {
        bundle_version: WORKSPACE_BACKUP_BUNDLE_VERSION.to_owned(),
        attempt_id,
        purpose,
        workspace: expected_workspace.to_owned(),
        manifest_bytes: manifest_bytes.len() as u64,
        manifest_sha256,
        entry_count: manifest.entries.len(),
        total_object_bytes,
        sealed_at: now_rfc3339.to_owned(),
    };
    let seal_bytes = serde_json::to_vec_pretty(&seal)
        .map_err(|err| WorkspaceBackupError::CorruptBundle(err.to_string()))?;
    if seal_bytes.len() as u64 > MAX_BACKUP_SEAL_BYTES {
        return Err(WorkspaceBackupError::CorruptBundle(
            "serialized backup seal exceeds byte cap".into(),
        ));
    }
    write_private_file_synced(&bundle_dir.join(BUNDLE_SEAL_FILE), &seal_bytes)?;
    durable_file::sync_directory(&bundle_dir)?;
    durable_file::sync_directory(backup_parent)?;

    validate_workspace_backup(&bundle_dir, expected_workspace)
}

fn collect_bundle_object_files(
    objects_root: &Path,
    rel_prefix: &str,
    out: &mut BTreeSet<String>,
) -> std::result::Result<(), WorkspaceBackupError> {
    let dir_path = if rel_prefix.is_empty() {
        objects_root.to_path_buf()
    } else {
        objects_root.join(rel_prefix)
    };
    for entry in std::fs::read_dir(&dir_path)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(WorkspaceBackupError::CorruptBundle(
                "non-UTF-8 entry in bundle objects directory".into(),
            ));
        };
        let rel = if rel_prefix.is_empty() {
            name_str.to_owned()
        } else {
            format!("{rel_prefix}/{name_str}")
        };
        let meta = std::fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "symlink present inside bundle objects: {rel}"
            )));
        }
        if meta.is_dir() {
            collect_bundle_object_files(objects_root, &rel, out)?;
        } else if meta.is_file() {
            ensure_single_link_regular_file(&entry.path()).map_err(|err| {
                WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                    "multi-linked file inside bundle objects ({rel}): {err}"
                ))
            })?;
            out.insert(rel);
        } else {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "special file inside bundle objects: {rel}"
            )));
        }
    }
    Ok(())
}

/// Inertly validates a sealed workspace backup bundle without mutating the
/// bundle directory or touching any live destination workspace.
pub(crate) fn validate_workspace_backup(
    bundle_dir: &Path,
    expected_workspace: &str,
) -> std::result::Result<ValidatedWorkspaceBackup, WorkspaceBackupError> {
    let dir_meta = std::fs::symlink_metadata(bundle_dir).map_err(|err| {
        WorkspaceBackupError::CorruptBundle(format!("unreadable backup bundle directory: {err}"))
    })?;
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Err(WorkspaceBackupError::UnsafeFilesystemEntry(
            "backup bundle root must be a regular non-symlink directory".into(),
        ));
    }

    // 1. Verify top-level bundle layout strictly BEFORE opening SQLite or reading objects.
    let mut top_names = BTreeSet::new();
    for entry in std::fs::read_dir(bundle_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(WorkspaceBackupError::CorruptBundle(
                "non-UTF-8 entry in backup bundle root".into(),
            ));
        };
        if !matches!(
            name_str,
            BUNDLE_MANIFEST_FILE | BUNDLE_SEAL_FILE | BUNDLE_OBJECTS_DIR
        ) {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "unexpected entry in backup bundle root: {name_str}"
            )));
        }
        top_names.insert(name_str.to_owned());
    }
    if !top_names.contains(BUNDLE_SEAL_FILE) {
        return Err(WorkspaceBackupError::MissingSeal(
            "backup bundle is unsealed (seal.json missing)".into(),
        ));
    }
    if !top_names.contains(BUNDLE_MANIFEST_FILE) || !top_names.contains(BUNDLE_OBJECTS_DIR) {
        return Err(WorkspaceBackupError::CorruptBundle(
            "backup bundle missing manifest.json or objects/ directory".into(),
        ));
    }

    // 2. Validate seal.json and manifest.json bindings.
    let seal_path = bundle_dir.join(BUNDLE_SEAL_FILE);
    ensure_single_link_regular_file(&seal_path).map_err(|err| {
        WorkspaceBackupError::UnsafeFilesystemEntry(format!("invalid seal.json: {err}"))
    })?;
    let seal_bytes = read_regular_bounded_file(&seal_path, MAX_BACKUP_SEAL_BYTES)
        .map_err(WorkspaceBackupError::CorruptBundle)?;
    let seal_sha256 = sha256_hex(&seal_bytes);
    let seal: WorkspaceBackupSeal = serde_json::from_slice(&seal_bytes).map_err(|err| {
        WorkspaceBackupError::CorruptBundle(format!("malformed seal.json: {err}"))
    })?;
    if seal.bundle_version != WORKSPACE_BACKUP_BUNDLE_VERSION {
        return Err(WorkspaceBackupError::UnsupportedVersion(format!(
            "unsupported backup bundle version: {}",
            seal.bundle_version
        )));
    }
    if !is_canonical_uuid(&seal.attempt_id)
        || !is_sha256_hex(&seal.manifest_sha256)
        || !is_valid_rfc3339_timestamp(&seal.sealed_at)
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "invalid attemptId, manifestSha256, or sealedAt in seal.json".into(),
        ));
    }
    if seal.workspace != expected_workspace {
        return Err(WorkspaceBackupError::WorkspaceMismatch(
            "seal workspace does not match expected workspace".into(),
        ));
    }

    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST_FILE);
    ensure_single_link_regular_file(&manifest_path).map_err(|err| {
        WorkspaceBackupError::UnsafeFilesystemEntry(format!("invalid manifest.json: {err}"))
    })?;
    let manifest_bytes = read_regular_bounded_file(&manifest_path, MAX_BACKUP_MANIFEST_BYTES)
        .map_err(WorkspaceBackupError::CorruptBundle)?;
    if manifest_bytes.len() as u64 != seal.manifest_bytes
        || sha256_hex(&manifest_bytes) != seal.manifest_sha256
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "manifest.json size or sha256 does not match seal.json".into(),
        ));
    }
    let manifest: WorkspaceBackupManifest =
        serde_json::from_slice(&manifest_bytes).map_err(|err| {
            WorkspaceBackupError::CorruptBundle(format!("malformed manifest.json: {err}"))
        })?;

    if manifest.bundle_version != WORKSPACE_BACKUP_BUNDLE_VERSION {
        return Err(WorkspaceBackupError::UnsupportedVersion(format!(
            "unsupported manifest bundle version: {}",
            manifest.bundle_version
        )));
    }
    if manifest.attempt_id != seal.attempt_id
        || manifest.purpose != seal.purpose
        || manifest.workspace != seal.workspace
        || manifest.entries.len() != seal.entry_count
        || manifest.total_object_bytes != seal.total_object_bytes
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "manifest.json fields do not match seal.json".into(),
        ));
    }
    if manifest.action_grants_restorable {
        return Err(WorkspaceBackupError::CorruptBundle(
            "past action grants must never be restorable".into(),
        ));
    }
    for required_external in EXTERNAL_EXCLUSION_CLASSES {
        if !manifest
            .external_exclusions
            .iter()
            .any(|c| c == required_external)
        {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "manifest missing required external exclusion class: {required_external}"
            )));
        }
    }
    if manifest
        .issues
        .iter()
        .any(|i| i.disposition == BackupIssueDisposition::Block)
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "backup manifest contains blocking issues".into(),
        ));
    }

    // 3. Validate every manifest entry on read-back and verify objects/ has zero unlisted files.
    let objects_root = bundle_dir.join(BUNDLE_OBJECTS_DIR);
    let obj_meta = std::fs::symlink_metadata(&objects_root)?;
    if obj_meta.file_type().is_symlink() || !obj_meta.is_dir() {
        return Err(WorkspaceBackupError::UnsafeFilesystemEntry(
            "bundle objects path must be a regular directory".into(),
        ));
    }

    let mut expected_paths = BTreeSet::new();
    let mut prev_path: Option<&str> = None;
    let mut computed_bytes = 0u64;
    for entry in &manifest.entries {
        let rel = entry.relative_path.as_str();
        if !is_safe_relative_path(rel) || !is_sha256_hex(&entry.sha256) {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "invalid manifest entry path or digest: {rel}"
            )));
        }
        if let Some(prev) = prev_path {
            if rel <= prev {
                return Err(WorkspaceBackupError::CorruptBundle(format!(
                    "manifest entries must be strictly sorted and unique: {rel}"
                )));
            }
        }
        prev_path = Some(rel);

        let inside_durable = rel.contains('/');
        let file_name = rel.rsplit('/').next().unwrap_or(rel);
        if classify_excluded_name(file_name, inside_durable).is_some() {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "excluded file category present in backup manifest: {rel}"
            )));
        }
        if manifest.purpose != BackupPurpose::PreservationOnly {
            let top = rel.split('/').next().unwrap_or(rel);
            let allowed = if inside_durable {
                match manifest.purpose {
                    BackupPurpose::RecoverableWorkspace => KNOWN_DURABLE_DIRS.contains(&top),
                    BackupPurpose::RetainedEvidence => matches!(
                        top,
                        "sessions" | "session-state" | "events" | "session-images"
                    ),
                    BackupPurpose::PreservationOnly => true,
                }
            } else {
                match manifest.purpose {
                    BackupPurpose::RecoverableWorkspace => is_workspace_owned_file(top),
                    BackupPurpose::RetainedEvidence => {
                        matches!(top, "workspace.json" | ORIGIN_FILE)
                    }
                    BackupPurpose::PreservationOnly => true,
                }
            };
            if !allowed {
                return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                    "disallowed entry in {:?} backup manifest: {rel}",
                    manifest.purpose
                )));
            }
            let rollup_tx_prefix = format!("recommendations/{ROLLUP_TRANSACTION_DIR}/");
            if manifest.purpose == BackupPurpose::RecoverableWorkspace
                && (rel.starts_with(&rollup_tx_prefix)
                    || (rel.starts_with("recommendations/") && file_name.ends_with(".tmp")))
            {
                return Err(WorkspaceBackupError::UnsettledState(format!(
                    "unsettled recommendation artifact in recoverable backup manifest: {rel}"
                )));
            }
        }
        expected_paths.insert(rel.to_owned());

        let obj_path = objects_root.join(rel);
        ensure_single_link_regular_file(&obj_path).map_err(|err| {
            WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "bundle object failed single-link check ({rel}): {err}"
            ))
        })?;
        let (actual_bytes, actual_sha256, _) =
            hash_file_streaming_with_prefix(&obj_path).map_err(|err| {
                WorkspaceBackupError::CorruptBundle(format!(
                    "missing or unreadable backup object {rel}: {err}"
                ))
            })?;
        if actual_bytes != entry.byte_len || actual_sha256 != entry.sha256 {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "backup object size or sha256 mismatch: {rel}"
            )));
        }
        computed_bytes = computed_bytes.checked_add(actual_bytes).ok_or_else(|| {
            WorkspaceBackupError::CorruptBundle("bundle total byte count overflow".into())
        })?;
    }
    if computed_bytes != manifest.total_object_bytes {
        return Err(WorkspaceBackupError::CorruptBundle(
            "bundle totalObjectBytes does not match sum of object sizes".into(),
        ));
    }

    let mut actual_paths = BTreeSet::new();
    collect_bundle_object_files(&objects_root, "", &mut actual_paths)?;
    if actual_paths != expected_paths {
        return Err(WorkspaceBackupError::CorruptBundle(
            "unexpected or unlisted files present in bundle objects directory".into(),
        ));
    }

    // Validate recorded manifest directories (strictly sorted, unique, allowed namespaces).
    let mut prev_dir: Option<&str> = None;
    let rollup_tx_dir = format!("recommendations/{ROLLUP_TRANSACTION_DIR}");
    for dir in &manifest.directories {
        let dir_str = dir.as_str();
        if !is_safe_relative_path(dir_str) {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "invalid directory path in backup manifest: {dir_str}"
            )));
        }
        if let Some(prev) = prev_dir {
            if dir_str <= prev {
                return Err(WorkspaceBackupError::CorruptBundle(format!(
                    "manifest directories must be strictly sorted and unique: {dir_str}"
                )));
            }
        }
        prev_dir = Some(dir_str);
        if manifest.purpose != BackupPurpose::PreservationOnly {
            let top = dir_str.split('/').next().unwrap_or(dir_str);
            let allowed = match manifest.purpose {
                BackupPurpose::RecoverableWorkspace => KNOWN_DURABLE_DIRS.contains(&top),
                BackupPurpose::RetainedEvidence => matches!(
                    top,
                    "sessions" | "session-state" | "events" | "session-images"
                ),
                BackupPurpose::PreservationOnly => true,
            };
            if !allowed {
                return Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(format!(
                    "disallowed directory in {:?} backup manifest: {dir_str}",
                    manifest.purpose
                )));
            }
            let rollup_tx_child_prefix = format!("{rollup_tx_dir}/");
            if manifest.purpose == BackupPurpose::RecoverableWorkspace
                && dir_str.starts_with(&rollup_tx_child_prefix)
            {
                return Err(WorkspaceBackupError::UnsettledState(format!(
                    "unsettled recommendation transaction directory in recoverable backup manifest: {dir_str}"
                )));
            }
        }
    }

    // 4. Revalidate semantic format & SQLite parity inertly (immutable=1 read-only).
    let mut recheck_issues = Vec::new();
    let recomputed_format = inspect_objects_format_and_validate(
        &objects_root,
        &manifest.directories,
        &manifest.entries,
        expected_workspace,
        manifest.purpose,
        &mut recheck_issues,
    )?;
    if manifest.purpose == BackupPurpose::PreservationOnly {
        if std::mem::discriminant(&recomputed_format) != std::mem::discriminant(&manifest.format) {
            return Err(WorkspaceBackupError::CorruptBundle(
                "revalidated preservation bundle format variant does not match manifest".into(),
            ));
        }
    } else if recomputed_format != manifest.format {
        return Err(WorkspaceBackupError::CorruptBundle(
            "revalidated bundle format summary does not match manifest".into(),
        ));
    }
    if manifest.purpose == BackupPurpose::RecoverableWorkspace
        && matches!(recomputed_format, BackupFormatSummary::Unresolved { .. })
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "recoverable-workspace bundle cannot have unresolved format".into(),
        ));
    }

    // Verify no sidecar files were created during read-only validation.
    let mut post_validation_paths = BTreeSet::new();
    collect_bundle_object_files(&objects_root, "", &mut post_validation_paths)?;
    if post_validation_paths != expected_paths {
        return Err(WorkspaceBackupError::CorruptBundle(
            "inert validation unexpectedly altered bundle objects directory".into(),
        ));
    }

    Ok(ValidatedWorkspaceBackup {
        bundle_dir: bundle_dir.to_path_buf(),
        manifest,
        seal,
        seal_sha256,
    })
}

fn require_recoverable_workspace(
    validated: &ValidatedWorkspaceBackup,
) -> std::result::Result<(), WorkspaceBackupError> {
    if validated.manifest.purpose != BackupPurpose::RecoverableWorkspace {
        return Err(WorkspaceBackupError::InvalidPurpose(format!(
            "workspace restore requires recoverable-workspace bundle, got {:?}",
            validated.manifest.purpose
        )));
    }
    Ok(())
}

fn materialize_entries_into_dir<F>(
    objects_root: &Path,
    entries: &[InventoryFileEntry],
    dest_dir: &Path,
    mut before_marker: F,
) -> std::result::Result<(), WorkspaceBackupError>
where
    F: FnMut() -> std::result::Result<(), WorkspaceBackupError>,
{
    let private_images_root = dest_dir.join("session-images");
    // Publish all non-marker entries (including session-store/v1.sqlite and external files) BEFORE
    // publishing format.json so format.json never precedes its database.
    let mut marker_entry: Option<&InventoryFileEntry> = None;
    for entry in entries {
        if entry.relative_path == ACTIVATION_MARKER_FILE {
            marker_entry = Some(entry);
            continue;
        }
        let src = objects_root.join(&entry.relative_path);
        let dst = dest_dir.join(&entry.relative_path);
        let private_root = if entry.relative_path.starts_with("session-images/") {
            Some(private_images_root.as_path())
        } else if entry.relative_path == CLAUDE_QUOTA_FILENAME {
            Some(dst.as_path())
        } else {
            None
        };
        let (copied_bytes, copied_sha256) = copy_file_single_link_synced(&src, &dst, private_root)?;
        if copied_bytes != entry.byte_len || copied_sha256 != entry.sha256 {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "restored file verification failed: {}",
                entry.relative_path
            )));
        }
    }
    sync_dir_tree(dest_dir)?;

    before_marker()?;

    if let Some(marker) = marker_entry {
        let src = objects_root.join(&marker.relative_path);
        let dst = dest_dir.join(&marker.relative_path);
        let (copied_bytes, copied_sha256) = copy_file_single_link_synced(&src, &dst, None)?;
        if copied_bytes != marker.byte_len || copied_sha256 != marker.sha256 {
            return Err(WorkspaceBackupError::CorruptBundle(
                "restored format.json verification failed".into(),
            ));
        }
        durable_file::sync_directory(dest_dir)?;
    }
    Ok(())
}

fn verify_restored_workspace_contents(
    dest_root: &Path,
    expected_workspace: &str,
    manifest: &WorkspaceBackupManifest,
) -> std::result::Result<(), WorkspaceBackupError> {
    for entry in &manifest.entries {
        let path = dest_root.join(&entry.relative_path);
        ensure_single_link_regular_file(&path).map_err(|err| {
            WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "restored file failed single-link check ({}): {err}",
                entry.relative_path
            ))
        })?;
        let (actual_bytes, actual_sha256, _) = hash_file_streaming_with_prefix(&path)?;
        if actual_bytes != entry.byte_len || actual_sha256 != entry.sha256 {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "post-restore hash mismatch: {}",
                entry.relative_path
            )));
        }
    }
    if let BackupFormatSummary::Format2Sqlite {
        schema_version,
        epoch,
        generation,
        import_digest,
        total_sessions,
        organization_count,
        deletion_job_count,
        organization_digest,
        transfer_fence_count,
        transfer_fences_digest,
    } = &manifest.format
    {
        let db_path = dest_root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let store = SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(
            &db_path,
            expected_workspace,
        )?;
        store.validate_all_canonical_sessions()?;
        let header = store.header_snapshot()?;
        let (actual_sessions, actual_jobs) = store.total_session_and_deletion_job_counts()?;
        let org_rows = store.export_all_organization_rows()?;
        let actual_org_digest = compute_organization_digest(&org_rows)?;
        let (actual_fence_count, actual_fence_digest) =
            if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
                let (count, digest) = compute_transfer_fences_digest(store.conn())?;
                (Some(count), Some(digest))
            } else {
                (None, None)
            };
        drop(store);
        if header.schema_version != *schema_version
            || header.epoch != *epoch
            || header.generation != *generation
            || header.import_digest.as_deref() != Some(import_digest.as_str())
            || actual_sessions != *total_sessions
            || org_rows.len() != *organization_count
            || actual_jobs != *deletion_job_count
            || actual_org_digest != *organization_digest
            || actual_fence_count != *transfer_fence_count
            || actual_fence_digest != *transfer_fences_digest
        {
            return Err(WorkspaceBackupError::CorruptBundle(
                "post-restore SQLite database metadata or organization digest mismatch".into(),
            ));
        }
    }
    Ok(())
}

/// Restores a validated `recoverable-workspace` backup into an exclusively
/// created, empty, isolated destination directory and validates the restored
/// workspace before returning. Never touches any existing workspace or grants
/// action-grant / live-runtime authority.
pub(crate) fn restore_workspace_backup_isolated(
    backup_dir: &Path,
    expected_workspace: &str,
    dest_dir: &Path,
) -> std::result::Result<IsolatedWorkspaceRestore, WorkspaceBackupError> {
    let validated = validate_workspace_backup(backup_dir, expected_workspace)?;
    require_recoverable_workspace(&validated)?;
    ensure_disjoint_paths(
        backup_dir,
        dest_dir,
        "backup bundle and restore destination",
    )?;

    if std::fs::symlink_metadata(dest_dir).is_ok() {
        return Err(WorkspaceBackupError::Conflict(
            "isolated restore destination already exists; empty destination required".into(),
        ));
    }
    if let Some(parent) = dest_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    create_private_dir_exclusive(dest_dir)?;
    let mut guard = RemoveDirOnDrop::new(dest_dir.to_path_buf());

    let objects_root = backup_dir.join(BUNDLE_OBJECTS_DIR);
    materialize_entries_into_dir(&objects_root, &validated.manifest.entries, dest_dir, || {
        Ok(())
    })?;
    verify_restored_workspace_contents(dest_dir, expected_workspace, &validated.manifest)?;

    let inspection = inspect_workspace_storage_format(dest_dir, expected_workspace);
    match (&validated.manifest.format, &inspection) {
        (
            BackupFormatSummary::LegacyFormat1 { .. },
            WorkspaceStorageInspection::LegacyFormat1Clean,
        )
        | (
            BackupFormatSummary::Format2Sqlite {
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                ..
            },
            WorkspaceStorageInspection::Format2SqliteReady { .. },
        )
        | (
            BackupFormatSummary::Format2Sqlite {
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_V3,
                ..
            },
            WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { .. },
        ) => {}
        _ => {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "restored isolated workspace failed startup inspection: {inspection:?}"
            )));
        }
    }

    if let Some(parent) = dest_dir.parent() {
        durable_file::sync_directory(parent)?;
    }
    guard.disarm();
    Ok(IsolatedWorkspaceRestore {
        restored_files: validated.manifest.entries.len(),
        manifest: validated.manifest,
        seal: validated.seal,
        restored_root: dest_dir.to_path_buf(),
        inspection,
        action_grants_restored: false,
        live_runtime_authority_granted: false,
    })
}

fn clear_destination_durable_entries(
    dest_root: &Path,
) -> std::result::Result<(), WorkspaceBackupError> {
    for entry in std::fs::read_dir(dest_root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(
                "non-UTF-8 entry in destination workspace during replacement".into(),
            ));
        };
        if name_str == ".sidecar.lock" || name_str == RESTORE_FENCE_FILE {
            continue;
        }
        if classify_excluded_name(name_str, false).is_some() {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                "refusing to remove symlink during replacement: {name_str}"
            )));
        }
        if meta.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else {
            ensure_single_link_regular_file(&path).map_err(|err| {
                WorkspaceBackupError::UnsafeFilesystemEntry(format!(
                    "refusing to remove multi-linked file during replacement ({name_str}): {err}"
                ))
            })?;
            std::fs::remove_file(&path)?;
        }
    }
    durable_file::sync_directory(dest_root)?;
    Ok(())
}

/// Replaces an existing quiescent destination workspace from a validated
/// `recoverable-workspace` backup after:
/// 1. Inertly validating the selected backup without touching `dest_root`.
/// 2. Preserving ALL current destination bytes (even if damaged or mid-cutover)
///    in a sealed `preservation-only` bundle under `preservation_parent`.
/// 3. Staging and validating the restored workspace in a disjoint private directory.
/// 4. Publishing a durable `restore-fence.json` inside `dest_root` before any
///    destination replacement so every opener fails closed across crash/restart.
/// 5. Replacing destination files (publishing SQLite/external payloads before
///    `format.json`), revalidating every byte and SQL header/digest, and only
///    then durably releasing `restore-fence.json`.
pub(crate) fn replace_workspace_from_backup(
    backup_dir: &Path,
    expected_workspace: &str,
    dest_root: &Path,
    lease: &WorkspaceLease,
    preservation_parent: &Path,
    now_rfc3339: &str,
) -> std::result::Result<ReplacedWorkspaceRestore, WorkspaceBackupError> {
    replace_workspace_from_backup_with_hook(
        backup_dir,
        expected_workspace,
        dest_root,
        lease,
        preservation_parent,
        now_rfc3339,
        |_| Ok(()),
    )
}

pub(crate) fn replace_workspace_from_backup_with_hook<F>(
    backup_dir: &Path,
    expected_workspace: &str,
    dest_root: &Path,
    lease: &WorkspaceLease,
    preservation_parent: &Path,
    now_rfc3339: &str,
    mut on_boundary: F,
) -> std::result::Result<ReplacedWorkspaceRestore, WorkspaceBackupError>
where
    F: FnMut(ReplaceBoundary) -> std::result::Result<(), WorkspaceBackupError>,
{
    if !is_valid_rfc3339_timestamp(now_rfc3339) {
        return Err(WorkspaceBackupError::InvalidArgument(
            "invalid RFC3339 timestamp".into(),
        ));
    }
    let root_identity = verify_lease_and_root(lease, dest_root)?;
    let selected_backup = validate_workspace_backup(backup_dir, expected_workspace)?;
    require_recoverable_workspace(&selected_backup)?;

    ensure_disjoint_paths(backup_dir, dest_root, "backup bundle and destination")?;
    ensure_disjoint_paths(
        preservation_parent,
        dest_root,
        "preservation parent and destination",
    )?;
    ensure_disjoint_paths(
        preservation_parent,
        backup_dir,
        "preservation parent and selected backup",
    )?;
    std::fs::create_dir_all(preservation_parent)?;

    // Step 1: Preserve current destination bytes (damaged or healthy) BEFORE any replacement.
    let preservation_backup = capture_workspace_backup(
        dest_root,
        expected_workspace,
        lease,
        preservation_parent,
        BackupPurpose::PreservationOnly,
        now_rfc3339,
    )?;

    // Step 2: Stage and validate complete isolated restore before touching dest_root.
    let restore_attempt_id = uuid::Uuid::new_v4().to_string();
    let staging_dir = preservation_parent.join(format!("restore-staging-{restore_attempt_id}"));
    let _staging_guard = RemoveDirOnDrop::new(staging_dir.clone());
    let staged = restore_workspace_backup_isolated(backup_dir, expected_workspace, &staging_dir)?;

    on_boundary(ReplaceBoundary::AfterPreservationBeforeFence)?;

    // Step 3: Publish durable restore-fence.json BEFORE any destination replacement.
    revalidate_lease_and_root(
        lease,
        &root_identity,
        dest_root,
        "before writing restore fence",
    )?;
    check_destination_matches_preservation(
        dest_root,
        &preservation_backup.manifest.directories,
        &preservation_backup.manifest.entries,
        None,
    )?;
    let fence = RestoreFenceRecord {
        fence_version: RESTORE_FENCE_VERSION,
        attempt_id: restore_attempt_id,
        workspace: expected_workspace.to_owned(),
        backup_attempt_id: selected_backup.seal.attempt_id.clone(),
        backup_seal_sha256: selected_backup.seal_sha256.clone(),
        preservation_attempt_id: preservation_backup.seal.attempt_id.clone(),
        preservation_seal_sha256: preservation_backup.seal_sha256.clone(),
        started_at: now_rfc3339.to_owned(),
    };
    let fence_bytes = serde_json::to_vec_pretty(&fence)
        .map_err(|err| WorkspaceBackupError::CorruptBundle(err.to_string()))?;
    if fence_bytes.len() as u64 > MAX_RESTORE_FENCE_BYTES {
        return Err(WorkspaceBackupError::CorruptBundle(
            "restore fence exceeds byte cap".into(),
        ));
    }
    let fence_sha256 = sha256_hex(&fence_bytes);
    let fence_path = dest_root.join(RESTORE_FENCE_FILE);
    let fence_tmp_path = dest_root.join(RESTORE_FENCE_TMP_FILE);
    write_regular_file_synced(&fence_tmp_path, &fence_bytes)?;
    on_boundary(ReplaceBoundary::AfterFenceTempBeforePublish)?;
    durable_file::replace(&fence_tmp_path, &fence_path)?;
    durable_file::sync_directory(dest_root)?;

    on_boundary(ReplaceBoundary::AfterFenceBeforeReplace)?;

    // Step 4: Replace durable destination contents under the active restore fence.
    revalidate_lease_and_root(
        lease,
        &root_identity,
        dest_root,
        "before replacing destination",
    )?;
    check_destination_matches_preservation(
        dest_root,
        &preservation_backup.manifest.directories,
        &preservation_backup.manifest.entries,
        Some((fence_bytes.len() as u64, &fence_sha256)),
    )?;
    clear_destination_durable_entries(dest_root)?;
    materialize_entries_into_dir(
        &staged.restored_root,
        &selected_backup.manifest.entries,
        dest_root,
        || on_boundary(ReplaceBoundary::DuringReplacementBeforeMarker),
    )?;

    // Step 5: Revalidate restored contents and lease BEFORE releasing restore-fence.json.
    verify_restored_workspace_contents(dest_root, expected_workspace, &selected_backup.manifest)?;
    revalidate_lease_and_root(
        lease,
        &root_identity,
        dest_root,
        "before releasing restore fence",
    )?;

    on_boundary(ReplaceBoundary::AfterReplaceBeforeFenceRelease)?;

    remove_if_present_no_follow(&fence_path)?;
    durable_file::sync_directory(dest_root)?;

    let inspection = inspect_workspace_storage_format(dest_root, expected_workspace);
    match (&selected_backup.manifest.format, &inspection) {
        (
            BackupFormatSummary::LegacyFormat1 { .. },
            WorkspaceStorageInspection::LegacyFormat1Clean,
        )
        | (
            BackupFormatSummary::Format2Sqlite {
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                ..
            },
            WorkspaceStorageInspection::Format2SqliteReady { .. },
        )
        | (
            BackupFormatSummary::Format2Sqlite {
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_V3,
                ..
            },
            WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { .. },
        ) => {}
        _ => {
            return Err(WorkspaceBackupError::CorruptBundle(format!(
                "replaced destination failed startup inspection: {inspection:?}"
            )));
        }
    }

    Ok(ReplacedWorkspaceRestore {
        restored_files: selected_backup.manifest.entries.len(),
        selected_backup,
        preservation_backup,
        inspection,
        action_grants_restored: false,
        live_runtime_authority_granted: false,
    })
}

pub(crate) fn read_restore_fence(
    workspace_root: &Path,
) -> std::result::Result<Option<RestoreFenceRecord>, WorkspaceBackupError> {
    let fence_path = workspace_root.join(RESTORE_FENCE_FILE);
    match std::fs::symlink_metadata(&fence_path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(WorkspaceBackupError::Io(err)),
        Ok(_) => {}
    }
    ensure_single_link_regular_file(&fence_path).map_err(|err| {
        WorkspaceBackupError::UnsafeFilesystemEntry(format!("invalid restore-fence.json: {err}"))
    })?;
    let bytes = read_regular_bounded_file(&fence_path, MAX_RESTORE_FENCE_BYTES)
        .map_err(WorkspaceBackupError::CorruptBundle)?;
    let record: RestoreFenceRecord = serde_json::from_slice(&bytes).map_err(|err| {
        WorkspaceBackupError::CorruptBundle(format!("malformed restore-fence.json: {err}"))
    })?;
    if record.fence_version != RESTORE_FENCE_VERSION
        || !is_canonical_uuid(&record.attempt_id)
        || !is_canonical_uuid(&record.backup_attempt_id)
        || !is_sha256_hex(&record.backup_seal_sha256)
        || !is_canonical_uuid(&record.preservation_attempt_id)
        || !is_sha256_hex(&record.preservation_seal_sha256)
        || !is_valid_rfc3339_timestamp(&record.started_at)
    {
        return Err(WorkspaceBackupError::CorruptBundle(
            "invalid fields in restore-fence.json".into(),
        ));
    }
    Ok(Some(record))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_archive::{
        ManagedHookFileRecord, ManagedWorktreeCleanupStatus, ManagedWorktreeRecord, SessionState,
    };
    use crate::session_store::activation::{
        assess_maintenance_recovery, discard_owned_staging, discard_unpublished_restore_fence,
        publish_staged_activation, MaintenanceBlockKind, MaintenanceRecoveryAssessment,
    };
    use crate::session_store::org_parity::{OrganizationMutation, OrganizationMutationIntent};

    const WORKSPACE: &str = "/workspace/backup-restore-1250";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const CHANGED: &str = "2026-01-02T00:00:00Z";
    const ARCHIVED: &str = "2026-01-03T00:00:00Z";
    const ACTIVATED_AT: &str = "2026-02-01T00:00:00Z";
    const BACKUP_AT: &str = "2026-02-02T00:00:00Z";
    const RESTORE_AT: &str = "2026-02-03T00:00:00Z";

    fn legacy_session_doc(id: &str, status: &str) -> serde_json::Value {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            &format!("Session {id}"),
            WORKSPACE,
            status,
            CREATED,
            CHANGED,
        );
        meta.harness = "codex".into();
        if status == "ended" {
            meta.lifecycle = "dead".into();
            meta.lifecycle_phase = "ended".into();
        } else {
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
        }
        let mut doc = serde_json::to_value(meta).unwrap();
        doc["metadataRevision"] = serde_json::json!("1");
        doc
    }

    fn valid_recommendation_json(id: &str, session_id: &str) -> Vec<u8> {
        use crate::taskmaster::{
            Recommendation, RecommendationConfidence, RecommendationStatus, RecommendationType,
            TargetSurface, WorkflowImprovement, WorkflowObservationEvidence,
        };
        use crate::workflow_observations::{Impact, ObservationKind, ObservationSource};
        let rec = Recommendation {
            assessment: None,
            brain_analysis: None,
            id: id.into(),
            workspace_id: WORKSPACE.into(),
            chain_id: "chain-1".into(),
            chain_depth: 0,
            recommendation_type: RecommendationType::ImproveWorkflow,
            status: RecommendationStatus::Proposed,
            priority: Impact::High,
            title: "Improve workflow".into(),
            summary: "Make the obstacle easier to avoid".into(),
            reason: vec!["It recurred".into()],
            evidence: vec![WorkflowObservationEvidence {
                observation_id: format!("observation-{id}"),
                sequence: 1,
                session_id: session_id.into(),
                kind: ObservationKind::Obstacle,
                description: "A recurring obstacle".into(),
                evidence: "Repeated failure".into(),
                problem_area: None,
                reported_impact: Impact::High,
                source: ObservationSource::Peon,
                confidence: 0.9,
                observed_at: CHANGED.into(),
            }],
            repository_evidence: vec![],
            knowledge_evidence: vec![],
            source_session_ids: vec![session_id.into()],
            target_session_id: None,
            suggested_harness_id: None,
            suggested_model: None,
            suggested_working_directory: None,
            suggested_prompt: None,
            confidence: RecommendationConfidence::High,
            requires_approval: false,
            dedupe_key: format!("improve_workflow:v1:tooling:v1:obstacle:{id}"),
            created_at: CREATED.into(),
            updated_at: CHANGED.into(),
            expires_at: None,
            workflow_improvement: WorkflowImprovement {
                proposed_improvement: "Remove obstacle".into(),
                target_surface: TargetSurface::Tooling,
                observation_ids: vec![format!("observation-{id}")],
                recurrence_count: 1,
                affected_session_ids: vec![session_id.into()],
                impact: Impact::High,
                expected_benefit: "Fewer retries".into(),
                supersedes_recommendation_id: None,
                dismissal_watermark: None,
            },
            completion_packet: None,
            audit: None,
            rollup_member_ids: Vec::new(),
            rollup_member_dedupe_keys: Vec::new(),
            rollup_generation: None,
            rolled_up_by: None,
            proposed_change: None,
        };
        serde_json::to_vec(&rec).unwrap()
    }

    const IMAGE_SESSION_ID: &str = "11111111-1111-4111-8111-111111111111";

    fn valid_image_owner_json(session_id: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "owner": IMAGE_OWNER_TAG,
            "session": session_id
        }))
        .unwrap()
    }

    fn seed_format1_workspace(root: &Path, include_optional_stores: bool) {
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        std::fs::create_dir_all(root.join("session-state")).unwrap();

        std::fs::write(
            root.join("sessions/s1.json"),
            serde_json::to_vec_pretty(&legacy_session_doc("s1", "ended")).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("sessions/s2.json"),
            serde_json::to_vec_pretty(&legacy_session_doc("s2", "ended")).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("session-state/s2.json"),
            serde_json::to_vec(&serde_json::json!({
                "version": 2,
                "sessionId": "s2",
                "createdAt": CREATED,
                "state": "archived",
                "favorited": true,
                "archivedAt": ARCHIVED,
                "restoredAt": null,
                "managedWorktree": {
                    "root": "/work/trees/s2",
                    "commonDir": "/work/repo/.git",
                    "branch": "feat/s2",
                    "baseRef": "main",
                    "cleanupStatus": "retained_dirty",
                    "cleanupNote": "dirty files",
                    "hookNote": "installed",
                    "managedHookFiles": [
                        {"relativePath": ".claude/settings.local.json", "sha256": "deadbeef"}
                    ]
                },
                "revision": 3,
                "changedAt": ARCHIVED
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("workspace.json"),
            serde_json::to_vec_pretty(&serde_json::json!({"schema": 1, "notes": "keep"})).unwrap(),
        )
        .unwrap();

        if include_optional_stores {
            std::fs::create_dir_all(root.join("events")).unwrap();
            std::fs::write(
                root.join("events/s2.ndjson"),
                b"{\"event\":\"turn\",\"id\":\"s2\"}\n",
            )
            .unwrap();
            let image_bundle = root.join("session-images").join(IMAGE_SESSION_ID);
            std::fs::create_dir_all(&image_bundle).unwrap();
            std::fs::write(
                image_bundle.join(IMAGE_OWNER_MANIFEST_FILE),
                valid_image_owner_json(IMAGE_SESSION_ID),
            )
            .unwrap();
            std::fs::write(image_bundle.join("0.png"), b"png-data").unwrap();
            std::fs::write(root.join("session-images/.lock"), b"").unwrap();
            std::fs::create_dir_all(root.join("recommendations").join(ROLLUP_TRANSACTION_DIR))
                .unwrap();
            std::fs::write(
                root.join("recommendations/rec-1.json"),
                valid_recommendation_json("rec-1", "s2"),
            )
            .unwrap();
            std::fs::create_dir_all(root.join("workflow-observations")).unwrap();
            std::fs::write(
                root.join("workflow-observations/obs.ndjson"),
                b"{\"seq\":1}\n",
            )
            .unwrap();
            std::fs::write(root.join("workflow-observations/sequence"), b"1").unwrap();
            std::fs::create_dir_all(root.join("capacity")).unwrap();
            std::fs::create_dir_all(root.join("skills")).unwrap();
            std::fs::write(
                root.join(ORIGIN_FILE),
                serde_json::to_vec(&serde_json::json!({"workspace": WORKSPACE})).unwrap(),
            )
            .unwrap();
            std::fs::write(
                root.join(CODEX_HOOK_OBSERVATION_FILE),
                serde_json::to_vec(&serde_json::json!({
                    "fingerprint": "codex-hook-fp-1",
                    "observedAt": CHANGED
                }))
                .unwrap(),
            )
            .unwrap();
        }
    }

    fn seed_format2_workspace_with_post_cutover_writes(root: &Path) -> WorkspaceLease {
        seed_format1_workspace(root, true);
        let lease = WorkspaceLease::acquire(root).unwrap();
        publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();

        // Perform post-cutover SQLite mutations (new session, Favorite toggle, tombstoned row)
        // and then close the store cleanly so no WAL/SHM sidecars remain.
        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let mut store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        store
            .insert_session(legacy_session_doc("s3-post-cutover", "running"))
            .unwrap();
        store
            .apply_organization_mutation(OrganizationMutation {
                id: "s3-post-cutover".into(),
                created_at: CREATED.into(),
                expected_revision: 0,
                now: BACKUP_AT.into(),
                intent: OrganizationMutationIntent::SetFavorited { favorited: true },
            })
            .unwrap();
        store
            .insert_session(legacy_session_doc("s4-tombstone", "ended"))
            .unwrap();
        store
            .conn_mut()
            .execute(
                "UPDATE sessions SET deleted = 1 WHERE id = 's4-tombstone'",
                [],
            )
            .unwrap();
        drop(store);

        // Add post-cutover external payload and excluded runtime files that must never be copied.
        std::fs::write(
            root.join("events/s3-post-cutover.ndjson"),
            b"{\"event\":\"post-cutover\"}\n",
        )
        .unwrap();
        std::fs::write(root.join("runtime-token.txt"), b"secret-token-value").unwrap();
        std::fs::write(root.join("action-grants.cache"), b"ephemeral-grant").unwrap();
        lease
    }

    #[test]
    fn format2_workspace_backup_and_isolated_restore_preserve_post_cutover_writes_org_and_external_payloads(
    ) {
        let work_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        let lease = seed_format2_workspace_with_post_cutover_writes(work_dir.path());
        let captured = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();

        assert_eq!(
            captured.manifest.bundle_version,
            WORKSPACE_BACKUP_BUNDLE_VERSION
        );
        assert_eq!(
            captured.manifest.purpose,
            BackupPurpose::RecoverableWorkspace
        );
        assert!(!captured.manifest.action_grants_restorable);
        assert!(captured.manifest.issues.is_empty());
        assert!(captured
            .manifest
            .missing_optional_namespaces
            .contains(&"branch-documents".to_owned()));
        assert!(captured
            .manifest
            .exclusions
            .iter()
            .any(|e| e.relative_path == ".sidecar.lock" && e.reason == ExclusionReason::Lock));
        assert!(captured
            .manifest
            .exclusions
            .iter()
            .any(|e| e.relative_path == "runtime-token.txt"
                && e.reason == ExclusionReason::RuntimeCredential));
        assert!(captured
            .manifest
            .exclusions
            .iter()
            .any(|e| e.relative_path == "action-grants.cache"
                && e.reason == ExclusionReason::ActionGrant));
        assert!(!captured
            .manifest
            .entries
            .iter()
            .any(|e| e.relative_path.contains("token")
                || e.relative_path.contains("grant")
                || e.relative_path == ".sidecar.lock"));

        match &captured.manifest.format {
            BackupFormatSummary::Format2Sqlite {
                schema_version,
                total_sessions,
                organization_count,
                deletion_job_count,
                ..
            } => {
                assert_eq!(*schema_version, ORDINARY_ORG_PARITY_SCHEMA_VERSION);
                // Includes s1, s2, s3-post-cutover, AND tombstoned s4-tombstone.
                assert_eq!(*total_sessions, 4);
                assert_eq!(*organization_count, 2);
                assert_eq!(*deletion_job_count, 0);
            }
            other => panic!("expected Format2Sqlite summary, got {other:?}"),
        }

        // Inert validation leaves zero SQLite sidecars inside the bundle directory, and
        // Unix bundles enforce owner-only 0o700 directories / 0o600 files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&captured.bundle_dir)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(captured.bundle_dir.join(BUNDLE_OBJECTS_DIR))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(captured.bundle_dir.join(BUNDLE_MANIFEST_FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(captured.bundle_dir.join(BUNDLE_SEAL_FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(
                    captured
                        .bundle_dir
                        .join(BUNDLE_OBJECTS_DIR)
                        .join("session-images")
                        .join(IMAGE_SESSION_ID)
                        .join("0.png")
                )
                .unwrap()
                .permissions()
                .mode()
                    & 0o777,
                0o600
            );
        }
        let validated = validate_workspace_backup(&captured.bundle_dir, WORKSPACE).unwrap();
        assert_eq!(validated.seal_sha256, captured.seal_sha256);
        let bundle_sql_dir = captured
            .bundle_dir
            .join(BUNDLE_OBJECTS_DIR)
            .join(SESSION_STORE_DIR);
        assert!(!bundle_sql_dir.join("v1.sqlite-shm").exists());
        assert!(!bundle_sql_dir.join("v1.sqlite-wal").exists());

        // Restore into an isolated empty destination.
        let isolated_dest = restore_parent.path().join("isolated-workspace");
        let restored =
            restore_workspace_backup_isolated(&captured.bundle_dir, WORKSPACE, &isolated_dest)
                .unwrap();
        assert!(!restored.action_grants_restored);
        assert!(!restored.live_runtime_authority_granted);
        assert!(matches!(
            restored.inspection,
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));
        assert!(!isolated_dest.join("runtime-token.txt").exists());
        assert!(!isolated_dest.join("session-images/.lock").exists());
        assert!(captured
            .manifest
            .exclusions
            .iter()
            .any(|e| e.relative_path == IMAGE_STORE_LOCK_REL && e.reason == ExclusionReason::Lock));
        assert!(isolated_dest.join(CODEX_HOOK_OBSERVATION_FILE).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let images_mode = std::fs::metadata(isolated_dest.join("session-images"))
                .unwrap()
                .permissions()
                .mode();
            let bundle_dir_mode =
                std::fs::metadata(isolated_dest.join("session-images").join(IMAGE_SESSION_ID))
                    .unwrap()
                    .permissions()
                    .mode();
            let image_file_mode = std::fs::metadata(
                isolated_dest
                    .join("session-images")
                    .join(IMAGE_SESSION_ID)
                    .join("0.png"),
            )
            .unwrap()
            .permissions()
            .mode();
            assert_eq!(images_mode & 0o777, 0o700);
            assert_eq!(bundle_dir_mode & 0o777, 0o700);
            assert_eq!(image_file_mode & 0o777, 0o600);
        }
        assert!(!isolated_dest.join("action-grants.cache").exists());
        assert_eq!(
            std::fs::read(isolated_dest.join("events/s3-post-cutover.ndjson")).unwrap(),
            b"{\"event\":\"post-cutover\"}\n"
        );
        assert_eq!(
            std::fs::read(
                isolated_dest
                    .join("session-images")
                    .join(IMAGE_SESSION_ID)
                    .join("0.png")
            )
            .unwrap(),
            b"png-data"
        );
        assert_eq!(
            std::fs::read(isolated_dest.join("recommendations/rec-1.json")).unwrap(),
            valid_recommendation_json("rec-1", "s2")
        );
        assert!(isolated_dest.join(ORIGIN_FILE).exists());
        assert_eq!(
            std::fs::read(isolated_dest.join("workflow-observations/obs.ndjson")).unwrap(),
            b"{\"seq\":1}\n"
        );

        // Verify post-cutover SQLite rows, Favorite, managed worktree, and tombstone preservation.
        let reopened = SchemaV3ParityStore::open_read_only_immutable(
            &isolated_dest
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE),
            WORKSPACE,
        )
        .unwrap();
        let active_ids: Vec<String> = reopened
            .session_identities()
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(active_ids, vec!["s1", "s2", "s3-post-cutover"]);
        assert_eq!(
            reopened.total_session_and_deletion_job_counts().unwrap(),
            (4, 0)
        );
        let orgs = reopened.export_all_organization_rows().unwrap();
        assert_eq!(orgs.len(), 2);
        let s2_org = orgs.iter().find(|r| r.session_id == "s2").unwrap();
        assert!(s2_org.favorited);
        assert_eq!(s2_org.state, SessionState::Archived);
        assert_eq!(
            s2_org.managed_worktree,
            Some(ManagedWorktreeRecord {
                root: "/work/trees/s2".into(),
                common_dir: "/work/repo/.git".into(),
                branch: "feat/s2".into(),
                base_ref: "main".into(),
                cleanup_status: ManagedWorktreeCleanupStatus::RetainedDirty,
                cleanup_note: Some("dirty files".into()),
                hook_note: Some("installed".into()),
                managed_hook_files: vec![ManagedHookFileRecord {
                    relative_path: ".claude/settings.local.json".into(),
                    sha256: "deadbeef".into(),
                }],
            })
        );
        let s3_org = orgs
            .iter()
            .find(|r| r.session_id == "s3-post-cutover")
            .unwrap();
        assert!(s3_org.favorited);
    }

    #[test]
    fn a_saved_brain_analysis_is_backed_up_and_restored_with_the_workspace() {
        let work = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        let restores = tempfile::tempdir().unwrap();
        seed_format1_workspace(work.path(), false);
        std::fs::write(work.path().join("brain-analysis.json"), "{\"runs\":[]}").unwrap();
        let lease = WorkspaceLease::acquire(work.path()).unwrap();

        let captured = capture_workspace_backup(
            work.path(),
            WORKSPACE,
            &lease,
            backups.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let restored = restores.path().join("restored");
        restore_workspace_backup_isolated(&captured.bundle_dir, WORKSPACE, &restored).unwrap();

        assert_eq!(
            std::fs::read(restored.join("brain-analysis.json")).unwrap(),
            b"{\"runs\":[]}"
        );
    }

    #[test]
    fn a_saved_claude_quota_snapshot_is_backed_up_and_restored_with_the_workspace() {
        let work = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        let restores = tempfile::tempdir().unwrap();
        seed_format1_workspace(work.path(), false);
        let payload = br#"{"schemaVersion":1,"commandDigest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","observedAt":"2027-01-01T00:00:00Z","windows":[{"bucket":"claude-code","remainingPercent":80.0,"minutes":300,"resetsAt":null}]}"#;
        std::fs::write(work.path().join(CLAUDE_QUOTA_FILENAME), payload).unwrap();
        let orphan_tmp = ".claude-quota-0123456789abcdef0123456789abcdef.tmp";
        std::fs::write(work.path().join(orphan_tmp), b"incomplete staged write").unwrap();
        let lease = WorkspaceLease::acquire(work.path()).unwrap();

        let captured = capture_workspace_backup(
            work.path(),
            WORKSPACE,
            &lease,
            backups.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        assert!(captured
            .manifest
            .exclusions
            .iter()
            .any(|e| e.relative_path == orphan_tmp && e.reason == ExclusionReason::TransientRelay));
        let restored = restores.path().join("restored");
        restore_workspace_backup_isolated(&captured.bundle_dir, WORKSPACE, &restored).unwrap();

        assert_eq!(
            std::fs::read(restored.join(CLAUDE_QUOTA_FILENAME)).unwrap(),
            payload
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(restored.join(CLAUDE_QUOTA_FILENAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert!(!restored.join(orphan_tmp).exists());
    }

    #[test]
    fn format1_workspace_backup_and_isolated_restore_record_missing_optional_namespaces() {
        let work_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        seed_format1_workspace(work_dir.path(), false);
        let lease = WorkspaceLease::acquire(work_dir.path()).unwrap();

        let captured = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();

        assert_eq!(
            captured.manifest.format,
            BackupFormatSummary::LegacyFormat1 {
                session_files: 2,
                organization_files: 1,
            }
        );
        assert_eq!(
            captured.manifest.missing_optional_namespaces,
            vec![
                "events",
                "session-images",
                "recommendations",
                "workflow-observations",
                "branch-documents",
                "capacity",
                "skills",
            ]
        );

        let isolated = restore_parent.path().join("legacy-restored");
        let restored =
            restore_workspace_backup_isolated(&captured.bundle_dir, WORKSPACE, &isolated).unwrap();
        assert_eq!(
            restored.inspection,
            WorkspaceStorageInspection::LegacyFormat1Clean
        );
        assert_eq!(
            std::fs::read(isolated.join("sessions/s1.json")).unwrap(),
            std::fs::read(work_dir.path().join("sessions/s1.json")).unwrap()
        );
    }

    #[test]
    fn retained_evidence_and_preservation_only_capture_damage_and_refuse_restore() {
        let local_src = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let restore_parent = tempfile::tempdir().unwrap();

        // Retained-evidence: readable malformed legacy files are kept as raw exclude-only evidence.
        seed_format1_workspace(local_src.path(), false);
        std::fs::write(local_src.path().join("sessions/corrupt.json"), b"{not-json").unwrap();
        std::fs::write(
            local_src.path().join("session-state/bad-org.json"),
            b"{\"version\":99}",
        )
        .unwrap();
        let local_lease = WorkspaceLease::acquire(local_src.path()).unwrap();

        // RecoverableWorkspace must reject malformed legacy records.
        let rec_err = capture_workspace_backup(
            local_src.path(),
            WORKSPACE,
            &local_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap_err();
        assert!(matches!(rec_err, WorkspaceBackupError::CorruptBundle(_)));

        // RetainedEvidence succeeds and records exclude-only issues.
        let retained = capture_workspace_backup(
            local_src.path(),
            WORKSPACE,
            &local_lease,
            backup_parent.path(),
            BackupPurpose::RetainedEvidence,
            BACKUP_AT,
        )
        .unwrap();
        assert_eq!(retained.manifest.purpose, BackupPurpose::RetainedEvidence);
        assert_eq!(retained.manifest.issues.len(), 2);
        assert!(
            retained
                .manifest
                .issues
                .iter()
                .all(|i| i.code == "malformed"
                    && i.disposition == BackupIssueDisposition::ExcludeOnly)
        );

        // RetainedEvidence cannot be used for isolated restore or replacement.
        let err = restore_workspace_backup_isolated(
            &retained.bundle_dir,
            WORKSPACE,
            &restore_parent.path().join("cannot-restore-retained"),
        )
        .unwrap_err();
        assert!(matches!(err, WorkspaceBackupError::InvalidPurpose(_)));

        // PreservationOnly captures damaged mid-cutover state cleanly, but refuses restore.
        let damaged = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(damaged.path().join(SESSION_STORE_DIR)).unwrap();
        std::fs::write(
            damaged
                .path()
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE),
            b"truncated-sqlite-bytes",
        )
        .unwrap();
        std::fs::write(damaged.path().join(ACTIVATION_MARKER_TMP_FILE), b"{partial").unwrap();
        std::fs::write(damaged.path().join("unknown-stray.bin"), b"raw-bytes").unwrap();
        let damaged_lease = WorkspaceLease::acquire(damaged.path()).unwrap();

        let preserved = capture_workspace_backup(
            damaged.path(),
            WORKSPACE,
            &damaged_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert_eq!(preserved.manifest.purpose, BackupPurpose::PreservationOnly);
        assert!(matches!(
            preserved.manifest.format,
            BackupFormatSummary::Unresolved { .. }
        ));
        assert!(preserved
            .manifest
            .entries
            .iter()
            .any(|e| e.relative_path == "unknown-stray.bin"));

        let pres_err = restore_workspace_backup_isolated(
            &preserved.bundle_dir,
            WORKSPACE,
            &restore_parent.path().join("cannot-restore-preserved"),
        )
        .unwrap_err();
        assert!(matches!(pres_err, WorkspaceBackupError::InvalidPurpose(_)));
    }

    #[test]
    fn capture_blocks_unsettled_auxiliaries_unknown_entries_drift_unsealed_attempts_and_unsafe_links(
    ) {
        let work_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let lease = seed_format2_workspace_with_post_cutover_writes(work_dir.path());

        // 1. Overlapping backup parent inside workspace root is refused without creating it.
        let nested_parent = work_dir.path().join("nested-backups");
        let overlap_err = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            &nested_parent,
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap_err();
        assert!(matches!(overlap_err, WorkspaceBackupError::Conflict(_)));
        assert!(
            !nested_parent.exists(),
            "rejected overlapping backup_parent must not be created inside workspace_root"
        );

        // 2. Stray SQLite WAL sidecar blocks closed-store recoverable capture.
        let wal_path = work_dir
            .path()
            .join(SESSION_STORE_DIR)
            .join("v1.sqlite-wal");
        std::fs::write(&wal_path, b"dirty-wal").unwrap();
        let wal_err = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap_err();
        assert!(matches!(wal_err, WorkspaceBackupError::UnsettledState(_)));
        std::fs::remove_file(&wal_path).unwrap();

        // 3. Unsettled recommendation transaction journal blocks recoverable capture.
        let tx_dir = work_dir
            .path()
            .join("recommendations")
            .join(ROLLUP_TRANSACTION_DIR);
        std::fs::create_dir_all(&tx_dir).unwrap();
        std::fs::write(tx_dir.join("tx.json"), b"{}").unwrap();
        let tx_err = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap_err();
        assert!(matches!(tx_err, WorkspaceBackupError::UnsettledState(_)));
        std::fs::remove_dir_all(&tx_dir).unwrap();

        // 4. Unknown top-level workspace entry blocks recoverable capture (never silently skipped).
        let stray = work_dir.path().join("unknown-extra.dat");
        std::fs::write(&stray, b"extra").unwrap();
        let unknown_err = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap_err();
        assert!(matches!(
            unknown_err,
            WorkspaceBackupError::UnexpectedWorkspaceEntry(_)
        ));
        std::fs::remove_file(&stray).unwrap();

        // 5. Unix symlink and multi-link hardlink are rejected.
        #[cfg(unix)]
        {
            let link_path = work_dir.path().join("events/evil-link.ndjson");
            std::os::unix::fs::symlink(work_dir.path().join("workspace.json"), &link_path).unwrap();
            let sym_err = capture_workspace_backup(
                work_dir.path(),
                WORKSPACE,
                &lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            )
            .unwrap_err();
            assert!(matches!(
                sym_err,
                WorkspaceBackupError::UnsafeFilesystemEntry(_)
            ));
            std::fs::remove_file(&link_path).unwrap();

            let hlink_path = work_dir.path().join("events/hardlink.ndjson");
            std::fs::hard_link(work_dir.path().join("workspace.json"), &hlink_path).unwrap();
            let hl_err = capture_workspace_backup(
                work_dir.path(),
                WORKSPACE,
                &lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            )
            .unwrap_err();
            assert!(matches!(
                hl_err,
                WorkspaceBackupError::UnsafeFilesystemEntry(_)
            ));
            std::fs::remove_file(&hlink_path).unwrap();
        }

        // 6. Concurrent source drift mid-capture aborts without publishing seal.json.
        let drift_parent = tempfile::tempdir().unwrap();
        let drift_err = capture_workspace_backup_with_hook(
            work_dir.path(),
            WORKSPACE,
            &lease,
            drift_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
            |boundary| {
                if boundary == CaptureBoundary::AfterCopyBeforeDriftRecheck {
                    std::fs::write(work_dir.path().join("events/late-write.ndjson"), b"{}\n")
                        .unwrap();
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(
            drift_err,
            WorkspaceBackupError::SourceDrift { .. }
        ));
        let unsealed_bundle = std::fs::read_dir(drift_parent.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(matches!(
            validate_workspace_backup(&unsealed_bundle, WORKSPACE),
            Err(WorkspaceBackupError::MissingSeal(_))
        ));

        // 7. Interruption immediately before seal publication leaves an unsealed invalid attempt.
        let unsealed_parent = tempfile::tempdir().unwrap();
        let fault_err = capture_workspace_backup_with_hook(
            work_dir.path(),
            WORKSPACE,
            &lease,
            unsealed_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
            |boundary| {
                if boundary == CaptureBoundary::BeforeSeal {
                    return Err(WorkspaceBackupError::CaptureFault(boundary));
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(matches!(
            fault_err,
            WorkspaceBackupError::CaptureFault(CaptureBoundary::BeforeSeal)
        ));
        let partial_bundle = std::fs::read_dir(unsealed_parent.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(matches!(
            validate_workspace_backup(&partial_bundle, WORKSPACE),
            Err(WorkspaceBackupError::MissingSeal(_))
        ));
    }

    #[test]
    fn inert_validation_rejects_corruption_unlisted_files_wrong_workspace_and_unsupported_schema() {
        let work_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let lease = seed_format2_workspace_with_post_cutover_writes(work_dir.path());
        let captured = capture_workspace_backup(
            work_dir.path(),
            WORKSPACE,
            &lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();

        // Wrong workspace rejected.
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, "/workspace/other"),
            Err(WorkspaceBackupError::WorkspaceMismatch(_))
        ));

        // Unlisted file in objects/ rejected.
        let extra = captured
            .bundle_dir
            .join(BUNDLE_OBJECTS_DIR)
            .join("events/smuggled.ndjson");
        std::fs::write(&extra, b"smuggled").unwrap();
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, WORKSPACE),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        std::fs::remove_file(&extra).unwrap();

        // Tampered external payload byte rejected.
        let payload = captured
            .bundle_dir
            .join(BUNDLE_OBJECTS_DIR)
            .join("events/s2.ndjson");
        let original_payload = std::fs::read(&payload).unwrap();
        std::fs::write(&payload, b"tampered-bytes").unwrap();
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, WORKSPACE),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        std::fs::write(&payload, &original_payload).unwrap();
        assert!(validate_workspace_backup(&captured.bundle_dir, WORKSPACE).is_ok());

        // Unsupported schema-1 SQLite database substituted even with re-signed manifest/seal rejected.
        let v1_dir = tempfile::tempdir().unwrap();
        let v1_path = v1_dir.path().join("v1.sqlite");
        crate::session_store::org_parity::create_legacy_schema_v1_fixture(&v1_path, WORKSPACE);
        let bundle_db = captured
            .bundle_dir
            .join(BUNDLE_OBJECTS_DIR)
            .join(SESSION_STORE_DIR)
            .join(FINAL_DATABASE_FILE);
        let original_db = std::fs::read(&bundle_db).unwrap();
        let original_manifest_bytes =
            std::fs::read(captured.bundle_dir.join(BUNDLE_MANIFEST_FILE)).unwrap();
        let original_seal_bytes =
            std::fs::read(captured.bundle_dir.join(BUNDLE_SEAL_FILE)).unwrap();

        // Unsupported bundleVersion in seal rejected.
        let mut bad_ver_seal = captured.seal.clone();
        bad_ver_seal.bundle_version = "orkworks.workspace-backup.v99".into();
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_SEAL_FILE),
            serde_json::to_vec_pretty(&bad_ver_seal).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, WORKSPACE),
            Err(WorkspaceBackupError::UnsupportedVersion(_))
        ));
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_SEAL_FILE),
            &original_seal_bytes,
        )
        .unwrap();

        // Forged actionGrantsRestorable: true rejected even when re-sealed.
        let mut grant_manifest = captured.manifest.clone();
        grant_manifest.action_grants_restorable = true;
        let grant_manifest_bytes = serde_json::to_vec_pretty(&grant_manifest).unwrap();
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_MANIFEST_FILE),
            &grant_manifest_bytes,
        )
        .unwrap();
        let mut grant_seal = captured.seal.clone();
        grant_seal.manifest_bytes = grant_manifest_bytes.len() as u64;
        grant_seal.manifest_sha256 = sha256_hex(&grant_manifest_bytes);
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_SEAL_FILE),
            serde_json::to_vec_pretty(&grant_seal).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, WORKSPACE),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_MANIFEST_FILE),
            &original_manifest_bytes,
        )
        .unwrap();
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_SEAL_FILE),
            &original_seal_bytes,
        )
        .unwrap();
        assert!(validate_workspace_backup(&captured.bundle_dir, WORKSPACE).is_ok());

        std::fs::copy(&v1_path, &bundle_db).unwrap();
        let (v1_bytes, v1_sha, _) = hash_file_streaming_with_prefix(&bundle_db).unwrap();
        let mut forged_manifest = captured.manifest.clone();
        let mut delta: i128 = 0;
        for e in &mut forged_manifest.entries {
            if e.relative_path == format!("{SESSION_STORE_DIR}/{FINAL_DATABASE_FILE}") {
                delta = i128::from(v1_bytes) - i128::from(e.byte_len);
                e.byte_len = v1_bytes;
                e.sha256 = v1_sha.clone();
            }
        }
        forged_manifest.total_object_bytes =
            u64::try_from(i128::from(forged_manifest.total_object_bytes) + delta).unwrap();
        let forged_manifest_bytes = serde_json::to_vec_pretty(&forged_manifest).unwrap();
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_MANIFEST_FILE),
            &forged_manifest_bytes,
        )
        .unwrap();
        let mut forged_seal = captured.seal.clone();
        forged_seal.manifest_bytes = forged_manifest_bytes.len() as u64;
        forged_seal.manifest_sha256 = sha256_hex(&forged_manifest_bytes);
        forged_seal.total_object_bytes = forged_manifest.total_object_bytes;
        std::fs::write(
            captured.bundle_dir.join(BUNDLE_SEAL_FILE),
            serde_json::to_vec_pretty(&forged_seal).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_workspace_backup(&captured.bundle_dir, WORKSPACE),
            Err(WorkspaceBackupError::UnsupportedVersion(_))
        ));
        let _ = original_db;
    }

    #[test]
    fn replace_workspace_rejects_replaced_lease_and_supports_format1_recovery_replacement() {
        // 1. Capture a clean format-1 recoverable backup.
        let legacy_src = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        seed_format1_workspace(legacy_src.path(), true);
        let legacy_lease = WorkspaceLease::acquire(legacy_src.path()).unwrap();
        let legacy_backup = capture_workspace_backup(
            legacy_src.path(),
            WORKSPACE,
            &legacy_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        drop(legacy_lease);

        // 2. Replace a damaged format-2 destination explicitly with the captured format-1 point.
        let dest = tempfile::tempdir().unwrap();
        let lease = seed_format2_workspace_with_post_cutover_writes(dest.path());
        std::fs::write(
            dest.path()
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE),
            b"damaged-db",
        )
        .unwrap();
        let pres_parent = tempfile::tempdir().unwrap();
        let replaced = replace_workspace_from_backup(
            &legacy_backup.bundle_dir,
            WORKSPACE,
            dest.path(),
            &lease,
            pres_parent.path(),
            RESTORE_AT,
        )
        .unwrap();
        assert_eq!(
            replaced.inspection,
            WorkspaceStorageInspection::LegacyFormat1Clean
        );
        assert!(!dest.path().join(ACTIVATION_MARKER_FILE).exists());
        assert!(!dest.path().join(SESSION_STORE_DIR).exists());
        assert!(read_restore_fence(dest.path()).unwrap().is_none());
        assert!(
            validate_workspace_backup(&replaced.preservation_backup.bundle_dir, WORKSPACE).is_ok()
        );

        // 3. On Unix, replacing .sidecar.lock before replacement aborts with LeaseMismatch
        //    while leaving restore-fence.json intact (fail closed).
        #[cfg(unix)]
        {
            let lease_dest = tempfile::tempdir().unwrap();
            let dest_lease = seed_format2_workspace_with_post_cutover_writes(lease_dest.path());
            let pres_parent_2 = tempfile::tempdir().unwrap();
            let err = replace_workspace_from_backup_with_hook(
                &legacy_backup.bundle_dir,
                WORKSPACE,
                lease_dest.path(),
                &dest_lease,
                pres_parent_2.path(),
                RESTORE_AT,
                |boundary| {
                    if boundary == ReplaceBoundary::AfterFenceBeforeReplace {
                        let lock = lease_dest.path().join(".sidecar.lock");
                        std::fs::remove_file(&lock).unwrap();
                        std::fs::write(&lock, b"stolen").unwrap();
                    }
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(matches!(err, WorkspaceBackupError::LeaseMismatch(_)));
            assert!(matches!(
                inspect_workspace_storage_format(lease_dest.path(), WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::RestoreFencePresent,
                    ..
                }
            ));
        }
    }

    #[test]
    fn replace_workspace_preserves_damaged_destination_and_enforces_restore_fence_across_boundaries(
    ) {
        let src_dir = tempfile::tempdir().unwrap();
        let backup_parent = tempfile::tempdir().unwrap();
        let src_lease = seed_format2_workspace_with_post_cutover_writes(src_dir.path());
        let selected_backup = capture_workspace_backup(
            src_dir.path(),
            WORKSPACE,
            &src_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        drop(src_lease);

        let make_damaged_dest = || {
            let dest = tempfile::tempdir().unwrap();
            let lease = seed_format2_workspace_with_post_cutover_writes(dest.path());
            // Damage destination SQLite + add mid-cutover temp + stray file.
            std::fs::write(
                dest.path()
                    .join(SESSION_STORE_DIR)
                    .join(FINAL_DATABASE_FILE),
                b"corrupted-after-incident",
            )
            .unwrap();
            std::fs::write(dest.path().join(ACTIVATION_MARKER_TMP_FILE), b"{half").unwrap();
            std::fs::write(dest.path().join("incident-artifact.log"), b"preserved-me").unwrap();
            (dest, lease)
        };

        // Boundary 1: AfterPreservationBeforeFence -> dest untouched, preservation bundle sealed, no fence.
        {
            let (dest, lease) = make_damaged_dest();
            let pres_parent = tempfile::tempdir().unwrap();
            let err = replace_workspace_from_backup_with_hook(
                &selected_backup.bundle_dir,
                WORKSPACE,
                dest.path(),
                &lease,
                pres_parent.path(),
                RESTORE_AT,
                |b| {
                    if b == ReplaceBoundary::AfterPreservationBeforeFence {
                        return Err(WorkspaceBackupError::ReplaceFault(b));
                    }
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(matches!(
                err,
                WorkspaceBackupError::ReplaceFault(ReplaceBoundary::AfterPreservationBeforeFence)
            ));
            assert!(read_restore_fence(dest.path()).unwrap().is_none());
            assert_eq!(
                std::fs::read(dest.path().join("incident-artifact.log")).unwrap(),
                b"preserved-me"
            );
            let pres_bundle = std::fs::read_dir(pres_parent.path())
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("backup-")
                })
                .unwrap();
            let validated_pres = validate_workspace_backup(&pres_bundle, WORKSPACE).unwrap();
            assert_eq!(
                validated_pres.manifest.purpose,
                BackupPurpose::PreservationOnly
            );
            assert!(validated_pres
                .manifest
                .entries
                .iter()
                .any(|e| e.relative_path == "incident-artifact.log"));
        }

        // Boundary 2: AfterFenceBeforeReplace -> restore-fence.json blocks openers even while old format.json remains.
        {
            let (dest, lease) = make_damaged_dest();
            let pres_parent = tempfile::tempdir().unwrap();
            let err = replace_workspace_from_backup_with_hook(
                &selected_backup.bundle_dir,
                WORKSPACE,
                dest.path(),
                &lease,
                pres_parent.path(),
                RESTORE_AT,
                |b| {
                    if b == ReplaceBoundary::AfterFenceBeforeReplace {
                        return Err(WorkspaceBackupError::ReplaceFault(b));
                    }
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(matches!(
                err,
                WorkspaceBackupError::ReplaceFault(ReplaceBoundary::AfterFenceBeforeReplace)
            ));
            assert!(dest.path().join(ACTIVATION_MARKER_FILE).exists());
            let fence = read_restore_fence(dest.path()).unwrap().unwrap();
            assert_eq!(fence.backup_seal_sha256, selected_backup.seal_sha256);
            assert!(matches!(
                inspect_workspace_storage_format(dest.path(), WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::RestoreFencePresent,
                    ..
                }
            ));
        }

        // Boundary 3: DuringReplacementBeforeMarker -> SQLite written, format.json not yet published, fence blocks openers.
        {
            let (dest, lease) = make_damaged_dest();
            let pres_parent = tempfile::tempdir().unwrap();
            let err = replace_workspace_from_backup_with_hook(
                &selected_backup.bundle_dir,
                WORKSPACE,
                dest.path(),
                &lease,
                pres_parent.path(),
                RESTORE_AT,
                |b| {
                    if b == ReplaceBoundary::DuringReplacementBeforeMarker {
                        return Err(WorkspaceBackupError::ReplaceFault(b));
                    }
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(matches!(
                err,
                WorkspaceBackupError::ReplaceFault(ReplaceBoundary::DuringReplacementBeforeMarker)
            ));
            assert!(dest
                .path()
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE)
                .exists());
            assert!(!dest.path().join(ACTIVATION_MARKER_FILE).exists());
            assert!(matches!(
                inspect_workspace_storage_format(dest.path(), WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::RestoreFencePresent,
                    ..
                }
            ));
        }

        // Boundary 4: AfterReplaceBeforeFenceRelease -> fence still blocks openers until explicit release.
        {
            let (dest, lease) = make_damaged_dest();
            let pres_parent = tempfile::tempdir().unwrap();
            let err = replace_workspace_from_backup_with_hook(
                &selected_backup.bundle_dir,
                WORKSPACE,
                dest.path(),
                &lease,
                pres_parent.path(),
                RESTORE_AT,
                |b| {
                    if b == ReplaceBoundary::AfterReplaceBeforeFenceRelease {
                        return Err(WorkspaceBackupError::ReplaceFault(b));
                    }
                    Ok(())
                },
            )
            .unwrap_err();
            assert!(matches!(
                err,
                WorkspaceBackupError::ReplaceFault(ReplaceBoundary::AfterReplaceBeforeFenceRelease)
            ));
            assert!(matches!(
                inspect_workspace_storage_format(dest.path(), WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::RestoreFencePresent,
                    ..
                }
            ));

            // Subsequent authorized recovery replacement succeeds over the fenced destination!
            let pres_parent_2 = tempfile::tempdir().unwrap();
            let recovered = replace_workspace_from_backup(
                &selected_backup.bundle_dir,
                WORKSPACE,
                dest.path(),
                &lease,
                pres_parent_2.path(),
                RESTORE_AT,
            )
            .unwrap();
            assert!(read_restore_fence(dest.path()).unwrap().is_none());
            assert!(matches!(
                recovered.inspection,
                WorkspaceStorageInspection::Format2SqliteReady { .. }
            ));
            assert!(!recovered.action_grants_restored);
            assert!(!recovered.live_runtime_authority_granted);
            assert!(!dest.path().join("incident-artifact.log").exists());
            // Both selected backup and preservation bundle remain intact and valid.
            assert!(validate_workspace_backup(&selected_backup.bundle_dir, WORKSPACE).is_ok());
            assert!(validate_workspace_backup(
                &recovered.preservation_backup.bundle_dir,
                WORKSPACE
            )
            .is_ok());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(dest.path().join("session-images"))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o700
                );
                assert_eq!(
                    std::fs::metadata(dest.path().join("session-images").join(IMAGE_SESSION_ID))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o777,
                    0o700
                );
            }
        }
    }

    #[test]
    fn backup_enforces_reader_schema_preserves_oversized_damage_and_detects_empty_session_store() {
        let backup_parent = tempfile::tempdir().unwrap();

        // 1. Minimal stub session JSON missing required SessionMetadata fields is rejected for
        //    recoverable capture and retained as exclude-only malformed evidence otherwise.
        let stub_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(stub_ws.path(), false);
        std::fs::write(
            stub_ws.path().join("sessions/stub-1.json"),
            b"{\"id\":\"stub-1\",\"createdAt\":\"2026-01-01T00:00:00Z\"}",
        )
        .unwrap();
        let stub_lease = WorkspaceLease::acquire(stub_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                stub_ws.path(),
                WORKSPACE,
                &stub_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let stub_retained = capture_workspace_backup(
            stub_ws.path(),
            WORKSPACE,
            &stub_lease,
            backup_parent.path(),
            BackupPurpose::RetainedEvidence,
            BACKUP_AT,
        )
        .unwrap();
        assert!(stub_retained
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == "sessions/stub-1.json"
                && i.code == "malformed"
                && i.disposition == BackupIssueDisposition::ExcludeOnly));

        // 2. Oversized legacy session and organization files are rejected for recoverable capture
        //    but cleanly preserved in PreservationOnly and RetainedEvidence (never blocking restore).
        let huge_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(huge_ws.path(), false);
        let oversized_session = vec![b'x'; super::super::MAX_RECORD + 128];
        let oversized_org = vec![b'y'; 4097];
        std::fs::write(
            huge_ws.path().join("sessions/huge.json"),
            &oversized_session,
        )
        .unwrap();
        std::fs::write(
            huge_ws.path().join("session-state/huge.json"),
            &oversized_org,
        )
        .unwrap();
        let huge_lease = WorkspaceLease::acquire(huge_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                huge_ws.path(),
                WORKSPACE,
                &huge_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let huge_preserved = capture_workspace_backup(
            huge_ws.path(),
            WORKSPACE,
            &huge_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(huge_preserved
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == "sessions/huge.json" && i.code == "malformed"));
        assert!(huge_preserved
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == "session-state/huge.json" && i.code == "malformed"));
        assert!(validate_workspace_backup(&huge_preserved.bundle_dir, WORKSPACE).is_ok());

        // A healthy Format-1 backup can still replace the destination containing oversized damage.
        let healthy_src = tempfile::tempdir().unwrap();
        seed_format1_workspace(healthy_src.path(), false);
        let healthy_lease = WorkspaceLease::acquire(healthy_src.path()).unwrap();
        let healthy_backup = capture_workspace_backup(
            healthy_src.path(),
            WORKSPACE,
            &healthy_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let pres_parent = tempfile::tempdir().unwrap();
        let replaced = replace_workspace_from_backup(
            &healthy_backup.bundle_dir,
            WORKSPACE,
            huge_ws.path(),
            &huge_lease,
            pres_parent.path(),
            RESTORE_AT,
        )
        .unwrap();
        assert_eq!(
            replaced.inspection,
            WorkspaceStorageInspection::LegacyFormat1Clean
        );
        assert!(!huge_ws.path().join("sessions/huge.json").exists());

        // 3. Empty session-store/ directory without format.json blocks clean Format-1 capture
        //    and is preserved as Unresolved in PreservationOnly.
        let empty_sql_dir_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(empty_sql_dir_ws.path(), false);
        std::fs::create_dir(empty_sql_dir_ws.path().join(SESSION_STORE_DIR)).unwrap();
        let empty_sql_lease = WorkspaceLease::acquire(empty_sql_dir_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                empty_sql_dir_ws.path(),
                WORKSPACE,
                &empty_sql_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::UnsettledState(_))
        ));
        assert!(matches!(
            capture_workspace_backup(
                empty_sql_dir_ws.path(),
                WORKSPACE,
                &empty_sql_lease,
                backup_parent.path(),
                BackupPurpose::RetainedEvidence,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::UnexpectedWorkspaceEntry(_))
        ));
        let empty_sql_preserved = capture_workspace_backup(
            empty_sql_dir_ws.path(),
            WORKSPACE,
            &empty_sql_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(empty_sql_preserved
            .manifest
            .directories
            .contains(&SESSION_STORE_DIR.to_owned()));
        assert!(matches!(
            empty_sql_preserved.manifest.format,
            BackupFormatSummary::Unresolved { .. }
        ));
        assert!(validate_workspace_backup(&empty_sql_preserved.bundle_dir, WORKSPACE).is_ok());

        // 4. Malformed codex-hook-observation.json is rejected for recoverable capture
        //    and preserved in PreservationOnly.
        let bad_obs_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(bad_obs_ws.path(), false);
        std::fs::write(
            bad_obs_ws.path().join(CODEX_HOOK_OBSERVATION_FILE),
            b"{bad-json",
        )
        .unwrap();
        let bad_obs_lease = WorkspaceLease::acquire(bad_obs_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_obs_ws.path(),
                WORKSPACE,
                &bad_obs_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let bad_obs_preserved = capture_workspace_backup(
            bad_obs_ws.path(),
            WORKSPACE,
            &bad_obs_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(bad_obs_preserved
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == CODEX_HOOK_OBSERVATION_FILE && i.code == "malformed"));

        // 5. Semantically damaged canonical SQLite sessions.metadata ('{}') passes json_valid
        //    and quick_check, but must be rejected for RecoverableWorkspace capture while still
        //    being preserved cleanly in PreservationOnly.
        let bad_sql_ws = tempfile::tempdir().unwrap();
        let bad_sql_lease = seed_format2_workspace_with_post_cutover_writes(bad_sql_ws.path());
        {
            let db_path = bad_sql_ws
                .path()
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE);
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute("UPDATE sessions SET metadata = '{}' WHERE id = 's1'", [])
                .unwrap();
        }
        assert!(matches!(
            capture_workspace_backup(
                bad_sql_ws.path(),
                WORKSPACE,
                &bad_sql_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let bad_sql_preserved = capture_workspace_backup(
            bad_sql_ws.path(),
            WORKSPACE,
            &bad_sql_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(matches!(
            bad_sql_preserved.manifest.format,
            BackupFormatSummary::Unresolved { .. }
        ));
        assert!(validate_workspace_backup(&bad_sql_preserved.bundle_dir, WORKSPACE).is_ok());

        // 6. Stub recommendation JSON missing required Recommendation fields is rejected for
        //    RecoverableWorkspace and preserved cleanly in PreservationOnly.
        let bad_rec_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(bad_rec_ws.path(), false);
        std::fs::create_dir_all(bad_rec_ws.path().join("recommendations")).unwrap();
        std::fs::write(
            bad_rec_ws.path().join("recommendations/rec-stub.json"),
            b"{\"id\":\"rec-stub\"}",
        )
        .unwrap();
        let bad_rec_lease = WorkspaceLease::acquire(bad_rec_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_rec_ws.path(),
                WORKSPACE,
                &bad_rec_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let bad_rec_preserved = capture_workspace_backup(
            bad_rec_ws.path(),
            WORKSPACE,
            &bad_rec_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(bad_rec_preserved
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == "recommendations/rec-stub.json" && i.code == "malformed"));

        // 7. Empty child directory inside session-store/ (e.g. session-store/staging/) must
        //    block RecoverableWorkspace Format-2 capture (matching activation.rs) while being
        //    preserved as Unresolved in PreservationOnly.
        let child_dir_ws = tempfile::tempdir().unwrap();
        let child_dir_lease = seed_format2_workspace_with_post_cutover_writes(child_dir_ws.path());
        std::fs::create_dir(child_dir_ws.path().join(SESSION_STORE_DIR).join("staging")).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                child_dir_ws.path(),
                WORKSPACE,
                &child_dir_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::UnsettledState(_))
        ));
        let child_dir_preserved = capture_workspace_backup(
            child_dir_ws.path(),
            WORKSPACE,
            &child_dir_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(child_dir_preserved
            .manifest
            .directories
            .contains(&"session-store/staging".to_owned()));
        assert!(matches!(
            child_dir_preserved.manifest.format,
            BackupFormatSummary::Unresolved { .. }
        ));
        assert!(validate_workspace_backup(&child_dir_preserved.bundle_dir, WORKSPACE).is_ok());

        // 8. Rollup recommendation with percent-encoded colon filename (`rollup%3A<id>.json`)
        //    matches recommendation_filename(&rec.id) and succeeds in RecoverableWorkspace.
        let rollup_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(rollup_ws.path(), false);
        std::fs::create_dir_all(rollup_ws.path().join("recommendations")).unwrap();
        let rollup_id = "rollup:abcdef0123456789";
        let rollup_filename = crate::taskmaster::store::recommendation_filename(rollup_id);
        assert_eq!(rollup_filename, "rollup%3Aabcdef0123456789.json");
        std::fs::write(
            rollup_ws
                .path()
                .join("recommendations")
                .join(&rollup_filename),
            valid_recommendation_json(rollup_id, "s1"),
        )
        .unwrap();
        let rollup_lease = WorkspaceLease::acquire(rollup_ws.path()).unwrap();
        let rollup_captured = capture_workspace_backup(
            rollup_ws.path(),
            WORKSPACE,
            &rollup_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        assert!(validate_workspace_backup(&rollup_captured.bundle_dir, WORKSPACE).is_ok());

        // 9. Malformed workflow-observations/sequence counter is rejected for RecoverableWorkspace
        //    and preserved cleanly with a malformed issue in PreservationOnly.
        let bad_seq_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(bad_seq_ws.path(), false);
        std::fs::create_dir_all(bad_seq_ws.path().join("workflow-observations")).unwrap();
        std::fs::write(
            bad_seq_ws.path().join("workflow-observations/sequence"),
            b"not-a-number",
        )
        .unwrap();
        let bad_seq_lease = WorkspaceLease::acquire(bad_seq_ws.path()).unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_seq_ws.path(),
                WORKSPACE,
                &bad_seq_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let bad_seq_preserved = capture_workspace_backup(
            bad_seq_ws.path(),
            WORKSPACE,
            &bad_seq_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(bad_seq_preserved
            .manifest
            .issues
            .iter()
            .any(|i| i.relative_path == "workflow-observations/sequence" && i.code == "malformed"));
    }

    #[test]
    fn backup_validates_deletion_jobs_image_owners_and_aborts_replacement_on_destination_drift() {
        let backup_parent = tempfile::tempdir().unwrap();

        // 1. Valid deletion_jobs row bound to a tombstoned closed session passes RecoverableWorkspace;
        //    a job referencing a live (deleted=0) session or invalid progress bits is rejected,
        //    while PreservationOnly retains it as Unresolved.
        let job_ws = tempfile::tempdir().unwrap();
        let job_lease = seed_format2_workspace_with_post_cutover_writes(job_ws.path());
        let db_path = job_ws
            .path()
            .join(SESSION_STORE_DIR)
            .join(FINAL_DATABASE_FILE);
        {
            let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            store
                .conn()
                .execute(
                    "INSERT INTO deletion_jobs (id, created_at, progress) VALUES ('s4-tombstone', ?1, 1)",
                    [CREATED],
                )
                .unwrap();
        }
        let valid_job_backup = capture_workspace_backup(
            job_ws.path(),
            WORKSPACE,
            &job_lease,
            backup_parent.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        assert!(matches!(
            valid_job_backup.manifest.format,
            BackupFormatSummary::Format2Sqlite {
                deletion_job_count: 1,
                ..
            }
        ));

        // Add a corrupt deletion job bound to a non-deleted (deleted=0) session.
        {
            let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            store
                .conn()
                .execute(
                    "INSERT INTO deletion_jobs (id, created_at, progress) VALUES ('s1', ?1, 1)",
                    [CREATED],
                )
                .unwrap();
        }
        assert!(matches!(
            capture_workspace_backup(
                job_ws.path(),
                WORKSPACE,
                &job_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let corrupt_job_preserved = capture_workspace_backup(
            job_ws.path(),
            WORKSPACE,
            &job_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(matches!(
            corrupt_job_preserved.manifest.format,
            BackupFormatSummary::Unresolved { .. }
        ));

        // Replace with an invalid progress bit on the tombstoned row -> also rejected.
        {
            let store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
            store
                .conn()
                .execute("DELETE FROM deletion_jobs WHERE id = 's1'", [])
                .unwrap();
            store
                .conn()
                .execute(
                    "UPDATE deletion_jobs SET progress = 128 WHERE id = 's4-tombstone'",
                    [],
                )
                .unwrap();
        }
        assert!(matches!(
            capture_workspace_backup(
                job_ws.path(),
                WORKSPACE,
                &job_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));

        // 2. Malformed or mismatched session-images/<id>/owner.json and unsettled .staging-*
        //    directories are rejected for RecoverableWorkspace and preserved for PreservationOnly.
        let bad_img_ws = tempfile::tempdir().unwrap();
        seed_format1_workspace(bad_img_ws.path(), true);
        let bad_img_lease = WorkspaceLease::acquire(bad_img_ws.path()).unwrap();
        let owner_path = bad_img_ws
            .path()
            .join("session-images")
            .join(IMAGE_SESSION_ID)
            .join(IMAGE_OWNER_MANIFEST_FILE);
        // Mismatched session identity in owner.json.
        std::fs::write(
            &owner_path,
            valid_image_owner_json("22222222-2222-4222-8222-222222222222"),
        )
        .unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_img_ws.path(),
                WORKSPACE,
                &bad_img_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
        let bad_img_preserved = capture_workspace_backup(
            bad_img_ws.path(),
            WORKSPACE,
            &bad_img_lease,
            backup_parent.path(),
            BackupPurpose::PreservationOnly,
            BACKUP_AT,
        )
        .unwrap();
        assert!(bad_img_preserved.manifest.issues.iter().any(|i| {
            i.relative_path == format!("session-images/{IMAGE_SESSION_ID}/owner.json")
                && i.code == "malformed"
        }));

        // Malformed JSON in owner.json.
        std::fs::write(&owner_path, b"{not-json").unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_img_ws.path(),
                WORKSPACE,
                &bad_img_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));

        // Unsettled .staging-* directory blocks RecoverableWorkspace with UnsettledState.
        std::fs::write(&owner_path, valid_image_owner_json(IMAGE_SESSION_ID)).unwrap();
        std::fs::create_dir_all(
            bad_img_ws
                .path()
                .join("session-images/.staging-33333333-3333-4333-8333-333333333333"),
        )
        .unwrap();
        assert!(matches!(
            capture_workspace_backup(
                bad_img_ws.path(),
                WORKSPACE,
                &bad_img_lease,
                backup_parent.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::UnsettledState(_))
        ));

        // 3. Destination drift after preservation capture (both before fence and after fence
        //    before destructive clear) aborts replacement without deleting unpreserved bytes.
        let dest_before_fence = tempfile::tempdir().unwrap();
        seed_format1_workspace(dest_before_fence.path(), false);
        let dest_before_lease = WorkspaceLease::acquire(dest_before_fence.path()).unwrap();
        let preservation_parent = tempfile::tempdir().unwrap();
        let drift_before_res = replace_workspace_from_backup_with_hook(
            &valid_job_backup.bundle_dir,
            WORKSPACE,
            dest_before_fence.path(),
            &dest_before_lease,
            preservation_parent.path(),
            RESTORE_AT,
            |boundary| {
                if boundary == ReplaceBoundary::AfterPreservationBeforeFence {
                    std::fs::write(
                        dest_before_fence.path().join("workspace.json"),
                        br#"{"schema":1,"notes":"unpreserved-write-before-fence"}"#,
                    )
                    .unwrap();
                }
                Ok(())
            },
        );
        assert!(matches!(
            drift_before_res,
            Err(WorkspaceBackupError::SourceDrift { ref changed_paths })
                if changed_paths.iter().any(|p| p == "workspace.json")
        ));
        assert!(!dest_before_fence.path().join(RESTORE_FENCE_FILE).exists());
        assert_eq!(
            std::fs::read(dest_before_fence.path().join("workspace.json")).unwrap(),
            br#"{"schema":1,"notes":"unpreserved-write-before-fence"}"#
        );

        let dest_after_fence = tempfile::tempdir().unwrap();
        seed_format1_workspace(dest_after_fence.path(), false);
        let dest_after_lease = WorkspaceLease::acquire(dest_after_fence.path()).unwrap();
        let drift_after_res = replace_workspace_from_backup_with_hook(
            &valid_job_backup.bundle_dir,
            WORKSPACE,
            dest_after_fence.path(),
            &dest_after_lease,
            preservation_parent.path(),
            RESTORE_AT,
            |boundary| {
                if boundary == ReplaceBoundary::AfterFenceBeforeReplace {
                    std::fs::write(
                        dest_after_fence.path().join("late-write.txt"),
                        b"unpreserved-write-after-fence",
                    )
                    .unwrap();
                }
                Ok(())
            },
        );
        assert!(matches!(
            drift_after_res,
            Err(WorkspaceBackupError::SourceDrift { ref changed_paths })
                if changed_paths.iter().any(|p| p == "late-write.txt")
        ));
        // Fence remains in place (fail-closed) and the unpreserved file was NOT deleted.
        assert!(dest_after_fence.path().join(RESTORE_FENCE_FILE).exists());
        assert_eq!(
            std::fs::read(dest_after_fence.path().join("late-write.txt")).unwrap(),
            b"unpreserved-write-after-fence"
        );
    }

    /// Stops a real restore between writing its fence and publishing it.
    fn leave_unpublished_fence(dest: &Path, lease: &WorkspaceLease) {
        let source = tempfile::tempdir().unwrap();
        seed_format1_workspace(source.path(), false);
        let source_lease = WorkspaceLease::acquire(source.path()).unwrap();
        let backups = tempfile::tempdir().unwrap();
        let selected = capture_workspace_backup(
            source.path(),
            WORKSPACE,
            &source_lease,
            backups.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        let preservation = tempfile::tempdir().unwrap();
        let stopped = replace_workspace_from_backup_with_hook(
            &selected.bundle_dir,
            WORKSPACE,
            dest,
            lease,
            preservation.path(),
            RESTORE_AT,
            |boundary| match boundary {
                ReplaceBoundary::AfterFenceTempBeforePublish => {
                    Err(WorkspaceBackupError::ReplaceFault(boundary))
                }
                _ => Ok(()),
            },
        );
        assert!(matches!(
            stopped,
            Err(WorkspaceBackupError::ReplaceFault(
                ReplaceBoundary::AfterFenceTempBeforePublish
            ))
        ));
        assert!(dest.join(RESTORE_FENCE_TMP_FILE).exists());
        assert!(!dest.join(RESTORE_FENCE_FILE).exists());
    }
    fn unpublished_fence_blocks(root: &Path) -> bool {
        matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::UnpublishedRestoreFence,
                reason,
            } if reason.contains(RESTORE_FENCE_TMP_FILE)
        )
    }

    #[test]
    fn restore_stopped_before_its_fence_is_reported_and_recovers_the_original_workspace() {
        for activated in [false, true] {
            let dest = tempfile::tempdir().unwrap();
            let root = dest.path();
            let lease = if activated {
                seed_format2_workspace_with_post_cutover_writes(root)
            } else {
                seed_format1_workspace(root, false);
                WorkspaceLease::acquire(root).unwrap()
            };
            let content = || {
                let tree =
                    enumerate_workspace_source(root, BackupPurpose::PreservationOnly).unwrap();
                (tree.directories, tree.entries)
            };
            let (directories, entries) = content();
            leave_unpublished_fence(root, &lease);

            assert!(unpublished_fence_blocks(root), "activated={activated}");
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::DiscardableRestoreFenceTemp { .. }
            ));
            // The staging step must not report success while the file remains.
            assert!(discard_owned_staging(&lease, root, WORKSPACE).is_err());
            assert!(root.join(RESTORE_FENCE_TMP_FILE).exists());

            let next = discard_unpublished_restore_fence(&lease, root, WORKSPACE).unwrap();
            assert_eq!(
                matches!(
                    next,
                    MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
                ),
                activated
            );
            assert_eq!(
                next == MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy,
                !activated
            );
            let (directories_after, entries_after) = content();
            assert!(
                diff_source_trees(&directories, &entries, &directories_after, &entries_after)
                    .is_empty()
            );
            assert_eq!(
                crate::session_store::legacy_admission::require_no_cutover_evidence(root).is_ok(),
                !activated
            );
            // Nothing left to discard.
            assert_eq!(
                discard_unpublished_restore_fence(&lease, root, WORKSPACE).unwrap(),
                next
            );
        }
    }

    #[test]
    fn unpublished_fence_discard_never_touches_a_published_fence_or_foreign_entry() {
        let dest = tempfile::tempdir().unwrap();
        let root = dest.path();
        seed_format1_workspace(root, false);
        let lease = WorkspaceLease::acquire(root).unwrap();
        let tmp = root.join(RESTORE_FENCE_TMP_FILE);
        let refused = || {
            assert!(matches!(
                discard_unpublished_restore_fence(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(std::fs::symlink_metadata(&tmp).is_ok());
        };

        // A published fence means replacement may have started.
        std::fs::write(&tmp, b"{half").unwrap();
        std::fs::write(root.join(RESTORE_FENCE_FILE), b"{}").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::RestoreFencePresent,
                ..
            }
        ));
        refused();
        std::fs::remove_file(root.join(RESTORE_FENCE_FILE)).unwrap();
        std::fs::remove_file(&tmp).unwrap();

        std::fs::create_dir(&tmp).unwrap();
        assert!(unpublished_fence_blocks(root));
        refused();
        std::fs::remove_dir(&tmp).unwrap();

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let target = outside.path().join("target");
            std::fs::write(&target, b"unrelated").unwrap();
            std::os::unix::fs::symlink(&target, &tmp).unwrap();
            assert!(unpublished_fence_blocks(root));
            refused();
            std::fs::remove_file(&tmp).unwrap();
            std::fs::hard_link(&target, &tmp).unwrap();
            refused();
            assert_eq!(std::fs::read(&target).unwrap(), b"unrelated");
            std::fs::remove_file(&tmp).unwrap();
        }

        // A torn file is still discardable: its content proves nothing either way.
        std::fs::write(&tmp, b"{half").unwrap();
        assert_eq!(
            discard_unpublished_restore_fence(&lease, root, WORKSPACE).unwrap(),
            MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy
        );
        assert!(!tmp.exists());
    }

    #[test]
    fn format1_recoverable_backup_allows_valid_handover_markers_and_rejects_malformed_ones() {
        let ws = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        let restored_dir = tempfile::tempdir().unwrap();
        seed_format1_workspace(ws.path(), false);
        std::fs::write(ws.path().join("session-state/s1.handover"), b"succ-1").unwrap();

        let lease = WorkspaceLease::acquire(ws.path()).unwrap();
        let captured = capture_workspace_backup(
            ws.path(),
            WORKSPACE,
            &lease,
            backups.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        assert!(captured
            .manifest
            .entries
            .iter()
            .any(|e| e.relative_path == "session-state/s1.handover"));

        let iso_dest = restored_dir.path().join("isolated");
        restore_workspace_backup_isolated(&captured.bundle_dir, WORKSPACE, &iso_dest).unwrap();
        assert_eq!(
            std::fs::read(iso_dest.join("session-state/s1.handover")).unwrap(),
            b"succ-1"
        );

        // Malformed handover (invalid session ID body) must fail RecoverableWorkspace capture.
        std::fs::write(ws.path().join("session-state/s1.handover"), b"bad/owner").unwrap();
        assert!(matches!(
            capture_workspace_backup(
                ws.path(),
                WORKSPACE,
                &lease,
                backups.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));

        // Repeated `.handover.handover` suffix must fail RecoverableWorkspace capture.
        std::fs::remove_file(ws.path().join("session-state/s1.handover")).unwrap();
        std::fs::write(
            ws.path().join("session-state/s1.handover.handover"),
            b"succ-1",
        )
        .unwrap();
        assert!(matches!(
            capture_workspace_backup(
                ws.path(),
                WORKSPACE,
                &lease,
                backups.path(),
                BackupPurpose::RecoverableWorkspace,
                BACKUP_AT,
            ),
            Err(WorkspaceBackupError::CorruptBundle(_))
        ));
    }

    #[test]
    fn format2_backup_supports_dual_version_v3_and_v4_with_transfer_fence_digest() {
        // 1. Schema 4 workspace with a handover-imported transfer fence.
        let ws_v4 = tempfile::tempdir().unwrap();
        let backups_v4 = tempfile::tempdir().unwrap();
        seed_format1_workspace(ws_v4.path(), false);
        std::fs::write(ws_v4.path().join("session-state/s1.handover"), b"succ-9").unwrap();
        let lease_v4 = WorkspaceLease::acquire(ws_v4.path()).unwrap();
        publish_staged_activation(&lease_v4, ws_v4.path(), WORKSPACE, ACTIVATED_AT).unwrap();

        let captured_v4 = capture_workspace_backup(
            ws_v4.path(),
            WORKSPACE,
            &lease_v4,
            backups_v4.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        match &captured_v4.manifest.format {
            BackupFormatSummary::Format2Sqlite {
                schema_version,
                transfer_fence_count,
                transfer_fences_digest,
                ..
            } => {
                assert_eq!(*schema_version, 4);
                assert_eq!(*transfer_fence_count, Some(1));
                assert!(transfer_fences_digest
                    .as_deref()
                    .is_some_and(|d| d.len() == 64));
            }
            other => panic!("expected Format2Sqlite v4, got {other:?}"),
        }

        // 2. Schema 3 workspace captures, validates inertly, and restores isolated cleanly.
        let ws_v3 = tempfile::tempdir().unwrap();
        let backups_v3 = tempfile::tempdir().unwrap();
        let store_dir = ws_v3.path().join(SESSION_STORE_DIR);
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_v3 = store_dir.join(FINAL_DATABASE_FILE);
        super::super::org_parity::create_legacy_schema_v3_fixture(&db_v3, WORKSPACE);
        let import_digest = "b".repeat(64);
        let epoch: String = {
            let conn = rusqlite::Connection::open(&db_v3).unwrap();
            conn.execute(
                "UPDATE store_header SET import_digest = ?1 WHERE singleton = 1",
                [&import_digest],
            )
            .unwrap();
            conn.query_row(
                "SELECT epoch FROM store_header WHERE singleton = 1",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let marker_v3 = serde_json::json!({
            "formatVersion": 2,
            "schemaVersion": 3,
            "workspace": WORKSPACE,
            "epoch": epoch,
            "importDigest": import_digest,
            "activatedAt": ACTIVATED_AT
        });
        std::fs::write(
            ws_v3.path().join(ACTIVATION_MARKER_FILE),
            serde_json::to_vec(&marker_v3).unwrap(),
        )
        .unwrap();

        let lease_v3 = WorkspaceLease::acquire(ws_v3.path()).unwrap();
        let captured_v3 = capture_workspace_backup(
            ws_v3.path(),
            WORKSPACE,
            &lease_v3,
            backups_v3.path(),
            BackupPurpose::RecoverableWorkspace,
            BACKUP_AT,
        )
        .unwrap();
        match &captured_v3.manifest.format {
            BackupFormatSummary::Format2Sqlite {
                schema_version,
                transfer_fence_count,
                transfer_fences_digest,
                ..
            } => {
                assert_eq!(*schema_version, 3);
                assert_eq!(*transfer_fence_count, None);
                assert_eq!(*transfer_fences_digest, None);
            }
            other => panic!("expected Format2Sqlite v3, got {other:?}"),
        }

        let iso_v3 = tempfile::tempdir().unwrap();
        let iso_dest = iso_v3.path().join("restored-v3");
        let restored =
            restore_workspace_backup_isolated(&captured_v3.bundle_dir, WORKSPACE, &iso_dest)
                .unwrap();
        assert!(matches!(
            restored.inspection,
            WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { .. }
        ));
    }
}
