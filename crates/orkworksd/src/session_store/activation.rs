//! Private offline format-2 activation marker (`format.json`), workspace startup
//! format-selection guard, atomic `v1.sqlite` -> `format.json` publish, import-only
//! vs post-cutover recovery state machine, and unexpected legacy-writer diagnostics
//! (ADR 0103 / ADR 0124 / #1244 Slice 4A).
//!
//! Strictly offline/private qualification. Production workspace startup remains
//! format-1 JSON until #1250, #1242, #1243/#1244 worker unification, and #1247
//! qualification gates pass.

use super::org_parity::{
    is_valid_rfc3339_timestamp, SchemaV3ParityStore, ORDINARY_ORG_PARITY_SCHEMA_V3,
    ORDINARY_ORG_PARITY_SCHEMA_VERSION,
};
use super::org_parity_protection::{
    precheck_schema_v3_sqlite_file, precheck_sqlite_file_accepting_v3_or_v4,
};
use super::org_parity_staging::{
    collect_sorted_dir_files, compute_staging_import_digest, hash_file_streaming_with_prefix,
    hash_regular_file_entry, is_safe_relative_path, stage_import_from_legacy, InventoryFileEntry,
    StagingImportError, StagingImportManifest, STAGING_MANIFEST_VERSION,
};
use super::StoreError;
use crate::durable_file;
use crate::workspace_runtime::{
    ensure_single_link_regular_file, WorkspaceIdentity, WorkspaceLease,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const FORMAT_VERSION_SQLITE: u32 = 2;
pub(crate) const ACTIVATION_MARKER_FILE: &str = "format.json";
pub(crate) const ACTIVATION_MARKER_TMP_FILE: &str = "format.json.tmp";
pub(crate) const RESTORE_FENCE_FILE: &str = "restore-fence.json";
pub(crate) const RESTORE_FENCE_TMP_FILE: &str = "restore-fence.json.tmp";
pub(crate) const SESSION_STORE_DIR: &str = "session-store";
pub(crate) const FINAL_DATABASE_FILE: &str = "v1.sqlite";
const DATABASE_JOURNAL_FILE: &str = "v1.sqlite-journal";
pub(crate) const STAGING_DATABASE_FILE: &str = "staging.sqlite";
pub(crate) const IMPORT_MANIFEST_FILE: &str = "import-manifest.json";
pub(crate) const IMPORT_MANIFEST_TMP_FILE: &str = "import-manifest.json.tmp";
pub(crate) const MAX_ACTIVATION_MARKER_BYTES: usize = 16 * 1024;
/// Upper bound on `session-store/import-manifest.json`. A 100,000-record workspace
/// with sessions, organization rows, and 300k external event/replay payloads serializes
/// to ~82 MB; 256 MiB provides >3x headroom for 100k+ workspaces including images while
/// retaining a hard finite memory cap on untrusted/corrupted reads.
pub(crate) const MAX_RETAINED_MANIFEST_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FormatActivationMarker {
    pub(crate) format_version: u32,
    pub(crate) schema_version: i64,
    pub(crate) workspace: String,
    pub(crate) epoch: String,
    pub(crate) import_digest: String,
    pub(crate) activated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RetainedImportRecord {
    pub(crate) manifest: StagingImportManifest,
    pub(crate) initial_generation: i64,
    pub(crate) initial_sqlite_change_counter: u32,
    pub(crate) initial_database_bytes: u64,
    pub(crate) initial_database_sha256: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaintenanceBlockKind {
    RestoreFencePresent,
    /// A restore stopped before publishing its fence, so it replaced nothing.
    UnpublishedRestoreFence,
    MissingActivationMarker,
    InvalidActivationMarker,
    UnsettledCutoverArtifacts,
    MissingDatabase,
    DatabaseCorruptOrUnsupported,
    DatabaseMarkerMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceStorageInspection {
    LegacyFormat1Clean,
    Format2SqliteReady {
        marker: FormatActivationMarker,
        database_path: PathBuf,
        header_generation: i64,
    },
    /// Healthy schema-3 Format-2 workspace that requires explicit closed-app upgrade
    /// to schema 4. Runtime openers still refuse with `StoreError::Unsupported`.
    Format2SqliteNeedsUpgrade {
        marker: FormatActivationMarker,
        database_path: PathBuf,
        header_generation: i64,
    },
    BlockedNeedsMaintenance {
        kind: MaintenanceBlockKind,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PublishBoundary {
    BeforePublishDatabase,
    AfterPublishDatabaseBeforeMarker,
    AfterMarkerTempBeforeRename,
    AfterMarkerRenameBeforeDirSync,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MaintenanceRecoveryAssessment {
    NoRecoveryNeededLegacy,
    NoRecoveryNeededFormat2 {
        marker: FormatActivationMarker,
        header_generation: i64,
    },
    NeedsSchemaUpgrade {
        marker: FormatActivationMarker,
        header_generation: i64,
    },
    /// Only an interrupted transaction is unsettled; opening the activated workspace
    /// under its lease rolls it back. Restoring a backup would lose committed changes.
    RecoverableByOpening {
        marker: FormatActivationMarker,
    },
    DiscardableOwnedStaging {
        reason: String,
    },
    ImportOnlyRecoverable {
        retained: RetainedImportRecord,
    },
    /// Only `discard_unpublished_restore_fence` clears this. Whatever else the
    /// workspace needs is assessed once the file is gone.
    DiscardableRestoreFenceTemp {
        reason: String,
    },
    RequiresBackupRestore {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LegacyWriteDiagnostic {
    pub(crate) changed_or_added_paths: Vec<String>,
    pub(crate) missing_paths: Vec<String>,
}

impl LegacyWriteDiagnostic {
    pub(crate) fn is_clean(&self) -> bool {
        self.changed_or_added_paths.is_empty() && self.missing_paths.is_empty()
    }
}

#[derive(Debug)]
pub(crate) enum ActivationError {
    InvalidMarker(String),
    NotLegacyClean(String),
    LeaseMismatch(String),
    SourceDrift { changed_paths: Vec<String> },
    StagingImport(StagingImportError),
    RequiresBackupRestore(String),
    FaultInjected(PublishBoundary),
    Store(StoreError),
    Io(io::Error),
}

impl From<StoreError> for ActivationError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<io::Error> for ActivationError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<StagingImportError> for ActivationError {
    fn from(err: StagingImportError) -> Self {
        Self::StagingImport(err)
    }
}

pub(super) fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn is_canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value)
        .ok()
        .is_some_and(|parsed| parsed.to_string() == value)
}

fn validate_activation_marker_with_versions(
    marker: &FormatActivationMarker,
    accept_v3: bool,
) -> std::result::Result<(), ActivationError> {
    if marker.format_version != FORMAT_VERSION_SQLITE {
        return Err(ActivationError::InvalidMarker(format!(
            "unsupported storage formatVersion: {}",
            marker.format_version
        )));
    }
    let version_ok = marker.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION
        || (accept_v3 && marker.schema_version == ORDINARY_ORG_PARITY_SCHEMA_V3);
    if !version_ok {
        return Err(ActivationError::InvalidMarker(format!(
            "unsupported schemaVersion: {}",
            marker.schema_version
        )));
    }
    if marker.workspace.is_empty() || marker.workspace.chars().any(char::is_control) {
        return Err(ActivationError::InvalidMarker(
            "invalid workspace in activation marker".into(),
        ));
    }
    if !is_canonical_uuid(&marker.epoch) {
        return Err(ActivationError::InvalidMarker(
            "invalid epoch UUID in activation marker".into(),
        ));
    }
    if !is_sha256_hex(&marker.import_digest) {
        return Err(ActivationError::InvalidMarker(
            "invalid importDigest in activation marker".into(),
        ));
    }
    if !is_valid_rfc3339_timestamp(&marker.activated_at) {
        return Err(ActivationError::InvalidMarker(
            "invalid activatedAt timestamp in activation marker".into(),
        ));
    }
    Ok(())
}

fn validate_activation_marker(
    marker: &FormatActivationMarker,
) -> std::result::Result<(), ActivationError> {
    validate_activation_marker_with_versions(marker, false)
}

pub(crate) fn encode_activation_marker(
    marker: &FormatActivationMarker,
) -> std::result::Result<Vec<u8>, ActivationError> {
    validate_activation_marker(marker)?;
    let bytes = serde_json::to_vec(marker)
        .map_err(|err| ActivationError::InvalidMarker(err.to_string()))?;
    if bytes.len() > MAX_ACTIVATION_MARKER_BYTES {
        return Err(ActivationError::InvalidMarker(
            "encoded activation marker exceeds byte limit".into(),
        ));
    }
    Ok(bytes)
}

pub(crate) fn decode_activation_marker(
    bytes: &[u8],
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    decode_activation_marker_with_versions(bytes, false)
}

pub(super) fn decode_activation_marker_accepting_v3_or_v4(
    bytes: &[u8],
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    decode_activation_marker_with_versions(bytes, true)
}

fn decode_activation_marker_with_versions(
    bytes: &[u8],
    accept_v3: bool,
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    if bytes.is_empty() || bytes.len() > MAX_ACTIVATION_MARKER_BYTES {
        return Err(ActivationError::InvalidMarker(
            "activation marker size out of bounds".into(),
        ));
    }
    let marker: FormatActivationMarker = serde_json::from_slice(bytes)
        .map_err(|err| ActivationError::InvalidMarker(format!("malformed marker JSON: {err}")))?;
    validate_activation_marker_with_versions(&marker, accept_v3)?;
    Ok(marker)
}

enum PathPresence {
    Absent,
    Present(std::fs::Metadata),
    Error(io::Error),
}

fn probe_no_follow(path: &Path) -> PathPresence {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => PathPresence::Present(meta),
        Err(err) if err.kind() == io::ErrorKind::NotFound => PathPresence::Absent,
        Err(err) => PathPresence::Error(err),
    }
}

#[cfg(unix)]
fn open_regular_file_nonblocking_no_follow(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "path is not a regular file",
        ));
    }
    Ok(file)
}

pub(super) fn open_regular_read_no_follow(path: &Path) -> io::Result<std::fs::File> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "path is not a regular non-symlink file",
        ));
    }
    #[cfg(unix)]
    {
        open_regular_file_nonblocking_no_follow(path)
    }
    #[cfg(not(unix))]
    {
        durable_file::open_metadata_file(path)
    }
}

/// Opens a file that is no larger than the bound, and gives its size.
pub(super) fn open_regular_bounded_file(
    path: &Path,
    max_bytes: u64,
) -> std::result::Result<(std::fs::File, u64), String> {
    let file = open_regular_read_no_follow(path).map_err(|err| format!("open failed: {err}"))?;
    let meta = file
        .metadata()
        .map_err(|err| format!("stat failed: {err}"))?;
    if !meta.is_file() {
        return Err("path is not a regular file".into());
    }
    if meta.len() > max_bytes {
        return Err(format!("file exceeds {max_bytes}-byte bound"));
    }
    Ok((file, meta.len()))
}

pub(super) fn read_regular_bounded_file(
    path: &Path,
    max_bytes: u64,
) -> std::result::Result<Vec<u8>, String> {
    let (file, byte_len) = open_regular_bounded_file(path, max_bytes)?;
    let cap = usize::try_from(byte_len).unwrap_or(0);
    let mut bytes = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| format!("read failed: {err}"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(format!(
            "file exceeded {max_bytes}-byte bound while reading"
        ));
    }
    if bytes.len() as u64 != byte_len {
        return Err("file length changed while reading".into());
    }
    Ok(bytes)
}

fn fingerprint_sqlite_file(path: &Path) -> std::result::Result<(u32, u64, String), String> {
    let (byte_len, sha256, prefix) = hash_file_streaming_with_prefix(path)
        .map_err(|err| format!("hash sqlite failed: {err}"))?;
    if prefix.len() < 100 || &prefix[0..16] != b"SQLite format 3\0" {
        return Err("file is not a valid SQLite 3 database".into());
    }
    let change_counter = u32::from_be_bytes([prefix[24], prefix[25], prefix[26], prefix[27]]);
    Ok((change_counter, byte_len, sha256))
}

pub(super) const SOURCE_PREFIXES: &[&str] = &["sessions/", "session-state/"];
pub(super) const EXTERNAL_PREFIXES: &[&str] = &["events/", "session-images/"];

pub(super) fn validate_inventory_entry(
    entry: &InventoryFileEntry,
    previous: Option<&str>,
    allowed_prefixes: &[&str],
    label: &str,
) -> std::result::Result<(), String> {
    let rel = entry.relative_path.as_str();
    if !is_safe_relative_path(rel)
        || !allowed_prefixes
            .iter()
            .any(|prefix| rel.starts_with(prefix))
        || !is_sha256_hex(&entry.sha256)
    {
        return Err(format!("invalid {label} entry in retained manifest: {rel}"));
    }
    if previous.is_some_and(|previous| rel <= previous) {
        return Err(format!(
            "{label} entries in retained manifest must be strictly sorted and unique: {rel}"
        ));
    }
    Ok(())
}

fn validate_inventory_entries(
    entries: &[InventoryFileEntry],
    allowed_prefixes: &[&str],
    label: &str,
) -> std::result::Result<(), String> {
    let mut previous = None;
    for entry in entries {
        validate_inventory_entry(entry, previous, allowed_prefixes, label)?;
        previous = Some(entry.relative_path.as_str());
    }
    Ok(())
}

pub(super) fn validate_retained_import_record(
    record: &RetainedImportRecord,
    expected_workspace: &str,
) -> std::result::Result<(), String> {
    if record.manifest.manifest_version != STAGING_MANIFEST_VERSION {
        return Err(format!(
            "unsupported retained import manifest version {}",
            record.manifest.manifest_version
        ));
    }
    if !matches!(
        record.manifest.schema_version,
        ORDINARY_ORG_PARITY_SCHEMA_V3 | ORDINARY_ORG_PARITY_SCHEMA_VERSION
    ) {
        return Err(format!(
            "unsupported retained import schema version {}",
            record.manifest.schema_version
        ));
    }
    if record.manifest.schema_version == ORDINARY_ORG_PARITY_SCHEMA_V3
        && record.manifest.imported_transfer_fences != 0
    {
        return Err("schema 3 retained import manifest cannot record transfer fences".into());
    }
    if record.manifest.workspace != expected_workspace {
        return Err("retained import manifest workspace mismatch".into());
    }
    if !is_canonical_uuid(&record.manifest.epoch) {
        return Err("retained import manifest has invalid epoch UUID".into());
    }
    if !is_sha256_hex(&record.manifest.import_digest) {
        return Err("retained import manifest has invalid importDigest".into());
    }
    if record.initial_database_bytes < 100 || !is_sha256_hex(&record.initial_database_sha256) {
        return Err("retained import record has invalid initial database fingerprint".into());
    }
    let expected_gen = record
        .manifest
        .imported_sessions
        .checked_add(record.manifest.imported_organization_rows)
        .and_then(|n| n.checked_add(record.manifest.imported_transfer_fences))
        .and_then(|n| i64::try_from(n).ok())
        .ok_or_else(|| "retained import record generation count overflow".to_owned())?;
    if record.initial_generation != expected_gen {
        return Err(format!(
            "retained import record initialGeneration ({}) does not match imported row count ({expected_gen})",
            record.initial_generation
        ));
    }
    validate_inventory_entries(
        &record.manifest.source_files,
        SOURCE_PREFIXES,
        "source file",
    )?;
    validate_inventory_entries(
        &record.manifest.external_files,
        EXTERNAL_PREFIXES,
        "external file",
    )?;
    let recomputed = compute_staging_import_digest(
        &record.manifest.workspace,
        &record.manifest.source_files,
        &record.manifest.external_files,
    );
    if recomputed != record.manifest.import_digest {
        return Err("retained import manifest importDigest does not match inventory".into());
    }
    Ok(())
}

pub(super) fn read_retained_import_record(
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<RetainedImportRecord, String> {
    let manifest_path = workspace_root
        .join(SESSION_STORE_DIR)
        .join(IMPORT_MANIFEST_FILE);
    let bytes = read_regular_bounded_file(&manifest_path, MAX_RETAINED_MANIFEST_BYTES)?;
    let record: RetainedImportRecord = serde_json::from_slice(&bytes)
        .map_err(|err| format!("malformed retained import manifest: {err}"))?;
    validate_retained_import_record(&record, expected_workspace)?;
    Ok(record)
}

pub(super) fn list_session_store_entries(
    store_dir: &Path,
) -> std::result::Result<BTreeSet<String>, String> {
    let meta =
        std::fs::symlink_metadata(store_dir).map_err(|err| format!("stat session-store: {err}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("session-store must be a regular non-symlink directory".into());
    }
    let mut names = BTreeSet::new();
    let entries =
        std::fs::read_dir(store_dir).map_err(|err| format!("read session-store dir: {err}"))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("read session-store entry: {err}"))?;
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            return Err("non-UTF-8 entry in session-store directory".into());
        };
        let entry_meta = std::fs::symlink_metadata(entry.path())
            .map_err(|err| format!("stat session-store/{name}: {err}"))?;
        if entry_meta.file_type().is_symlink() || !entry_meta.is_file() {
            return Err(format!(
                "unexpected non-regular or symlink entry in session-store: {name}"
            ));
        }
        names.insert(name.to_owned());
    }
    Ok(names)
}

fn compare_inventory_dirs(
    workspace_root: &Path,
    subdirs: &[&str],
    skip_excluded: bool,
    expected_entries: &[InventoryFileEntry],
) -> std::result::Result<LegacyWriteDiagnostic, String> {
    let mut expected_by_path: BTreeMap<&str, &InventoryFileEntry> = BTreeMap::new();
    for entry in expected_entries {
        expected_by_path.insert(entry.relative_path.as_str(), entry);
    }

    let mut seen = BTreeSet::new();
    let mut changed_or_added_paths = Vec::new();

    for subdir in subdirs {
        let current = collect_sorted_dir_files(workspace_root, subdir, skip_excluded)
            .map_err(|err| format!("unable to scan {subdir}: {err}"))?;
        if let Some(files) = current {
            for (rel, _) in files {
                let actual = hash_regular_file_entry(workspace_root, &rel)
                    .map_err(|err| format!("unable to hash {rel}: {err}"))?;
                seen.insert(rel.clone());
                match expected_by_path.get(rel.as_str()) {
                    Some(expected)
                        if expected.byte_len == actual.byte_len
                            && expected.sha256 == actual.sha256 => {}
                    _ => changed_or_added_paths.push(rel),
                }
            }
        }
    }

    let mut missing_paths = Vec::new();
    for rel in expected_by_path.keys() {
        if !seen.contains(*rel) {
            missing_paths.push((*rel).to_owned());
        }
    }
    changed_or_added_paths.sort();
    missing_paths.sort();
    Ok(LegacyWriteDiagnostic {
        changed_or_added_paths,
        missing_paths,
    })
}

fn compare_legacy_sources(
    workspace_root: &Path,
    expected_entries: &[InventoryFileEntry],
) -> std::result::Result<LegacyWriteDiagnostic, String> {
    compare_inventory_dirs(
        workspace_root,
        &["sessions", "session-state"],
        false,
        expected_entries,
    )
}

fn compare_external_inventory(
    workspace_root: &Path,
    expected_entries: &[InventoryFileEntry],
) -> std::result::Result<LegacyWriteDiagnostic, String> {
    compare_inventory_dirs(
        workspace_root,
        &["events", "session-images"],
        true,
        expected_entries,
    )
}

pub(super) fn verify_lease_and_root(
    lease: &WorkspaceLease,
    workspace_root: &Path,
) -> std::result::Result<WorkspaceIdentity, ActivationError> {
    let identity = WorkspaceIdentity::resolve(workspace_root)
        .map_err(|err| ActivationError::LeaseMismatch(format!("workspace root invalid: {err}")))?;
    lease
        .validate_root_directory(workspace_root)
        .map_err(|err| ActivationError::LeaseMismatch(err.to_string()))?;
    identity.revalidate().map_err(|err| {
        ActivationError::LeaseMismatch(format!("workspace root identity changed: {err}"))
    })?;
    Ok(identity)
}

pub(super) fn revalidate_lease_and_root(
    lease: &WorkspaceLease,
    identity: &WorkspaceIdentity,
    workspace_root: &Path,
    stage: &str,
) -> std::result::Result<(), ActivationError> {
    identity.revalidate().map_err(|err| {
        ActivationError::LeaseMismatch(format!("workspace identity changed {stage}: {err}"))
    })?;
    lease
        .validate_root_directory(workspace_root)
        .map_err(|err| {
            ActivationError::LeaseMismatch(format!("workspace lease changed {stage}: {err}"))
        })?;
    Ok(())
}

pub(super) fn write_regular_file_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match probe_no_follow(path) {
        PathPresence::Absent => {}
        PathPresence::Present(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "temporary target is not a regular non-symlink file",
                ));
            }
            ensure_single_link_regular_file(path)?;
            // Unlink any pre-existing regular temp file and create a fresh inode exclusively
            // so a pre-existing hardlink target can never be truncated or overwritten.
            std::fs::remove_file(path)?;
        }
        PathPresence::Error(err) => return Err(err),
    }
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !f.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "temporary target is not a regular file",
            ));
        }
        f
    };
    #[cfg(windows)]
    let mut file = {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let meta = f.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "temporary target is not an ordinary file",
            ));
        }
        f
    };
    #[cfg(not(any(unix, windows)))]
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn verify_inventories_clean(
    workspace_root: &Path,
    manifest: &StagingImportManifest,
) -> std::result::Result<(), ActivationError> {
    let source_drift = compare_legacy_sources(workspace_root, &manifest.source_files)
        .map_err(ActivationError::InvalidMarker)?;
    let external_drift = compare_external_inventory(workspace_root, &manifest.external_files)
        .map_err(ActivationError::InvalidMarker)?;
    if !source_drift.is_clean() || !external_drift.is_clean() {
        let mut changed_paths = source_drift.changed_or_added_paths;
        changed_paths.extend(source_drift.missing_paths);
        changed_paths.extend(external_drift.changed_or_added_paths);
        changed_paths.extend(external_drift.missing_paths);
        changed_paths.sort();
        return Err(ActivationError::SourceDrift { changed_paths });
    }
    Ok(())
}

fn verify_import_only_database_and_inventories(
    workspace_root: &Path,
    expected_workspace: &str,
    db_path: &Path,
) -> std::result::Result<RetainedImportRecord, String> {
    let retained = read_retained_import_record(workspace_root, expected_workspace)
        .map_err(|reason| format!("missing or invalid retained import manifest: {reason}"))?;

    ensure_single_link_regular_file(db_path)
        .map_err(|err| format!("database file ownership check failed: {err}"))?;
    precheck_schema_v3_sqlite_file(db_path)?;
    let (actual_change_counter, actual_db_bytes, actual_db_sha256) =
        fingerprint_sqlite_file(db_path)?;
    if actual_change_counter != retained.initial_sqlite_change_counter
        || actual_db_bytes != retained.initial_database_bytes
        || actual_db_sha256 != retained.initial_database_sha256
    {
        return Err(format!(
            "post-cutover or unexpected SQL writes detected (change_counter {} != {}, bytes {} != {}); same-version backup recovery required",
            actual_change_counter,
            retained.initial_sqlite_change_counter,
            actual_db_bytes,
            retained.initial_database_bytes
        ));
    }

    let header = SchemaV3ParityStore::open_read_only(db_path, expected_workspace)
        .and_then(|s| s.header_snapshot())
        .map_err(|err| format!("database failed read-only inspection: {err:?}"))?;

    if header.schema_version != ORDINARY_ORG_PARITY_SCHEMA_VERSION
        || header.workspace != expected_workspace
        || header.epoch != retained.manifest.epoch
        || header.import_digest.as_deref() != Some(retained.manifest.import_digest.as_str())
    {
        return Err("database header does not match retained import manifest".into());
    }
    if header.generation != retained.initial_generation {
        return Err(format!(
            "post-cutover or unexpected SQL writes detected (generation {} != import generation {}); same-version backup recovery required",
            header.generation, retained.initial_generation
        ));
    }

    let source_drift = compare_legacy_sources(workspace_root, &retained.manifest.source_files)?;
    if !source_drift.is_clean() {
        return Err(format!(
            "legacy sources changed since import (changed/added={:?}, missing={:?})",
            source_drift.changed_or_added_paths, source_drift.missing_paths
        ));
    }

    let external_drift =
        compare_external_inventory(workspace_root, &retained.manifest.external_files)?;
    if !external_drift.is_clean() {
        return Err(format!(
            "external payloads changed since import (changed/added={:?}, missing={:?})",
            external_drift.changed_or_added_paths, external_drift.missing_paths
        ));
    }

    Ok(retained)
}

pub(super) fn remove_if_present_no_follow(path: &Path) -> io::Result<()> {
    match probe_no_follow(path) {
        PathPresence::Absent => Ok(()),
        PathPresence::Present(_) => std::fs::remove_file(path),
        PathPresence::Error(err) => Err(err),
    }
}

fn publish_marker_atomic<F>(
    lease: &WorkspaceLease,
    identity: &WorkspaceIdentity,
    workspace_root: &Path,
    marker: &FormatActivationMarker,
    mut on_boundary: F,
) -> std::result::Result<(), ActivationError>
where
    F: FnMut(PublishBoundary) -> std::result::Result<(), ActivationError>,
{
    let marker_bytes = encode_activation_marker(marker)?;
    let tmp_path = workspace_root.join(ACTIVATION_MARKER_TMP_FILE);
    let final_path = workspace_root.join(ACTIVATION_MARKER_FILE);
    write_regular_file_synced(&tmp_path, &marker_bytes)?;
    on_boundary(PublishBoundary::AfterMarkerTempBeforeRename)?;
    revalidate_lease_and_root(lease, identity, workspace_root, "before marker rename")?;
    durable_file::replace(&tmp_path, &final_path)?;
    on_boundary(PublishBoundary::AfterMarkerRenameBeforeDirSync)?;
    durable_file::sync_directory(workspace_root)?;
    Ok(())
}

/// Fence, marker and directory checks that never touch the database file.
/// Returns the validated marker and every entry name in `session-store/`.
fn inspect_activation_files(
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<(FormatActivationMarker, BTreeSet<String>), WorkspaceStorageInspection> {
    inspect_activation_files_with_versions(workspace_root, expected_workspace, false)
}

fn inspect_activation_files_with_versions(
    workspace_root: &Path,
    expected_workspace: &str,
    accept_v3: bool,
) -> std::result::Result<(FormatActivationMarker, BTreeSet<String>), WorkspaceStorageInspection> {
    if expected_workspace.is_empty() || expected_workspace.chars().any(char::is_control) {
        return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::InvalidActivationMarker,
            reason: "expected workspace path is invalid".into(),
        });
    }

    match probe_no_follow(&workspace_root.join(RESTORE_FENCE_FILE)) {
        PathPresence::Absent => {}
        PathPresence::Present(_) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::RestoreFencePresent,
                reason: "restore-fence.json is present; workspace requires restore resolution"
                    .into(),
            });
        }
        PathPresence::Error(err) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::RestoreFencePresent,
                reason: format!("unable to inspect restore-fence.json: {err}"),
            });
        }
    }
    let fence_tmp_reason = match probe_no_follow(&workspace_root.join(RESTORE_FENCE_TMP_FILE)) {
        PathPresence::Absent => None,
        PathPresence::Present(_) => {
            Some("restore-fence.json.tmp was left by a restore that replaced nothing".into())
        }
        PathPresence::Error(err) => {
            Some(format!("unable to inspect restore-fence.json.tmp: {err}"))
        }
    };
    if let Some(reason) = fence_tmp_reason {
        return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::UnpublishedRestoreFence,
            reason,
        });
    }

    let marker_path = workspace_root.join(ACTIVATION_MARKER_FILE);
    let marker_tmp_path = workspace_root.join(ACTIVATION_MARKER_TMP_FILE);
    let store_dir = workspace_root.join(SESSION_STORE_DIR);

    let marker_probe = probe_no_follow(&marker_path);
    let marker_tmp_probe = probe_no_follow(&marker_tmp_path);
    let store_dir_probe = probe_no_follow(&store_dir);

    match (&marker_probe, &marker_tmp_probe, &store_dir_probe) {
        (PathPresence::Absent, PathPresence::Absent, PathPresence::Absent) => {
            return Err(WorkspaceStorageInspection::LegacyFormat1Clean);
        }
        (PathPresence::Absent, _, _) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                reason: "cutover evidence exists without format.json; refusing JSON fallback"
                    .into(),
            });
        }
        (PathPresence::Error(err), _, _) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::InvalidActivationMarker,
                reason: format!("unable to inspect format.json: {err}"),
            });
        }
        (PathPresence::Present(meta), _, _) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::InvalidActivationMarker,
                    reason: "format.json is not a regular non-symlink file".into(),
                });
            }
        }
    }

    let marker_bytes =
        match read_regular_bounded_file(&marker_path, MAX_ACTIVATION_MARKER_BYTES as u64) {
            Ok(bytes) => bytes,
            Err(reason) => {
                return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::InvalidActivationMarker,
                    reason: format!("format.json unreadable or invalid file type: {reason}"),
                });
            }
        };
    let marker = match decode_activation_marker_with_versions(&marker_bytes, accept_v3) {
        Ok(m) => m,
        Err(err) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::InvalidActivationMarker,
                reason: format!("format.json validation failed: {err:?}"),
            });
        }
    };
    if marker.workspace != expected_workspace {
        return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::InvalidActivationMarker,
            reason: "format.json workspace does not match expected workspace".into(),
        });
    }

    if !matches!(marker_tmp_probe, PathPresence::Absent) {
        return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::UnsettledCutoverArtifacts,
            reason: "leftover format.json.tmp present alongside format.json".into(),
        });
    }

    match store_dir_probe {
        PathPresence::Absent => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingDatabase,
                reason: "session-store directory missing under active format.json".into(),
            });
        }
        PathPresence::Error(err) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                reason: format!("unable to inspect session-store directory: {err}"),
            });
        }
        PathPresence::Present(_) => {}
    }

    let entries = match list_session_store_entries(&store_dir) {
        Ok(entries) => entries,
        Err(reason) => {
            return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::UnsettledCutoverArtifacts,
                reason,
            });
        }
    };
    if !entries.contains(FINAL_DATABASE_FILE) {
        return Err(WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::MissingDatabase,
            reason: "session-store/v1.sqlite missing under active format.json".into(),
        });
    }
    Ok((marker, entries))
}

/// Returns the marker when a leftover rollback journal is the only unsettled file and
/// SQLite may write through both paths. Only a rollback shows whether the database is
/// sound: if opening still fails afterwards, a backup restore is needed.
fn interrupted_transaction_marker(
    workspace_root: &Path,
    expected_workspace: &str,
) -> Option<FormatActivationMarker> {
    let (marker, entries) = inspect_activation_files(workspace_root, expected_workspace).ok()?;
    let only_journal_is_unsettled = entries.contains(DATABASE_JOURNAL_FILE)
        && entries.iter().all(|name| {
            [
                FINAL_DATABASE_FILE,
                IMPORT_MANIFEST_FILE,
                DATABASE_JOURNAL_FILE,
            ]
            .contains(&name.as_str())
        });
    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    let exclusively_owned = [FINAL_DATABASE_FILE, DATABASE_JOURNAL_FILE]
        .iter()
        .all(|name| ensure_single_link_regular_file(&store_dir.join(name)).is_ok());
    (only_journal_is_unsettled && exclusively_owned).then_some(marker)
}

/// Lets SQLite finish an interrupted transaction before the strict inspection.
///
/// A crash during a rollback-journal write leaves `v1.sqlite-journal` behind, which
/// `inspect_workspace_storage_format` rejects because it never writes. This acts only
/// under the caller's workspace lease, with no restore fence, a valid marker for this
/// workspace, and no other unexpected file. It never decides whether the store may
/// open: on any failure the evidence stays and the strict inspection still refuses it.
pub(super) fn settle_interrupted_transaction(workspace_root: &Path, expected_workspace: &str) {
    if interrupted_transaction_marker(workspace_root, expected_workspace).is_none() {
        return;
    }
    let db_path = workspace_root
        .join(SESSION_STORE_DIR)
        .join(FINAL_DATABASE_FILE);
    if let Err(error) = roll_back_interrupted_transaction(&db_path) {
        tracing::warn!(%error, "interrupted session-store transaction was not recovered");
    }
}

fn roll_back_interrupted_transaction(db_path: &Path) -> rusqlite::Result<()> {
    let conn = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    conn.busy_timeout(std::time::Duration::from_millis(100))?;
    conn.pragma_update(None, "synchronous", "EXTRA")?;
    // The first read rolls back a hot journal and deletes it.
    conn.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |_| Ok(()))?;
    // A journal whose header was never synced is not hot, so SQLite ignores the file
    // and leaves it. Leaving PERSIST mode is its own way to delete such a journal.
    for mode in ["PERSIST", "DELETE"] {
        conn.pragma_update(None, "journal_mode", mode)?;
    }
    Ok(())
}

/// Inspects a workspace metadata directory without mutating database or marker files.
///
/// Enforces ADR 0103 single-authority rules:
/// - `LegacyFormat1Clean` is returned ONLY when `restore-fence.json`, its `.tmp`,
///   `format.json`, `format.json.tmp`, and `session-store/` are all absent.
/// - Any cutover evidence without a valid `format.json` blocks opening (never falls back to JSON).
/// - A present `format.json` must validate strictly and match `session-store/v1.sqlite`
///   (`schema_version == 3`, `workspace`, `epoch`, `import_digest`) with no unsettled sidecars
///   or staging artifacts.
pub(crate) fn inspect_workspace_storage_format(
    workspace_root: &Path,
    expected_workspace: &str,
) -> WorkspaceStorageInspection {
    let (marker, entries) =
        match inspect_activation_files_with_versions(workspace_root, expected_workspace, true) {
            Ok(checked) => checked,
            Err(blocked) => return blocked,
        };
    for name in &entries {
        if name != FINAL_DATABASE_FILE && name != IMPORT_MANIFEST_FILE {
            return WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::UnsettledCutoverArtifacts,
                reason: format!("unsettled artifact in session-store: {name}"),
            };
        }
    }

    let db_path = workspace_root
        .join(SESSION_STORE_DIR)
        .join(FINAL_DATABASE_FILE);
    if let Err(err) = ensure_single_link_regular_file(&db_path) {
        return WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
            reason: format!("session-store/v1.sqlite ownership check failed: {err}"),
        };
    }
    if let Err(reason) = precheck_sqlite_file_accepting_v3_or_v4(&db_path) {
        return WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
            reason,
        };
    }

    let store = match SchemaV3ParityStore::open_read_only_immutable_accepting_v3_or_v4(
        &db_path,
        expected_workspace,
    ) {
        Ok(s) => s,
        Err(err) => {
            return WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                reason: format!("session-store/v1.sqlite failed schema validation: {err:?}"),
            };
        }
    };
    let header = match store.header_snapshot() {
        Ok(h) => h,
        Err(err) => {
            return WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                reason: format!("unable to read store_header: {err:?}"),
            };
        }
    };
    if header.schema_version != marker.schema_version
        || header.workspace != marker.workspace
        || header.epoch != marker.epoch
        || header.import_digest.as_deref() != Some(marker.import_digest.as_str())
    {
        return WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::DatabaseMarkerMismatch,
            reason: "format.json does not match session-store/v1.sqlite store_header".into(),
        };
    }

    if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_V3 {
        return WorkspaceStorageInspection::Format2SqliteNeedsUpgrade {
            marker,
            database_path: db_path,
            header_generation: header.generation,
        };
    }

    WorkspaceStorageInspection::Format2SqliteReady {
        marker,
        database_path: db_path,
        header_generation: header.generation,
    }
}

pub(crate) fn publish_staged_activation(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
    activated_at: &str,
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    publish_staged_activation_with_faults(
        lease,
        workspace_root,
        expected_workspace,
        activated_at,
        |_| Ok(()),
    )
}

pub(crate) fn publish_staged_activation_with_faults<F>(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
    activated_at: &str,
    on_boundary: F,
) -> std::result::Result<FormatActivationMarker, ActivationError>
where
    F: FnMut(PublishBoundary) -> std::result::Result<(), ActivationError>,
{
    publish_staged_activation_with_faults_and_manifest_limit(
        lease,
        workspace_root,
        expected_workspace,
        activated_at,
        MAX_RETAINED_MANIFEST_BYTES,
        on_boundary,
    )
}

fn cleanup_uncommitted_pre_manifest_staging(
    lease: &WorkspaceLease,
    identity: &WorkspaceIdentity,
    workspace_root: &Path,
) {
    // Only clean up owned pre-manifest staging if this caller still holds the exact
    // workspace directory identity and .sidecar.lock lease.
    if revalidate_lease_and_root(
        lease,
        identity,
        workspace_root,
        "before pre-manifest staging cleanup",
    )
    .is_err()
    {
        return;
    }
    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    match probe_no_follow(&store_dir) {
        PathPresence::Present(meta) if !meta.file_type().is_symlink() && meta.is_dir() => {}
        _ => return,
    }
    for owned in [
        STAGING_DATABASE_FILE,
        "staging.sqlite-wal",
        "staging.sqlite-shm",
        "staging.sqlite-journal",
        IMPORT_MANIFEST_TMP_FILE,
        IMPORT_MANIFEST_FILE,
    ] {
        let path = store_dir.join(owned);
        if ensure_single_link_regular_file(&path).is_ok() {
            let _ = std::fs::remove_file(&path);
        }
    }
    // Non-recursive remove_dir leaves session-store/ intact (failing closed to
    // BlockedNeedsMaintenance) if any foreign or non-single-link entry remains.
    if std::fs::remove_dir(&store_dir).is_ok() {
        let _ = durable_file::sync_directory(workspace_root);
    }
}

/// Removes what this process's own publication left when it failed before its
/// marker was published. Only for the caller that still holds the lease it
/// published under: until the marker exists the JSON files are current, even if
/// they changed meanwhile. After a crash nobody has that certainty, so
/// `assess_maintenance_recovery` decides instead.
pub(super) fn discard_failed_publication(lease: &WorkspaceLease, workspace_root: &Path) {
    let Ok(identity) = verify_lease_and_root(lease, workspace_root) else {
        return;
    };
    let marker = probe_no_follow(&workspace_root.join(ACTIVATION_MARKER_FILE));
    if !matches!(marker, PathPresence::Absent) {
        return;
    }
    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    for owned in [
        workspace_root.join(ACTIVATION_MARKER_TMP_FILE),
        store_dir.join(FINAL_DATABASE_FILE),
    ] {
        if ensure_single_link_regular_file(&owned).is_ok() {
            let _ = std::fs::remove_file(&owned);
        }
    }
    cleanup_uncommitted_pre_manifest_staging(lease, &identity, workspace_root);
}

fn stage_and_persist_retained_manifest(
    workspace_root: &Path,
    store_dir: &Path,
    staging_db: &Path,
    expected_workspace: &str,
    max_retained_manifest_bytes: u64,
) -> std::result::Result<StagingImportManifest, ActivationError> {
    let manifest = stage_import_from_legacy(workspace_root, staging_db, expected_workspace)?;

    ensure_single_link_regular_file(staging_db).map_err(|err| {
        ActivationError::InvalidMarker(format!("staging database ownership check failed: {err}"))
    })?;
    precheck_schema_v3_sqlite_file(staging_db).map_err(ActivationError::InvalidMarker)?;
    let initial_generation = {
        let store = SchemaV3ParityStore::open_read_only(staging_db, expected_workspace)?;
        let header = store.header_snapshot()?;
        if header.schema_version != ORDINARY_ORG_PARITY_SCHEMA_VERSION
            || header.workspace != expected_workspace
            || header.epoch != manifest.epoch
            || header.import_digest.as_deref() != Some(manifest.import_digest.as_str())
        {
            return Err(ActivationError::Store(StoreError::Corrupt));
        }
        header.generation
    };
    let (initial_sqlite_change_counter, initial_database_bytes, initial_database_sha256) =
        fingerprint_sqlite_file(staging_db).map_err(ActivationError::InvalidMarker)?;

    let retained = RetainedImportRecord {
        manifest: manifest.clone(),
        initial_generation,
        initial_sqlite_change_counter,
        initial_database_bytes,
        initial_database_sha256,
    };
    validate_retained_import_record(&retained, expected_workspace)
        .map_err(ActivationError::InvalidMarker)?;
    let manifest_bytes = serde_json::to_vec(&retained)
        .map_err(|err| ActivationError::InvalidMarker(err.to_string()))?;
    if manifest_bytes.len() as u64 > max_retained_manifest_bytes {
        return Err(ActivationError::InvalidMarker(format!(
            "retained import manifest exceeds {max_retained_manifest_bytes}-byte limit"
        )));
    }
    let manifest_tmp = store_dir.join(IMPORT_MANIFEST_TMP_FILE);
    let manifest_final = store_dir.join(IMPORT_MANIFEST_FILE);
    write_regular_file_synced(&manifest_tmp, &manifest_bytes)?;
    durable_file::replace(&manifest_tmp, &manifest_final)?;
    durable_file::sync_directory(store_dir)?;
    Ok(manifest)
}

fn publish_staged_activation_with_faults_and_manifest_limit<F>(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
    activated_at: &str,
    max_retained_manifest_bytes: u64,
    mut on_boundary: F,
) -> std::result::Result<FormatActivationMarker, ActivationError>
where
    F: FnMut(PublishBoundary) -> std::result::Result<(), ActivationError>,
{
    if !is_valid_rfc3339_timestamp(activated_at) {
        return Err(ActivationError::InvalidMarker(
            "invalid activatedAt timestamp".into(),
        ));
    }
    let identity = verify_lease_and_root(lease, workspace_root)?;

    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::LegacyFormat1Clean => {}
        other => {
            return Err(ActivationError::NotLegacyClean(format!(
                "workspace is not clean format-1 legacy: {other:?}"
            )));
        }
    }

    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    std::fs::create_dir(&store_dir)?;
    durable_file::sync_directory(workspace_root)?;

    let staging_db = store_dir.join(STAGING_DATABASE_FILE);
    let manifest = match stage_and_persist_retained_manifest(
        workspace_root,
        &store_dir,
        &staging_db,
        expected_workspace,
        max_retained_manifest_bytes,
    ) {
        Ok(manifest) => manifest,
        Err(err) => {
            cleanup_uncommitted_pre_manifest_staging(lease, &identity, workspace_root);
            return Err(err);
        }
    };

    on_boundary(PublishBoundary::BeforePublishDatabase)?;

    // Recheck lease, directory identity, and legacy source/external-payload manifests before publishing v1.sqlite.
    revalidate_lease_and_root(lease, &identity, workspace_root, "before publish")?;
    verify_inventories_clean(workspace_root, &manifest)?;

    let final_db = store_dir.join(FINAL_DATABASE_FILE);
    durable_file::replace(&staging_db, &final_db)?;
    durable_file::sync_directory(&store_dir)?;

    on_boundary(PublishBoundary::AfterPublishDatabaseBeforeMarker)?;

    // Revalidate lease, workspace identity, and both inventories again immediately before admitting format.json.
    revalidate_lease_and_root(lease, &identity, workspace_root, "before marker publish")?;
    verify_inventories_clean(workspace_root, &manifest)?;

    let marker = FormatActivationMarker {
        format_version: FORMAT_VERSION_SQLITE,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: expected_workspace.to_owned(),
        epoch: manifest.epoch,
        import_digest: manifest.import_digest,
        activated_at: activated_at.to_owned(),
    };
    publish_marker_atomic(lease, &identity, workspace_root, &marker, on_boundary)?;

    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { marker: seen, .. } if seen == marker => {
            Ok(marker)
        }
        other => Err(ActivationError::InvalidMarker(format!(
            "post-activation verification failed: {other:?}"
        ))),
    }
}

/// Evaluates whether an interrupted cutover can safely finish activation or discard
/// owned staging, or whether same-version backup restoration is mandatory.
pub(crate) fn assess_maintenance_recovery(
    workspace_root: &Path,
    expected_workspace: &str,
) -> MaintenanceRecoveryAssessment {
    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::LegacyFormat1Clean => {
            return MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy;
        }
        WorkspaceStorageInspection::Format2SqliteReady {
            marker,
            header_generation,
            ..
        } => {
            return MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 {
                marker,
                header_generation,
            };
        }
        WorkspaceStorageInspection::Format2SqliteNeedsUpgrade {
            marker,
            header_generation,
            ..
        } => {
            return MaintenanceRecoveryAssessment::NeedsSchemaUpgrade {
                marker,
                header_generation,
            };
        }
        WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::RestoreFencePresent,
            reason,
        } => {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore { reason };
        }
        WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::UnpublishedRestoreFence,
            reason,
        } => {
            return match ensure_single_link_regular_file(
                &workspace_root.join(RESTORE_FENCE_TMP_FILE),
            ) {
                Ok(_) => MaintenanceRecoveryAssessment::DiscardableRestoreFenceTemp { reason },
                Err(err) => MaintenanceRecoveryAssessment::RequiresBackupRestore {
                    reason: format!("restore-fence.json.tmp ownership check failed: {err}"),
                },
            };
        }
        WorkspaceStorageInspection::BlockedNeedsMaintenance {
            kind: MaintenanceBlockKind::MissingActivationMarker,
            ..
        } => {}
        WorkspaceStorageInspection::BlockedNeedsMaintenance { reason, .. } => {
            if let Some(marker) = interrupted_transaction_marker(workspace_root, expected_workspace)
            {
                return MaintenanceRecoveryAssessment::RecoverableByOpening { marker };
            }
            return MaintenanceRecoveryAssessment::RequiresBackupRestore { reason };
        }
    }

    // format.json is absent, while format.json.tmp and/or session-store/ exist.
    let marker_tmp_path = workspace_root.join(ACTIVATION_MARKER_TMP_FILE);
    let marker_tmp_present = match probe_no_follow(&marker_tmp_path) {
        PathPresence::Absent => false,
        PathPresence::Present(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                    reason: "format.json.tmp is not a regular non-symlink file".into(),
                };
            }
            true
        }
        PathPresence::Error(err) => {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: format!("unable to inspect format.json.tmp: {err}"),
            };
        }
    };

    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    match probe_no_follow(&store_dir) {
        PathPresence::Absent => {
            // format.json.tmp is only created after v1.sqlite is durably published; seeing it
            // without session-store/ is ambiguous/damaged evidence, not discardable staging.
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: "format.json.tmp exists without session-store directory".into(),
            };
        }
        PathPresence::Error(err) => {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: format!("unable to inspect session-store directory: {err}"),
            };
        }
        PathPresence::Present(_) => {}
    }

    let entries = match list_session_store_entries(&store_dir) {
        Ok(entries) => entries,
        Err(reason) => return MaintenanceRecoveryAssessment::RequiresBackupRestore { reason },
    };

    // Case 1: v1.sqlite was never published — only verified owned staging (staging.sqlite +
    // import-manifest.json matching retained fingerprints and unchanged inventories, with no
    // format.json.tmp) may be classified as discardable; missing/tampered manifests, mutated
    // staging databases, or inventory drift fail closed to RequiresBackupRestore.
    if !entries.contains(FINAL_DATABASE_FILE) {
        if marker_tmp_present {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: "format.json.tmp exists without session-store/v1.sqlite".into(),
            };
        }
        for name in &entries {
            if name != STAGING_DATABASE_FILE && name != IMPORT_MANIFEST_FILE {
                return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                    reason: format!("unexpected file in session-store before DB publish: {name}"),
                };
            }
        }
        if !entries.contains(STAGING_DATABASE_FILE) || !entries.contains(IMPORT_MANIFEST_FILE) {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: "incomplete pre-publish staging set; missing staging.sqlite or import-manifest.json".into(),
            };
        }
        let staging_db = store_dir.join(STAGING_DATABASE_FILE);
        return match verify_import_only_database_and_inventories(
            workspace_root,
            expected_workspace,
            &staging_db,
        ) {
            Ok(_) => MaintenanceRecoveryAssessment::DiscardableOwnedStaging {
                reason: "verified import-only staging files present before v1.sqlite publication"
                    .into(),
            },
            Err(reason) => MaintenanceRecoveryAssessment::RequiresBackupRestore { reason },
        };
    }

    // Case 2: v1.sqlite exists without format.json. Only an import-only DB with unchanged
    // sources/external payloads, exact SQLite change counter/hash/generation, and matching
    // retained manifest may be explicitly recovered or discarded. Coexisting staging.sqlite is ambiguous.
    for name in &entries {
        if name != FINAL_DATABASE_FILE && name != IMPORT_MANIFEST_FILE {
            return MaintenanceRecoveryAssessment::RequiresBackupRestore {
                reason: format!("unsettled or foreign file alongside v1.sqlite: {name}"),
            };
        }
    }

    let final_db = store_dir.join(FINAL_DATABASE_FILE);
    match verify_import_only_database_and_inventories(workspace_root, expected_workspace, &final_db)
    {
        Ok(retained) => MaintenanceRecoveryAssessment::ImportOnlyRecoverable { retained },
        Err(reason) => MaintenanceRecoveryAssessment::RequiresBackupRestore { reason },
    }
}

/// Explicit, lease-held maintenance primitive (2026-11-01 storage design step 5) that completes
/// activation only for a verified import-only `v1.sqlite` with unchanged sources and external
/// payloads. Never invoked automatically by `inspect_workspace_storage_format`; future production
/// or additive-adoption recovery owners (2026-11-07 restore-first profile) decide admission.
pub(crate) fn complete_interrupted_activation(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
    activated_at: &str,
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    if !is_valid_rfc3339_timestamp(activated_at) {
        return Err(ActivationError::InvalidMarker(
            "invalid activatedAt timestamp".into(),
        ));
    }
    let identity = verify_lease_and_root(lease, workspace_root)?;

    let retained = match assess_maintenance_recovery(workspace_root, expected_workspace) {
        MaintenanceRecoveryAssessment::ImportOnlyRecoverable { retained } => retained,
        MaintenanceRecoveryAssessment::RequiresBackupRestore { reason } => {
            return Err(ActivationError::RequiresBackupRestore(reason));
        }
        other => {
            return Err(ActivationError::NotLegacyClean(format!(
                "workspace is not in import-only recoverable state: {other:?}"
            )));
        }
    };

    revalidate_lease_and_root(lease, &identity, workspace_root, "before recovery")?;
    let marker = FormatActivationMarker {
        format_version: FORMAT_VERSION_SQLITE,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: expected_workspace.to_owned(),
        epoch: retained.manifest.epoch,
        import_digest: retained.manifest.import_digest,
        activated_at: activated_at.to_owned(),
    };
    publish_marker_atomic(lease, &identity, workspace_root, &marker, |_| Ok(()))?;

    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { marker: seen, .. } if seen == marker => {
            Ok(marker)
        }
        other => Err(ActivationError::InvalidMarker(format!(
            "post-recovery verification failed: {other:?}"
        ))),
    }
}

/// Explicit, lease-held maintenance primitive (2026-11-01 storage design step 5) that removes
/// owned staging files only when the workspace is verified import-only with unchanged sources
/// and external payloads. Never invoked automatically on startup; future production or
/// additive-adoption recovery owners (2026-11-07 restore-first profile) decide admission.
pub(crate) fn discard_owned_staging(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<(), ActivationError> {
    let identity = verify_lease_and_root(lease, workspace_root)?;

    match assess_maintenance_recovery(workspace_root, expected_workspace) {
        MaintenanceRecoveryAssessment::NoRecoveryNeededLegacy => return Ok(()),
        MaintenanceRecoveryAssessment::DiscardableOwnedStaging { .. }
        | MaintenanceRecoveryAssessment::ImportOnlyRecoverable { .. } => {}
        MaintenanceRecoveryAssessment::NoRecoveryNeededFormat2 { .. }
        | MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. }
        | MaintenanceRecoveryAssessment::RecoverableByOpening { .. } => {
            return Err(ActivationError::NotLegacyClean(
                "refusing to discard an already-activated format-2 workspace".into(),
            ));
        }
        MaintenanceRecoveryAssessment::DiscardableRestoreFenceTemp { reason } => {
            return Err(ActivationError::NotLegacyClean(reason));
        }
        MaintenanceRecoveryAssessment::RequiresBackupRestore { reason } => {
            return Err(ActivationError::RequiresBackupRestore(reason));
        }
    }

    revalidate_lease_and_root(lease, &identity, workspace_root, "before discard")?;

    remove_if_present_no_follow(&workspace_root.join(ACTIVATION_MARKER_TMP_FILE))?;

    let store_dir = workspace_root.join(SESSION_STORE_DIR);
    match probe_no_follow(&store_dir) {
        PathPresence::Absent => {}
        PathPresence::Error(err) => return Err(ActivationError::Io(err)),
        PathPresence::Present(_) => {
            for owned in [
                STAGING_DATABASE_FILE,
                FINAL_DATABASE_FILE,
                IMPORT_MANIFEST_FILE,
                IMPORT_MANIFEST_TMP_FILE,
            ] {
                remove_if_present_no_follow(&store_dir.join(owned))?;
            }
            // Use non-recursive remove_dir so any unexpected foreign file fails loudly rather than being deleted.
            std::fs::remove_dir(&store_dir)?;
        }
    }
    durable_file::sync_directory(workspace_root)?;
    Ok(())
}

/// Explicit, lease-held removal of a restore fence that was never published.
/// Replacement starts only after the fence is renamed and synced, so without a
/// published fence that restore touched nothing. Removes only the temporary file
/// and returns what the workspace needs next. Never invoked automatically.
pub(crate) fn discard_unpublished_restore_fence(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<MaintenanceRecoveryAssessment, ActivationError> {
    let identity = verify_lease_and_root(lease, workspace_root)?;
    match assess_maintenance_recovery(workspace_root, expected_workspace) {
        MaintenanceRecoveryAssessment::DiscardableRestoreFenceTemp { .. } => {}
        MaintenanceRecoveryAssessment::RequiresBackupRestore { reason } => {
            return Err(ActivationError::RequiresBackupRestore(reason));
        }
        other => return Ok(other),
    }
    revalidate_lease_and_root(lease, &identity, workspace_root, "before fence discard")?;
    remove_if_present_no_follow(&workspace_root.join(RESTORE_FENCE_TMP_FILE))?;
    durable_file::sync_directory(workspace_root)?;
    Ok(assess_maintenance_recovery(
        workspace_root,
        expected_workspace,
    ))
}

/// Explicit, lease-held closed-app upgrade from ordinary schema 3 to schema 4.
/// Callers must capture and verify a pre-upgrade schema-3 backup first. Never invoked
/// automatically on runtime startup.
pub(crate) fn upgrade_workspace_schema_v3_to_v4(
    lease: &WorkspaceLease,
    workspace_root: &Path,
    expected_workspace: &str,
    upgraded_at: &str,
) -> std::result::Result<FormatActivationMarker, ActivationError> {
    if !is_valid_rfc3339_timestamp(upgraded_at) {
        return Err(ActivationError::InvalidMarker(
            "invalid upgradedAt timestamp".into(),
        ));
    }
    let identity = verify_lease_and_root(lease, workspace_root)?;
    let (marker, database_path) =
        match inspect_workspace_storage_format(workspace_root, expected_workspace) {
            WorkspaceStorageInspection::Format2SqliteNeedsUpgrade {
                marker,
                database_path,
                ..
            } => (marker, database_path),
            other => {
                return Err(ActivationError::NotLegacyClean(format!(
                    "workspace is not in schema-3 upgradeable state: {other:?}"
                )));
            }
        };

    revalidate_lease_and_root(lease, &identity, workspace_root, "before schema-4 upgrade")?;
    let upgraded_header =
        SchemaV3ParityStore::upgrade_schema_v3_to_v4(&database_path, expected_workspace)?;
    if upgraded_header.schema_version != ORDINARY_ORG_PARITY_SCHEMA_VERSION
        || upgraded_header.epoch != marker.epoch
        || upgraded_header.import_digest.as_deref() != Some(marker.import_digest.as_str())
    {
        return Err(ActivationError::Store(StoreError::Corrupt));
    }

    let upgraded_marker = FormatActivationMarker {
        format_version: FORMAT_VERSION_SQLITE,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: marker.workspace,
        epoch: marker.epoch,
        import_digest: marker.import_digest,
        activated_at: marker.activated_at,
    };
    publish_marker_atomic(lease, &identity, workspace_root, &upgraded_marker, |_| {
        Ok(())
    })?;

    match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { marker: seen, .. }
            if seen == upgraded_marker =>
        {
            Ok(upgraded_marker)
        }
        other => Err(ActivationError::InvalidMarker(format!(
            "post-upgrade verification failed: {other:?}"
        ))),
    }
}

/// Read-only diagnostic surfacing unexpected post-activation changes to legacy
/// `sessions/` or `session-state/` JSON files. Never merges legacy changes into SQL.
pub(crate) fn detect_unexpected_legacy_writes(
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<LegacyWriteDiagnostic, ActivationError> {
    let marker = match inspect_workspace_storage_format(workspace_root, expected_workspace) {
        WorkspaceStorageInspection::Format2SqliteReady { marker, .. }
        | WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { marker, .. } => marker,
        other => {
            return Err(ActivationError::NotLegacyClean(format!(
                "unexpected-legacy-write check requires Format2SqliteReady workspace: {other:?}"
            )));
        }
    };
    super::legacy_drift::compare_with_import(workspace_root, expected_workspace, &marker)
        .map_err(ActivationError::InvalidMarker)
}

/// The same check while the store is open. It reads the marker and the import
/// manifest only: opening and closing the database file here would drop the
/// locks SQLite holds on it in this process.
#[cfg(any(test, feature = "sqlite-activation"))]
pub(crate) fn detect_unexpected_legacy_writes_while_open(
    workspace_root: &Path,
    expected_workspace: &str,
) -> std::result::Result<LegacyWriteDiagnostic, ActivationError> {
    let (marker, _) = inspect_activation_files(workspace_root, expected_workspace)
        .map_err(|blocked| ActivationError::InvalidMarker(format!("{blocked:?}")))?;
    super::legacy_drift::compare_with_import(workspace_root, expected_workspace, &marker)
        .map_err(ActivationError::InvalidMarker)
}

/// Gives a private store made by `SessionStore::initialize` the marker that a
/// published activation would have, without running the legacy import.
#[cfg(test)]
pub(crate) fn activate_store_fixture(workspace_root: &Path, workspace: &str) {
    let digest = "a".repeat(64);
    let db_path = workspace_root
        .join(SESSION_STORE_DIR)
        .join(FINAL_DATABASE_FILE);
    let mut store = SchemaV3ParityStore::open(&db_path, workspace).unwrap();
    store.set_import_digest(&digest).unwrap();
    let marker = FormatActivationMarker {
        format_version: FORMAT_VERSION_SQLITE,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: workspace.into(),
        epoch: store.header_snapshot().unwrap().epoch,
        import_digest: digest,
        activated_at: "2026-12-01T00:00:00Z".into(),
    };
    std::fs::write(
        workspace_root.join(ACTIVATION_MARKER_FILE),
        encode_activation_marker(&marker).unwrap(),
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use sha2::{Digest, Sha256};

    const WORKSPACE: &str = "/workspace/activation-slice4a";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const ACTIVITY: &str = "2026-01-02T00:00:00Z";
    const ACTIVATED_AT: &str = "2026-03-01T12:00:00Z";

    fn sample_session_json(id: &str, label: &str) -> Vec<u8> {
        let mut meta = crate::test_support::test_session_metadata(
            id, label, WORKSPACE, "ended", CREATED, ACTIVITY,
        );
        meta.harness = "codex".into();
        meta.lifecycle = "dead".into();
        meta.lifecycle_phase = "ended".into();
        let mut doc = serde_json::to_value(meta).unwrap();
        doc["metadataRevision"] = serde_json::json!("1");
        serde_json::to_vec(&doc).unwrap()
    }

    fn populate_legacy_workspace(root: &Path) {
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        std::fs::create_dir_all(root.join("session-state")).unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        std::fs::write(
            root.join("sessions/s1.json"),
            sample_session_json("s1", "First legacy session"),
        )
        .unwrap();
        std::fs::write(
            root.join("sessions/s2.json"),
            sample_session_json("s2", "Second legacy session"),
        )
        .unwrap();
        let org_v2 = serde_json::json!({
            "version": 2,
            "sessionId": "s2",
            "createdAt": CREATED,
            "state": "archived",
            "favorited": true,
            "archivedAt": "2026-01-05T00:00:00Z",
            "restoredAt": null,
            "managedWorktree": null,
            "revision": 2,
            "changedAt": "2026-01-05T00:00:00Z"
        });
        std::fs::write(
            root.join("session-state/s2.json"),
            serde_json::to_vec(&org_v2).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("events/s1.ndjson"),
            b"{\"kind\":\"checkpoint\"}\n",
        )
        .unwrap();
    }

    fn file_sha256(path: &Path) -> String {
        hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
    }

    #[test]
    fn marker_codec_and_startup_guard_enforce_strict_validation_and_never_fallback_on_cutover_evidence(
    ) {
        let valid_marker = FormatActivationMarker {
            format_version: FORMAT_VERSION_SQLITE,
            schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
            workspace: WORKSPACE.into(),
            epoch: uuid::Uuid::new_v4().to_string(),
            import_digest: "a".repeat(64),
            activated_at: ACTIVATED_AT.into(),
        };
        let encoded = encode_activation_marker(&valid_marker).unwrap();
        assert_eq!(decode_activation_marker(&encoded).unwrap(), valid_marker);

        // Reject invalid versions, unknown fields, bad digest/epoch/timestamp, and oversize payloads.
        let bad_cases = [
            serde_json::json!({
                "formatVersion": 1,
                "schemaVersion": 3,
                "workspace": WORKSPACE,
                "epoch": valid_marker.epoch,
                "importDigest": valid_marker.import_digest,
                "activatedAt": ACTIVATED_AT
            }),
            serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": 1,
                "workspace": WORKSPACE,
                "epoch": valid_marker.epoch,
                "importDigest": valid_marker.import_digest,
                "activatedAt": ACTIVATED_AT
            }),
            serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": 3,
                "workspace": WORKSPACE,
                "epoch": "not-a-uuid",
                "importDigest": valid_marker.import_digest,
                "activatedAt": ACTIVATED_AT
            }),
            serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": 3,
                "workspace": WORKSPACE,
                "epoch": valid_marker.epoch,
                "importDigest": "short",
                "activatedAt": ACTIVATED_AT
            }),
            serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": 3,
                "workspace": WORKSPACE,
                "epoch": valid_marker.epoch,
                "importDigest": valid_marker.import_digest,
                "activatedAt": "not-rfc3339"
            }),
            serde_json::json!({
                "formatVersion": 2,
                "schemaVersion": 3,
                "workspace": WORKSPACE,
                "epoch": valid_marker.epoch,
                "importDigest": valid_marker.import_digest,
                "activatedAt": ACTIVATED_AT,
                "unexpectedField": true
            }),
        ];
        for bad in bad_cases {
            let bytes = serde_json::to_vec(&bad).unwrap();
            assert!(decode_activation_marker(&bytes).is_err());
        }
        assert!(decode_activation_marker(&vec![b' '; MAX_ACTIVATION_MARKER_BYTES + 1]).is_err());

        // Clean legacy workspace -> LegacyFormat1Clean.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        assert_eq!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::LegacyFormat1Clean
        );

        // Restore fence always blocks normal open.
        std::fs::write(root.join(RESTORE_FENCE_FILE), b"fence").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::RestoreFencePresent,
                ..
            }
        ));
        std::fs::remove_file(root.join(RESTORE_FENCE_FILE)).unwrap();

        // Any session-store/ directory or format.json.tmp without format.json blocks (never falls back to JSON).
        std::fs::create_dir_all(root.join(SESSION_STORE_DIR)).unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));
        std::fs::remove_dir_all(root.join(SESSION_STORE_DIR)).unwrap();

        std::fs::write(root.join(ACTIVATION_MARKER_TMP_FILE), b"{}").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));
        std::fs::remove_file(root.join(ACTIVATION_MARKER_TMP_FILE)).unwrap();

        // Valid format.json with missing database -> MissingDatabase.
        std::fs::write(root.join(ACTIVATION_MARKER_FILE), &encoded).unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingDatabase,
                ..
            }
        ));

        // Schema-1 DB under valid format.json -> DatabaseCorruptOrUnsupported.
        std::fs::create_dir_all(root.join(SESSION_STORE_DIR)).unwrap();
        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        crate::session_store::org_parity::create_legacy_schema_v1_fixture(&db_path, WORKSPACE);
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                ..
            }
        ));
        std::fs::remove_file(&db_path).unwrap();

        // Schema-3 DB with mismatched epoch -> DatabaseMarkerMismatch, and DB bytes stay untouched.
        let mut s3 = SchemaV3ParityStore::create(&db_path, WORKSPACE).unwrap();
        s3.set_import_digest(&valid_marker.import_digest).unwrap();
        drop(s3);
        let hash_before = file_sha256(&db_path);
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseMarkerMismatch,
                ..
            }
        ));
        assert_eq!(file_sha256(&db_path), hash_before);

        // WAL header (2, 2) rejected without creating -shm sidecar.
        let mut raw = std::fs::read(&db_path).unwrap();
        raw[18] = 2;
        raw[19] = 2;
        std::fs::write(&db_path, raw).unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                ..
            }
        ));
        assert!(!root.join(SESSION_STORE_DIR).join("v1.sqlite-shm").exists());
    }

    #[test]
    fn atomic_publish_activates_format2_and_preserves_immutable_legacy_sources() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let s1_before = file_sha256(&root.join("sessions/s1.json"));
        let org_before = file_sha256(&root.join("session-state/s2.json"));

        // Foreign lease must be refused on both Unix and Windows.
        #[cfg(any(unix, windows))]
        {
            let other = tempfile::tempdir().unwrap();
            let foreign_lease = WorkspaceLease::acquire(other.path()).unwrap();
            assert!(matches!(
                publish_staged_activation(&foreign_lease, root, WORKSPACE, ACTIVATED_AT),
                Err(ActivationError::LeaseMismatch(_))
            ));
        }

        let lease = WorkspaceLease::acquire(root).unwrap();
        let marker = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();
        assert_eq!(marker.format_version, FORMAT_VERSION_SQLITE);
        assert_eq!(marker.schema_version, ORDINARY_ORG_PARITY_SCHEMA_VERSION);
        assert_eq!(marker.workspace, WORKSPACE);
        assert_eq!(marker.activated_at, ACTIVATED_AT);

        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let db_hash_before = file_sha256(&db_path);
        match inspect_workspace_storage_format(root, WORKSPACE) {
            WorkspaceStorageInspection::Format2SqliteReady {
                marker: seen,
                database_path,
                header_generation,
            } => {
                assert_eq!(seen, marker);
                assert_eq!(database_path, db_path);
                assert!(header_generation >= 0);
            }
            other => panic!("expected Format2SqliteReady, got {other:?}"),
        }
        assert_eq!(file_sha256(&db_path), db_hash_before);

        // Legacy files untouched; staging DB removed/renamed; second activation refused.
        assert_eq!(file_sha256(&root.join("sessions/s1.json")), s1_before);
        assert_eq!(file_sha256(&root.join("session-state/s2.json")), org_before);
        assert!(!root
            .join(SESSION_STORE_DIR)
            .join(STAGING_DATABASE_FILE)
            .exists());
        assert!(!root.join(ACTIVATION_MARKER_TMP_FILE).exists());
        assert!(matches!(
            publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT),
            Err(ActivationError::NotLegacyClean(_))
        ));
    }

    #[test]
    fn fault_injection_at_every_publish_boundary_blocks_normal_open_and_recovers_cleanly() {
        // (a) BeforePublishDatabase -> DiscardableOwnedStaging -> discard -> LegacyFormat1Clean.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let err =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::BeforePublishDatabase {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            assert!(matches!(
                err,
                Err(ActivationError::FaultInjected(
                    PublishBoundary::BeforePublishDatabase
                ))
            ));
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::MissingActivationMarker,
                    ..
                }
            ));
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::DiscardableOwnedStaging { .. }
            ));
            discard_owned_staging(&lease, root, WORKSPACE).unwrap();
            assert_eq!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::LegacyFormat1Clean
            );
        }

        // (b1) AfterPublishDatabaseBeforeMarker -> ImportOnlyRecoverable -> complete_interrupted_activation -> Format2SqliteReady.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let err =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            assert!(matches!(
                err,
                Err(ActivationError::FaultInjected(
                    PublishBoundary::AfterPublishDatabaseBeforeMarker
                ))
            ));
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::MissingActivationMarker,
                    ..
                }
            ));
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::ImportOnlyRecoverable { .. }
            ));
            let marker =
                complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::Format2SqliteReady { marker: m, .. } if m == marker
            ));
        }

        // (b2) AfterPublishDatabaseBeforeMarker -> explicit discard_owned_staging returns to LegacyFormat1Clean.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            discard_owned_staging(&lease, root, WORKSPACE).unwrap();
            assert_eq!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::LegacyFormat1Clean
            );
        }

        // (c) AfterMarkerTempBeforeRename -> ImportOnlyRecoverable -> complete cleans up temp and activates.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterMarkerTempBeforeRename {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            assert!(root.join(ACTIVATION_MARKER_TMP_FILE).exists());
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::ImportOnlyRecoverable { .. }
            ));
            let _ = complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();
            assert!(!root.join(ACTIVATION_MARKER_TMP_FILE).exists());
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::Format2SqliteReady { .. }
            ));
        }

        // (d) AfterMarkerRenameBeforeDirSync -> valid format.json already exists -> SQL is authoritative; discard refused.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let err =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterMarkerRenameBeforeDirSync {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            assert!(matches!(
                err,
                Err(ActivationError::FaultInjected(
                    PublishBoundary::AfterMarkerRenameBeforeDirSync
                ))
            ));
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::Format2SqliteReady { .. }
            ));
            assert!(discard_owned_staging(&lease, root, WORKSPACE).is_err());
        }
    }

    #[test]
    fn marker_loss_after_post_cutover_sql_writes_blocks_opening_and_forbids_discard_or_json_fallback(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let lease = WorkspaceLease::acquire(root).unwrap();
        let _ = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();

        // Simulate post-cutover SQL write advancing store_header.generation.
        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let mut store = SchemaV3ParityStore::open(&db_path, WORKSPACE).unwrap();
        let new_doc: serde_json::Value =
            serde_json::from_slice(&sample_session_json("s3-post-cutover", "Post cutover"))
                .unwrap();
        store.insert_session(new_doc).unwrap();
        drop(store);

        // Simulate marker deletion after post-cutover SQL writes.
        std::fs::remove_file(root.join(ACTIVATION_MARKER_FILE)).unwrap();

        // Must block normal open (never fall back to JSON).
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));
        // Must require same-version backup restore; forbid both completion and discard.
        assert!(matches!(
            assess_maintenance_recovery(root, WORKSPACE),
            MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
        ));
        assert!(matches!(
            complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT),
            Err(ActivationError::RequiresBackupRestore(_))
        ));
        assert!(matches!(
            discard_owned_staging(&lease, root, WORKSPACE),
            Err(ActivationError::RequiresBackupRestore(_))
        ));
        // Database must remain intact on disk.
        assert!(db_path.exists());

        // Case B: post-cutover SQL write that preserves store_header.generation (e.g. active-session
        // update / deletion_jobs progress) MUST still be detected via SQLite change counter & hash.
        {
            let dir2 = tempfile::tempdir().unwrap();
            let root2 = dir2.path();
            populate_legacy_workspace(root2);
            let lease2 = WorkspaceLease::acquire(root2).unwrap();
            let _ = publish_staged_activation(&lease2, root2, WORKSPACE, ACTIVATED_AT).unwrap();
            let db2 = root2.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
            {
                let conn = Connection::open(&db2).unwrap();
                // Mutate a row without touching store_header.generation.
                conn.execute(
                    "UPDATE sessions SET summary='live output update without gen bump' WHERE id='s1'",
                    [],
                )
                .unwrap();
            }
            std::fs::remove_file(root2.join(ACTIVATION_MARKER_FILE)).unwrap();
            assert!(matches!(
                assess_maintenance_recovery(root2, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                complete_interrupted_activation(&lease2, root2, WORKSPACE, ACTIVATED_AT),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(matches!(
                discard_owned_staging(&lease2, root2, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
        }

        // Case C: orphaned format.json.tmp without session-store/v1.sqlite is ambiguous -> RequiresBackupRestore.
        {
            let dir3 = tempfile::tempdir().unwrap();
            let root3 = dir3.path();
            populate_legacy_workspace(root3);
            std::fs::write(root3.join(ACTIVATION_MARKER_TMP_FILE), b"{}").unwrap();
            assert!(matches!(
                assess_maintenance_recovery(root3, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            let lease3 = WorkspaceLease::acquire(root3).unwrap();
            assert!(matches!(
                discard_owned_staging(&lease3, root3, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
        }
    }

    #[test]
    fn source_drift_during_staging_or_before_recovery_aborts_activation_without_fallback() {
        // Case A: source modified during BeforePublishDatabase -> SourceDrift, no v1.sqlite or format.json.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let root_owned = root.to_path_buf();
            let err = publish_staged_activation_with_faults(
                &lease,
                root,
                WORKSPACE,
                ACTIVATED_AT,
                move |b| {
                    if b == PublishBoundary::BeforePublishDatabase {
                        std::fs::write(
                            root_owned.join("sessions/s1.json"),
                            sample_session_json("s1", "Drifted mid-import"),
                        )
                        .unwrap();
                    }
                    Ok(())
                },
            );
            assert!(matches!(err, Err(ActivationError::SourceDrift { .. })));
            assert!(!root
                .join(SESSION_STORE_DIR)
                .join(FINAL_DATABASE_FILE)
                .exists());
            assert!(!root.join(ACTIVATION_MARKER_FILE).exists());
        }

        // Case B: after interrupted DB publish, legacy source mutates -> recovery refuses both complete and discard.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            std::fs::write(
                root.join("sessions/s9-new.json"),
                sample_session_json("s9-new", "Sneaky legacy write"),
            )
            .unwrap();
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
        }
    }

    #[test]
    fn unexpected_legacy_writes_after_activation_are_diagnosed_without_merging_into_sql() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let lease = WorkspaceLease::acquire(root).unwrap();
        let _ = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();

        let clean = detect_unexpected_legacy_writes(root, WORKSPACE).unwrap();
        assert!(clean.is_clean());

        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let db_hash_before = file_sha256(&db_path);

        // Incompatible legacy writer modifies s1.json, adds rogue.json, and deletes session-state/s2.json.
        std::fs::write(
            root.join("sessions/s1.json"),
            sample_session_json("s1", "Modified by old binary"),
        )
        .unwrap();
        std::fs::write(
            root.join("sessions/rogue.json"),
            sample_session_json("rogue", "Created by old binary"),
        )
        .unwrap();
        std::fs::remove_file(root.join("session-state/s2.json")).unwrap();

        let diag = detect_unexpected_legacy_writes(root, WORKSPACE).unwrap();
        assert_eq!(
            detect_unexpected_legacy_writes_while_open(root, WORKSPACE).unwrap(),
            diag
        );
        assert!(!diag.is_clean());
        assert_eq!(
            diag.changed_or_added_paths,
            vec!["sessions/rogue.json", "sessions/s1.json"]
        );
        assert_eq!(diag.missing_paths, vec!["session-state/s2.json"]);

        // SQLite DB is completely untouched — legacy changes were NEVER merged into SQL.
        assert_eq!(file_sha256(&db_path), db_hash_before);
        let conn = Connection::open(&db_path).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);

        // Tampering import-manifest.json sourceFiles (even with intact importDigest) is rejected!
        let manifest_path = root.join(SESSION_STORE_DIR).join(IMPORT_MANIFEST_FILE);
        let intact = std::fs::read(&manifest_path).unwrap();
        let mut without_externals: serde_json::Value = serde_json::from_slice(&intact).unwrap();
        without_externals["manifest"]
            .as_object_mut()
            .unwrap()
            .remove("externalFiles")
            .unwrap();
        let without_externals = serde_json::to_vec(&without_externals).unwrap();

        // Files in a new folder count, and a removed folder means missing files.
        std::fs::create_dir(root.join("sessions/copy")).unwrap();
        std::fs::write(root.join("sessions/copy/s1.json"), "{}").unwrap();
        std::fs::remove_dir_all(root.join("session-state")).unwrap();
        let nested = detect_unexpected_legacy_writes(root, WORKSPACE).unwrap();
        assert_eq!(
            nested.changed_or_added_paths,
            [
                "sessions/copy/s1.json",
                "sessions/rogue.json",
                "sessions/s1.json"
            ]
        );
        assert_eq!(nested.missing_paths, ["session-state/s2.json"]);

        // A folder can take the place of a file, and a file that of a folder.
        std::fs::write(root.join("session-state"), "").unwrap();
        assert!(detect_unexpected_legacy_writes(root, WORKSPACE).is_err());
        std::fs::remove_file(root.join("session-state")).unwrap();
        std::fs::remove_file(root.join("sessions/s1.json")).unwrap();
        std::fs::create_dir(root.join("sessions/s1.json")).unwrap();
        let replaced = detect_unexpected_legacy_writes(root, WORKSPACE).unwrap();
        assert_eq!(
            replaced.missing_paths,
            ["session-state/s2.json", "sessions/s1.json"]
        );

        let mut retained: RetainedImportRecord = serde_json::from_slice(&intact).unwrap();
        retained.manifest.source_files.pop();
        std::fs::write(&manifest_path, serde_json::to_vec(&retained).unwrap()).unwrap();
        assert!(matches!(
            detect_unexpected_legacy_writes(root, WORKSPACE),
            Err(ActivationError::InvalidMarker(_))
        ));
        // So is a manifest that was cut short, or that lost one of its lists.
        for damaged in [&intact[..intact.len() / 2], &without_externals] {
            std::fs::write(&manifest_path, damaged).unwrap();
            assert!(matches!(
                detect_unexpected_legacy_writes(root, WORKSPACE),
                Err(ActivationError::InvalidMarker(_))
            ));
        }

        // One that is too large is not read at all.
        std::fs::write(&manifest_path, &intact).unwrap();
        let manifest = std::fs::File::options()
            .write(true)
            .open(&manifest_path)
            .unwrap();
        manifest.set_len(MAX_RETAINED_MANIFEST_BYTES + 1).unwrap();
        let oversized = detect_unexpected_legacy_writes_while_open(root, WORKSPACE).unwrap_err();
        assert!(
            format!("{oversized:?}").contains("exceeds"),
            "{oversized:?}"
        );

        // Additional startup guard edge cases: wrong workspace, leftover format.json.tmp,
        // v1.sqlite-journal sidecar, and symlinked format.json.
        assert!(matches!(
            inspect_workspace_storage_format(root, "/wrong/workspace"),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::InvalidActivationMarker,
                ..
            }
        ));
        std::fs::write(root.join(ACTIVATION_MARKER_TMP_FILE), b"{}").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::UnsettledCutoverArtifacts,
                ..
            }
        ));
        std::fs::remove_file(root.join(ACTIVATION_MARKER_TMP_FILE)).unwrap();

        let journal_path = root.join(SESSION_STORE_DIR).join("v1.sqlite-journal");
        std::fs::write(&journal_path, b"hot-journal").unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::UnsettledCutoverArtifacts,
                ..
            }
        ));
        std::fs::remove_file(&journal_path).unwrap();

        #[cfg(unix)]
        {
            let real_marker = root.join("real-format.json");
            std::fs::rename(root.join(ACTIVATION_MARKER_FILE), &real_marker).unwrap();
            std::os::unix::fs::symlink(&real_marker, root.join(ACTIVATION_MARKER_FILE)).unwrap();
            assert!(matches!(
                inspect_workspace_storage_format(root, WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::InvalidActivationMarker,
                    ..
                }
            ));
        }
    }

    #[test]
    fn external_payload_drift_after_interrupted_db_publish_blocks_recovery_completion() {
        let cases: &[(&str, fn(&Path))] = &[
            ("modified event payload", |root: &Path| {
                std::fs::write(
                    root.join("events/s1.ndjson"),
                    b"{\"kind\":\"mutated-during-interruption\"}\n",
                )
                .unwrap();
            }),
            ("deleted event payload", |root: &Path| {
                std::fs::remove_file(root.join("events/s1.ndjson")).unwrap();
            }),
            ("added session-image payload", |root: &Path| {
                std::fs::create_dir_all(root.join("session-images")).unwrap();
                std::fs::write(root.join("session-images/s1-extra.png"), b"png-bytes").unwrap();
            }),
        ];

        for (label, mutate) in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let err =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            assert!(
                matches!(
                    err,
                    Err(ActivationError::FaultInjected(
                        PublishBoundary::AfterPublishDatabaseBeforeMarker
                    ))
                ),
                "case={label}: expected injected fault"
            );

            mutate(root);

            assert!(
                matches!(
                    assess_maintenance_recovery(root, WORKSPACE),
                    MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
                ),
                "case={label}: expected RequiresBackupRestore on external payload drift"
            );
            assert!(
                matches!(
                    complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT),
                    Err(ActivationError::RequiresBackupRestore(_))
                ),
                "case={label}: complete_interrupted_activation must reject external payload drift"
            );
            assert!(
                !root.join(ACTIVATION_MARKER_FILE).exists(),
                "case={label}: format.json must not be published after external payload drift"
            );
            assert!(
                matches!(
                    discard_owned_staging(&lease, root, WORKSPACE),
                    Err(ActivationError::RequiresBackupRestore(_))
                ),
                "case={label}: discard_owned_staging must fail closed on external payload drift"
            );
        }
    }

    #[test]
    fn nonregular_directory_marker_is_rejected_without_opening() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        std::fs::create_dir(root.join(ACTIVATION_MARKER_FILE)).unwrap();

        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::InvalidActivationMarker,
                ..
            }
        ));
        assert!(matches!(
            assess_maintenance_recovery(root, WORKSPACE),
            MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn nonregular_fifo_marker_is_rejected_without_blocking() {
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let fifo_path = root.join(ACTIVATION_MARKER_FILE);
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("mkfifo should execute on Unix");
        assert!(
            status.success(),
            "mkfifo failed for {}",
            fifo_path.display()
        );

        let run_bounded = |f: Box<dyn FnOnce() + Send>| {
            let (tx, rx) = mpsc::channel();
            let handle = std::thread::spawn(move || {
                f();
                let _ = tx.send(());
            });
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(()) => handle.join().expect("bounded test thread should succeed"),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = handle.join();
                    panic!("bounded test thread panicked");
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Unblock any hung O_RDONLY FIFO open before failing the test.
                    use std::os::unix::fs::OpenOptionsExt;
                    let _ = std::fs::OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&fifo_path);
                    panic!("operation blocked on FIFO marker {}", fifo_path.display());
                }
            }
        };

        let root_inspect = root.to_path_buf();
        run_bounded(Box::new(move || {
            assert!(matches!(
                inspect_workspace_storage_format(&root_inspect, WORKSPACE),
                WorkspaceStorageInspection::BlockedNeedsMaintenance {
                    kind: MaintenanceBlockKind::InvalidActivationMarker,
                    ..
                }
            ));
        }));

        let root_recover = root.to_path_buf();
        run_bounded(Box::new(move || {
            assert!(matches!(
                assess_maintenance_recovery(&root_recover, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
        }));

        let fifo_open = fifo_path.clone();
        run_bounded(Box::new(move || {
            let err = open_regular_read_no_follow(&fifo_open)
                .expect_err("FIFO must be rejected by open_regular_read_no_follow");
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }));

        // Exercise the Unix nonblocking open + descriptor validation directly to prove a
        // TOCTOU replacement with a FIFO after symlink_metadata still fails without blocking.
        let fifo_direct = fifo_path.clone();
        run_bounded(Box::new(move || {
            let err = open_regular_file_nonblocking_no_follow(&fifo_direct)
                .expect_err("FIFO must be rejected by nonblocking descriptor validation");
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }));
    }

    #[test]
    fn write_regular_file_synced_does_not_overwrite_preexisting_hardlink_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let target = root.join("external-target.txt");
        let tmp_path = root.join(ACTIVATION_MARKER_TMP_FILE);
        std::fs::write(&target, b"important-unrelated-data").unwrap();
        std::fs::hard_link(&target, &tmp_path).unwrap();

        let res = write_regular_file_synced(&tmp_path, b"replacement-bytes");
        #[cfg(unix)]
        {
            let err = res.expect_err("Unix hardlinked temp path must be rejected");
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
        #[cfg(not(unix))]
        {
            let _ = res;
        }
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"important-unrelated-data",
            "unrelated hardlink target inode must never be modified"
        );
    }

    #[test]
    fn drift_between_database_publish_and_marker_aborts_before_publishing_marker() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let lease = WorkspaceLease::acquire(root).unwrap();
        let root_owned = root.to_path_buf();

        let err = publish_staged_activation_with_faults(
            &lease,
            root,
            WORKSPACE,
            ACTIVATED_AT,
            move |b| {
                if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                    std::fs::write(
                        root_owned.join("events/s1.ndjson"),
                        b"{\"kind\":\"drifted-after-db-publish\"}\n",
                    )
                    .unwrap();
                }
                Ok(())
            },
        );
        assert!(
            matches!(err, Err(ActivationError::SourceDrift { .. })),
            "expected SourceDrift when external payload changes before marker publish, got {err:?}"
        );
        assert!(
            !root.join(ACTIVATION_MARKER_FILE).exists(),
            "format.json must not be published after post-DB-rename drift"
        );
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::MissingActivationMarker,
                ..
            }
        ));
        assert!(matches!(
            assess_maintenance_recovery(root, WORKSPACE),
            MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
        ));
    }

    #[test]
    fn pre_publish_staging_requires_verified_manifest_database_and_clean_inventories_to_discard() {
        // Case A: staging.sqlite without import-manifest.json must NOT be treated as discardable.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let store_dir = root.join(SESSION_STORE_DIR);
            std::fs::create_dir_all(&store_dir).unwrap();
            let staging_db = store_dir.join(STAGING_DATABASE_FILE);
            std::fs::write(&staging_db, b"unverified-foreign-data").unwrap();
            let lease = WorkspaceLease::acquire(root).unwrap();

            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(staging_db.exists());
        }

        // Case B: verified pre-publish staging whose legacy source drifts before discard must fail closed.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::BeforePublishDatabase {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            std::fs::write(
                root.join("sessions/s1.json"),
                sample_session_json("s1", "Drifted before discard"),
            )
            .unwrap();
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(root
                .join(SESSION_STORE_DIR)
                .join(STAGING_DATABASE_FILE)
                .exists());
        }

        // Case C: verified pre-publish staging whose staging.sqlite is mutated must fail closed.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::BeforePublishDatabase {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            let staging_db = root.join(SESSION_STORE_DIR).join(STAGING_DATABASE_FILE);
            {
                let conn = Connection::open(&staging_db).unwrap();
                conn.execute(
                    "UPDATE sessions SET summary='mutated staging' WHERE id='s1'",
                    [],
                )
                .unwrap();
            }
            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
        }
    }

    #[test]
    fn hardlinked_staging_or_final_database_fails_closed_during_recovery() {
        // Case A: hardlinked staging.sqlite before DB publish must not be discardable.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::BeforePublishDatabase {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            let staging_db = root.join(SESSION_STORE_DIR).join(STAGING_DATABASE_FILE);
            let alias = root.join("foreign-staging-alias.sqlite");
            std::fs::hard_link(&staging_db, &alias).unwrap();

            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(staging_db.exists());
            assert!(alias.exists());
        }

        // Case B: hardlinked v1.sqlite after DB publish must refuse both completion and discard.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let _ =
                publish_staged_activation_with_faults(&lease, root, WORKSPACE, ACTIVATED_AT, |b| {
                    if b == PublishBoundary::AfterPublishDatabaseBeforeMarker {
                        Err(ActivationError::FaultInjected(b))
                    } else {
                        Ok(())
                    }
                });
            let final_db = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
            let alias = root.join("foreign-final-alias.sqlite");
            std::fs::hard_link(&final_db, &alias).unwrap();

            assert!(matches!(
                assess_maintenance_recovery(root, WORKSPACE),
                MaintenanceRecoveryAssessment::RequiresBackupRestore { .. }
            ));
            assert!(matches!(
                complete_interrupted_activation(&lease, root, WORKSPACE, ACTIVATED_AT),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
            assert!(!root.join(ACTIVATION_MARKER_FILE).exists());
            assert!(matches!(
                discard_owned_staging(&lease, root, WORKSPACE),
                Err(ActivationError::RequiresBackupRestore(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_workspace_lease_rejects_different_directory_with_hardlinked_lock() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        let lease_a = WorkspaceLease::acquire(dir_a.path()).unwrap();

        // Hardlinking .sidecar.lock into another directory must never authorize dir_b.
        std::fs::hard_link(
            dir_a.path().join(".sidecar.lock"),
            dir_b.path().join(".sidecar.lock"),
        )
        .unwrap();

        let err = lease_a
            .validate_root_directory(dir_b.path())
            .expect_err("lease for dir_a must reject dir_b even with hardlinked .sidecar.lock");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        let err_self = lease_a
            .validate_root_directory(dir_a.path())
            .expect_err("lease for dir_a must reject multi-linked .sidecar.lock");
        assert_eq!(err_self.kind(), io::ErrorKind::InvalidData);

        std::fs::remove_file(dir_b.path().join(".sidecar.lock")).unwrap();
        lease_a
            .validate_root_directory(dir_a.path())
            .expect("lease for dir_a should validate once lock is singly linked again");
    }

    #[test]
    fn startup_guard_rejects_hardlinked_final_database() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let lease = WorkspaceLease::acquire(root).unwrap();
        let _ = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();

        let db_path = root.join(SESSION_STORE_DIR).join(FINAL_DATABASE_FILE);
        let alias = root.join("foreign-active-alias.sqlite");
        std::fs::hard_link(&db_path, &alias).unwrap();

        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::BlockedNeedsMaintenance {
                kind: MaintenanceBlockKind::DatabaseCorruptOrUnsupported,
                ..
            }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn replaced_sidecar_lock_before_publish_or_marker_aborts_with_lease_mismatch() {
        let replace_lock = |root: &Path| {
            let lock_path = root.join(".sidecar.lock");
            std::fs::remove_file(&lock_path).unwrap();
            std::fs::write(&lock_path, b"").unwrap();
        };

        for (boundary, expect_final_db) in [
            (PublishBoundary::BeforePublishDatabase, false),
            (PublishBoundary::AfterPublishDatabaseBeforeMarker, true),
            (PublishBoundary::AfterMarkerTempBeforeRename, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let root_owned = root.to_path_buf();

            let err = publish_staged_activation_with_faults(
                &lease,
                root,
                WORKSPACE,
                ACTIVATED_AT,
                move |b| {
                    if b == boundary {
                        replace_lock(&root_owned);
                    }
                    Ok(())
                },
            );
            assert!(
                matches!(err, Err(ActivationError::LeaseMismatch(_))),
                "boundary={boundary:?}: expected LeaseMismatch after .sidecar.lock replacement, got {err:?}"
            );
            assert_eq!(
                root.join(SESSION_STORE_DIR)
                    .join(FINAL_DATABASE_FILE)
                    .exists(),
                expect_final_db,
                "boundary={boundary:?}: unexpected v1.sqlite presence"
            );
            assert!(
                !root.join(ACTIVATION_MARKER_FILE).exists(),
                "boundary={boundary:?}: format.json must not be published after lock replacement"
            );
        }
    }

    #[test]
    fn retained_manifest_bound_accommodates_100k_record_workspace_with_external_payloads() {
        const RECORD_COUNT: usize = 100_000;
        let digest = "a".repeat(64);
        let mut source_files = Vec::with_capacity(RECORD_COUNT * 2);
        let mut external_files = Vec::with_capacity(RECORD_COUNT * 3);

        // Build strictly sorted UUID-length relative paths matching 100k sessions,
        // 100k organization rows, and 300k event/replay/terminal-size payloads.
        for i in 0..RECORD_COUNT {
            let uuid = format!("00000000-0000-4000-8000-{i:012x}");
            source_files.push(InventoryFileEntry {
                relative_path: format!("session-state/{uuid}.json"),
                byte_len: 320,
                sha256: digest.clone(),
            });
        }
        for i in 0..RECORD_COUNT {
            let uuid = format!("00000000-0000-4000-8000-{i:012x}");
            source_files.push(InventoryFileEntry {
                relative_path: format!("sessions/{uuid}.json"),
                byte_len: 2_048,
                sha256: digest.clone(),
            });
        }
        for i in 0..RECORD_COUNT {
            let uuid = format!("00000000-0000-4000-8000-{i:012x}");
            external_files.push(InventoryFileEntry {
                relative_path: format!("events/{uuid}.ndjson"),
                byte_len: 4_096,
                sha256: digest.clone(),
            });
            external_files.push(InventoryFileEntry {
                relative_path: format!("events/{uuid}.terminal"),
                byte_len: 16_384,
                sha256: digest.clone(),
            });
            external_files.push(InventoryFileEntry {
                relative_path: format!("events/{uuid}.terminal-size"),
                byte_len: 64,
                sha256: digest.clone(),
            });
        }

        let import_digest =
            compute_staging_import_digest(WORKSPACE, &source_files, &external_files);
        let retained = RetainedImportRecord {
            manifest: StagingImportManifest {
                manifest_version: STAGING_MANIFEST_VERSION,
                schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
                workspace: WORKSPACE.into(),
                epoch: uuid::Uuid::new_v4().to_string(),
                import_digest,
                imported_sessions: RECORD_COUNT,
                imported_organization_rows: RECORD_COUNT,
                imported_transfer_fences: 0,
                proven_absent_sessions: 0,
                source_files,
                external_files,
                orphan_organization_records: Vec::new(),
            },
            initial_generation: (RECORD_COUNT * 2) as i64,
            initial_sqlite_change_counter: 1,
            initial_database_bytes: 64 * 1024 * 1024,
            initial_database_sha256: digest,
        };

        validate_retained_import_record(&retained, WORKSPACE).unwrap();
        let serialized = serde_json::to_vec(&retained).unwrap();
        assert!(
            serialized.len() as u64 > 16 * 1024 * 1024,
            "100k inventory fixture should exceed old 16 MiB cap (got {} bytes)",
            serialized.len()
        );
        assert!(
            serialized.len() as u64 <= MAX_RETAINED_MANIFEST_BYTES,
            "100k inventory ({} bytes) must fit within MAX_RETAINED_MANIFEST_BYTES ({MAX_RETAINED_MANIFEST_BYTES})",
            serialized.len()
        );
    }

    #[test]
    fn failed_staging_import_cleans_up_empty_session_store_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        std::fs::write(root.join("sessions/corrupt.json"), b"{not valid json").unwrap();
        let lease = WorkspaceLease::acquire(root).unwrap();

        let err = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT);
        assert!(matches!(
            err,
            Err(ActivationError::StagingImport(
                StagingImportError::Rejected { .. }
            ))
        ));
        assert!(
            !root.join(SESSION_STORE_DIR).exists(),
            "rejected staging import must not leave empty session-store/ behind"
        );
        assert_eq!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::LegacyFormat1Clean
        );
    }

    #[test]
    fn pre_manifest_limit_rejection_cleans_up_staging_and_preserves_clean_legacy_state() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        populate_legacy_workspace(root);
        let lease = WorkspaceLease::acquire(root).unwrap();

        let err = publish_staged_activation_with_faults_and_manifest_limit(
            &lease,
            root,
            WORKSPACE,
            ACTIVATED_AT,
            64,
            |_| Ok(()),
        );
        assert!(
            matches!(err, Err(ActivationError::InvalidMarker(_))),
            "expected InvalidMarker when manifest exceeds configured byte limit, got {err:?}"
        );
        assert!(
            !root.join(SESSION_STORE_DIR).exists(),
            "oversized manifest rejection must clean up staging.sqlite and session-store/"
        );
        assert_eq!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::LegacyFormat1Clean
        );

        // Subsequent normal activation with the default 100k-capable bound must succeed cleanly.
        let marker = publish_staged_activation(&lease, root, WORKSPACE, ACTIVATED_AT).unwrap();
        assert!(matches!(
            inspect_workspace_storage_format(root, WORKSPACE),
            WorkspaceStorageInspection::Format2SqliteReady { marker: seen, .. } if seen == marker
        ));
    }

    #[test]
    fn pre_manifest_cleanup_preserves_foreign_files_hardlinks_and_aborts_on_stale_lease() {
        // Case A: foreign file and hardlinked staging.sqlite are left intact (non-recursive).
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let identity = verify_lease_and_root(&lease, root).unwrap();
            let store_dir = root.join(SESSION_STORE_DIR);
            std::fs::create_dir(&store_dir).unwrap();
            let foreign = store_dir.join("foreign.bin");
            std::fs::write(&foreign, b"keep-me").unwrap();
            let target = root.join("external.sqlite");
            std::fs::write(&target, b"target-bytes").unwrap();
            let hardlinked_staging = store_dir.join(STAGING_DATABASE_FILE);
            std::fs::hard_link(&target, &hardlinked_staging).unwrap();

            cleanup_uncommitted_pre_manifest_staging(&lease, &identity, root);

            assert!(foreign.exists(), "foreign file must never be removed");
            assert!(
                hardlinked_staging.exists(),
                "hardlinked staging.sqlite must never be removed"
            );
            assert!(
                store_dir.exists(),
                "non-empty session-store/ must remain blocked for maintenance"
            );
        }

        // Case B (Unix): replaced .sidecar.lock aborts cleanup before touching any file.
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let identity = verify_lease_and_root(&lease, root).unwrap();
            let store_dir = root.join(SESSION_STORE_DIR);
            std::fs::create_dir(&store_dir).unwrap();
            let staging = store_dir.join(STAGING_DATABASE_FILE);
            std::fs::write(&staging, b"staging-bytes").unwrap();

            let lock_path = root.join(".sidecar.lock");
            std::fs::remove_file(&lock_path).unwrap();
            std::fs::write(&lock_path, b"").unwrap();

            cleanup_uncommitted_pre_manifest_staging(&lease, &identity, root);

            assert!(
                staging.exists(),
                "stale lease must abort pre-manifest cleanup without deleting staging.sqlite"
            );
            assert!(store_dir.exists());
        }

        // Case C (Unix): symlinked session-store directory aborts cleanup without touching target.
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            populate_legacy_workspace(root);
            let lease = WorkspaceLease::acquire(root).unwrap();
            let identity = verify_lease_and_root(&lease, root).unwrap();
            let external_dir = tempfile::tempdir().unwrap();
            let external_file = external_dir.path().join(STAGING_DATABASE_FILE);
            std::fs::write(&external_file, b"external-do-not-delete").unwrap();
            std::os::unix::fs::symlink(external_dir.path(), root.join(SESSION_STORE_DIR)).unwrap();

            cleanup_uncommitted_pre_manifest_staging(&lease, &identity, root);

            assert!(
                external_file.exists(),
                "cleanup must never follow symlinked session-store/"
            );
            assert!(std::fs::symlink_metadata(root.join(SESSION_STORE_DIR))
                .unwrap()
                .file_type()
                .is_symlink());
        }
    }

    #[test]
    fn handover_legacy_drift_and_v3_upgrade_preserve_retained_manifest_and_refuse_runtime_v3() {
        // 1. Handover files imported during activation are tracked cleanly by legacy_drift.rs.
        let ws = tempfile::tempdir().unwrap();
        populate_legacy_workspace(ws.path());
        std::fs::write(ws.path().join("session-state/s1.handover"), b"succ-1").unwrap();
        let lease = WorkspaceLease::acquire(ws.path()).unwrap();
        publish_staged_activation(&lease, ws.path(), WORKSPACE, ACTIVATED_AT).unwrap();
        assert!(detect_unexpected_legacy_writes(ws.path(), WORKSPACE)
            .unwrap()
            .is_clean());

        // Mutating a legacy .handover file after activation is detected as drift.
        std::fs::write(ws.path().join("session-state/s1.handover"), b"succ-2").unwrap();
        let drift = detect_unexpected_legacy_writes(ws.path(), WORKSPACE).unwrap();
        assert_eq!(
            drift.changed_or_added_paths,
            vec!["session-state/s1.handover".to_owned()]
        );

        // 2. Healthy schema-3 workspace is recognized as NeedsSchemaUpgrade offline,
        //    refused by runtime open_activated_workspace without mutating bytes,
        //    and upgrades cleanly via upgrade_workspace_schema_v3_to_v4 while keeping
        //    retained v3 import-manifest.json valid.
        let v3_ws = tempfile::tempdir().unwrap();
        let store_dir = v3_ws.path().join(SESSION_STORE_DIR);
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = store_dir.join(FINAL_DATABASE_FILE);
        super::super::org_parity::create_legacy_schema_v3_fixture(&db_path, WORKSPACE);
        let import_digest = compute_staging_import_digest(WORKSPACE, &[], &[]);
        let epoch: String = {
            let conn = Connection::open(&db_path).unwrap();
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
        let (cc, db_bytes, db_sha) = fingerprint_sqlite_file(&db_path).unwrap();
        let retained_v3 = RetainedImportRecord {
            manifest: StagingImportManifest {
                manifest_version: STAGING_MANIFEST_VERSION,
                schema_version: 3,
                workspace: WORKSPACE.into(),
                epoch: epoch.clone(),
                import_digest: import_digest.clone(),
                imported_sessions: 0,
                imported_organization_rows: 0,
                imported_transfer_fences: 0,
                proven_absent_sessions: 0,
                source_files: Vec::new(),
                external_files: Vec::new(),
                orphan_organization_records: Vec::new(),
            },
            initial_generation: 0,
            initial_sqlite_change_counter: cc,
            initial_database_bytes: db_bytes,
            initial_database_sha256: db_sha,
        };
        std::fs::write(
            store_dir.join(IMPORT_MANIFEST_FILE),
            serde_json::to_vec(&retained_v3).unwrap(),
        )
        .unwrap();
        let marker_v3 = serde_json::json!({
            "formatVersion": FORMAT_VERSION_SQLITE,
            "schemaVersion": 3,
            "workspace": WORKSPACE,
            "epoch": epoch,
            "importDigest": import_digest,
            "activatedAt": ACTIVATED_AT
        });
        std::fs::write(
            v3_ws.path().join(ACTIVATION_MARKER_FILE),
            serde_json::to_vec(&marker_v3).unwrap(),
        )
        .unwrap();

        assert!(matches!(
            inspect_workspace_storage_format(v3_ws.path(), WORKSPACE),
            WorkspaceStorageInspection::Format2SqliteNeedsUpgrade { .. }
        ));
        assert!(matches!(
            assess_maintenance_recovery(v3_ws.path(), WORKSPACE),
            MaintenanceRecoveryAssessment::NeedsSchemaUpgrade { .. }
        ));

        // Runtime open_activated_workspace strictly refuses schema 3 without mutating bytes.
        let v3_db_before = std::fs::read(&db_path).unwrap();
        let v3_marker_before = std::fs::read(v3_ws.path().join(ACTIVATION_MARKER_FILE)).unwrap();
        let lease_v3 = std::sync::Arc::new(WorkspaceLease::acquire(v3_ws.path()).unwrap());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let open_err = match rt.block_on(super::super::SessionStore::open_activated_workspace(
            v3_ws.path().to_path_buf(),
            WORKSPACE.to_owned(),
            std::sync::Arc::clone(&lease_v3),
        )) {
            Err(err) => err,
            Ok(_) => panic!("schema 3 workspace must be refused by open_activated_workspace"),
        };
        assert!(matches!(open_err, StoreError::Unsupported));
        assert_eq!(std::fs::read(&db_path).unwrap(), v3_db_before);
        assert_eq!(
            std::fs::read(v3_ws.path().join(ACTIVATION_MARKER_FILE)).unwrap(),
            v3_marker_before
        );

        // Explicit closed-app upgrade transitions to schema 4 and keeps retained v3 manifest valid.
        let upgraded = upgrade_workspace_schema_v3_to_v4(
            &lease_v3,
            v3_ws.path(),
            WORKSPACE,
            "2026-03-02T00:00:00Z",
        )
        .unwrap();
        assert_eq!(upgraded.schema_version, ORDINARY_ORG_PARITY_SCHEMA_VERSION);
        assert_eq!(upgraded.epoch, epoch);
        assert!(matches!(
            inspect_workspace_storage_format(v3_ws.path(), WORKSPACE),
            WorkspaceStorageInspection::Format2SqliteReady { .. }
        ));
        validate_retained_import_record(&retained_v3, WORKSPACE).unwrap();

        // Runtime open_activated_workspace now succeeds on the upgraded v4 store.
        let store = rt
            .block_on(super::super::SessionStore::open_activated_workspace(
                v3_ws.path().to_path_buf(),
                WORKSPACE.to_owned(),
                lease_v3,
            ))
            .unwrap();
        rt.block_on(store.close()).unwrap();
    }
}
