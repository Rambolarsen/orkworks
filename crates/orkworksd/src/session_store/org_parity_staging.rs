//! Private schema-3 staging import manifest and backup/restore shape verification
//! (ADR 0103 / ADR 0124 / #1244 Slice 3A, #1250 consistency boundary).
//!
//! Strictly offline/private staging qualification. No production consumers, live
//! activation, format-2 marker publication, or automatic retention wiring belong here.

use super::org_parity::{
    compute_transfer_fences_digest, OrganizationLookup, SchemaV3ParityStore,
    ORDINARY_ORG_PARITY_SCHEMA_V3, ORDINARY_ORG_PARITY_SCHEMA_VERSION,
};
use super::{StoreError, MAX_RECORD};
use crate::session_archive::{
    decode_organization_record_bytes, encode_normalized_v2_record_bytes, is_valid_session_id,
    OrganizationRecord, MAX_RECORD_BYTES,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub(crate) const STAGING_MANIFEST_VERSION: u32 = 1;
pub(crate) const BACKUP_MANIFEST_VERSION: u32 = 1;
pub(super) const MAX_HANDOVER_BYTES: u64 = 256;

pub(crate) const BACKUP_EXCLUDED_CATEGORIES: [&str; 8] = [
    "locks",
    "runtime_credentials",
    "transient_native_relay_mailboxes",
    "process_handles",
    "action_grants",
    "global_tool_settings",
    "native_conversations",
    "repository_and_worktree_content",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct InventoryFileEntry {
    pub(crate) relative_path: String,
    pub(crate) byte_len: u64,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OrphanOrganizationEntry {
    pub(crate) relative_path: String,
    pub(crate) session_id: String,
    pub(crate) created_at: String,
    pub(crate) byte_len: u64,
    pub(crate) sha256: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StagingImportIssue {
    pub(crate) relative_path: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StagingImportManifest {
    pub(crate) manifest_version: u32,
    pub(crate) schema_version: i64,
    pub(crate) workspace: String,
    pub(crate) epoch: String,
    pub(crate) import_digest: String,
    pub(crate) imported_sessions: usize,
    pub(crate) imported_organization_rows: usize,
    #[serde(default)]
    pub(crate) imported_transfer_fences: usize,
    pub(crate) proven_absent_sessions: usize,
    pub(crate) source_files: Vec<InventoryFileEntry>,
    pub(crate) external_files: Vec<InventoryFileEntry>,
    pub(crate) orphan_organization_records: Vec<OrphanOrganizationEntry>,
}

/// The disk or database failed, which says nothing about the record.
fn is_storage_failure(error: &StoreError) -> bool {
    match error {
        StoreError::DiskFull | StoreError::Busy | StoreError::Io(_) => true,
        StoreError::Sql(error) => matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::SystemIoFailure | rusqlite::ErrorCode::CannotOpen)
        ),
        _ => false,
    }
}

#[derive(Debug)]
pub(crate) enum StagingImportError {
    Rejected { issues: Vec<StagingImportIssue> },
    SourceDrift { changed_paths: Vec<String> },
    Store(StoreError),
    Io(std::io::Error),
}

impl From<StoreError> for StagingImportError {
    fn from(err: StoreError) -> Self {
        Self::Store(err)
    }
}

impl From<std::io::Error> for StagingImportError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SchemaV3BackupManifest {
    pub(crate) manifest_version: u32,
    pub(crate) schema_version: i64,
    pub(crate) workspace: String,
    pub(crate) epoch: String,
    pub(crate) generation: i64,
    pub(crate) import_digest: Option<String>,
    pub(crate) database_relative_path: String,
    pub(crate) database_bytes: u64,
    pub(crate) database_sha256: String,
    pub(crate) session_count: usize,
    pub(crate) organization_count: usize,
    pub(crate) organization_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transfer_fence_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transfer_fences_digest: Option<String>,
    pub(crate) external_files: Vec<InventoryFileEntry>,
    pub(crate) missing_optional_payloads: Vec<String>,
    pub(crate) excluded_categories: Vec<String>,
    pub(crate) action_grants_restorable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatedSchemaV3Backup {
    pub(crate) manifest: SchemaV3BackupManifest,
    pub(crate) database_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RestoredSchemaV3Backup {
    pub(crate) manifest: SchemaV3BackupManifest,
    pub(crate) restored_db_path: PathBuf,
    pub(crate) restored_external_files: usize,
    pub(crate) action_grants_restored: bool,
    pub(crate) live_runtime_authority_granted: bool,
}

#[derive(Debug)]
pub(crate) enum BackupError {
    UnsupportedSchema(String),
    InvalidManifest(String),
    CorruptBackup(String),
    Conflict(String),
    Store(StoreError),
    Io(std::io::Error),
}

impl From<StoreError> for BackupError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::Unsupported => Self::UnsupportedSchema("unsupported schema version".into()),
            StoreError::Corrupt => Self::CorruptBackup("corrupt schema-3 store".into()),
            StoreError::Conflict => Self::Conflict("store workspace or state conflict".into()),
            other => Self::Store(other),
        }
    }
}

impl From<std::io::Error> for BackupError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

pub(crate) fn stage_import_from_legacy(
    legacy_root: &Path,
    staging_db_path: &Path,
    workspace: &str,
) -> std::result::Result<StagingImportManifest, StagingImportError> {
    stage_import_from_legacy_with_hook(legacy_root, staging_db_path, workspace, || {})
}

struct RemovePathOnDrop(Option<PathBuf>, bool);

impl RemovePathOnDrop {
    fn file(path: PathBuf) -> Self {
        Self(Some(path), false)
    }

    fn dir(path: PathBuf) -> Self {
        Self(Some(path), true)
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for RemovePathOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            if self.1 {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
                for suffix in ["-wal", "-shm"] {
                    let mut sidecar = path.as_os_str().to_os_string();
                    sidecar.push(suffix);
                    let _ = std::fs::remove_file(PathBuf::from(sidecar));
                }
            }
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || rel.chars().any(char::is_control)
    {
        return false;
    }
    let path = Path::new(rel);
    let mut saw_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => saw_normal = true,
            _ => return false,
        }
    }
    saw_normal
}

fn is_excluded_external_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".lock") || lower.ends_with(".pid") || lower.ends_with(".sock") {
        return true;
    }
    // Preserve legitimate session payloads (events/*.ndjson, *.terminal, *.terminal-size,
    // session-images/*) even when a valid session ID happens to contain words like "token" or "relay".
    if lower.ends_with(".ndjson")
        || lower.ends_with(".terminal")
        || lower.ends_with(".terminal-size")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
    {
        return false;
    }
    lower.contains("token")
        || lower.contains("secret")
        || lower.contains("credential")
        || lower.contains("relay")
        || lower.contains("mailbox")
        || lower.contains("action-grant")
        || lower.contains("action_grant")
}

fn inspect_sqlite_backup_header(db_bytes: &[u8]) -> std::result::Result<i64, BackupError> {
    if db_bytes.len() < 100 || &db_bytes[0..16] != b"SQLite format 3\0" {
        return Err(BackupError::CorruptBackup(
            "backup database is not a valid SQLite 3 file".into(),
        ));
    }
    let user_version = i32::from_be_bytes([db_bytes[60], db_bytes[61], db_bytes[62], db_bytes[63]]);
    let app_id = i32::from_be_bytes([db_bytes[68], db_bytes[69], db_bytes[70], db_bytes[71]]);
    let version = i64::from(user_version);
    if i64::from(app_id) != super::APP_ID
        || !matches!(
            version,
            ORDINARY_ORG_PARITY_SCHEMA_V3 | ORDINARY_ORG_PARITY_SCHEMA_VERSION
        )
    {
        return Err(BackupError::UnsupportedSchema(format!(
            "backup database application_id/user_version ({app_id}/{user_version}) is not schema 3 or 4"
        )));
    }
    // Self-contained VACUUM INTO snapshots use rollback journal format (1, 1); reject WAL (2, 2)
    // before opening so validation never triggers SQLite -shm sidecar creation in backup_dir.
    if db_bytes[18] != 1 || db_bytes[19] != 1 {
        return Err(BackupError::CorruptBackup(
            "backup database must be a self-contained non-WAL snapshot".into(),
        ));
    }
    Ok(version)
}

fn ensure_regular_non_symlink(path: &Path) -> std::io::Result<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "path must be a regular non-symlink file",
        ));
    }
    Ok(meta)
}

enum BoundedFileRead {
    WithinLimit(InventoryFileEntry, Vec<u8>),
    TooLarge { byte_len: u64 },
}

pub(super) fn hash_file_streaming_with_prefix(
    path: &Path,
) -> std::io::Result<(u64, String, Vec<u8>)> {
    let meta = ensure_regular_non_symlink(path)?;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut prefix = Vec::with_capacity(100);
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        if prefix.len() < 100 {
            let need = (100 - prefix.len()).min(read);
            prefix.extend_from_slice(&buf[..need]);
        }
        hasher.update(&buf[..read]);
        total += read as u64;
    }
    if total != meta.len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "file length changed while hashing",
        ));
    }
    Ok((total, hex::encode(hasher.finalize()), prefix))
}

pub(super) fn hash_regular_file_entry(
    base_dir: &Path,
    relative_path: &str,
) -> std::io::Result<InventoryFileEntry> {
    let full = base_dir.join(relative_path);
    let (byte_len, sha256, _) = hash_file_streaming_with_prefix(&full)?;
    Ok(InventoryFileEntry {
        relative_path: relative_path.to_owned(),
        byte_len,
        sha256,
    })
}

fn read_bounded_file(
    base_dir: &Path,
    relative_path: &str,
    max_bytes: u64,
) -> std::io::Result<BoundedFileRead> {
    let full = base_dir.join(relative_path);
    let meta = ensure_regular_non_symlink(&full)?;
    if meta.len() > max_bytes {
        return Ok(BoundedFileRead::TooLarge {
            byte_len: meta.len(),
        });
    }
    let file = std::fs::File::open(&full)?;
    let cap = usize::try_from(meta.len().min(max_bytes)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Ok(BoundedFileRead::TooLarge {
            byte_len: bytes.len() as u64,
        });
    }
    if bytes.len() as u64 != meta.len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "file length changed while reading",
        ));
    }
    Ok(BoundedFileRead::WithinLimit(
        InventoryFileEntry {
            relative_path: relative_path.to_owned(),
            byte_len: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
        },
        bytes,
    ))
}

pub(super) fn collect_sorted_dir_files(
    root: &Path,
    subdir: &str,
    skip_excluded: bool,
) -> std::io::Result<Option<Vec<(String, PathBuf)>>> {
    let dir = root.join(subdir);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{subdir} must be a regular directory"),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    }

    let mut out = Vec::new();
    collect_recursive(&dir, subdir, skip_excluded, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Some(out))
}

fn collect_recursive(
    dir: &Path,
    rel_prefix: &str,
    skip_excluded: bool,
    out: &mut Vec<(String, PathBuf)>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> =
        std::fs::read_dir(dir)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "non-UTF-8 file name in inventory",
            ));
        };
        if skip_excluded && is_excluded_external_name(name_str) {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("symlink not permitted in inventory: {rel_prefix}/{name_str}"),
            ));
        }
        let rel = if rel_prefix.is_empty() {
            name_str.to_owned()
        } else {
            format!("{rel_prefix}/{name_str}")
        };
        if meta.is_dir() {
            collect_recursive(&path, &rel, skip_excluded, out)?;
        } else if meta.is_file() {
            out.push((rel, path));
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unsupported file type in inventory: {rel}"),
            ));
        }
    }
    Ok(())
}

/// The digest of an import: the source files, then the external files.
pub(super) struct ImportDigest(Sha256);

impl ImportDigest {
    pub(super) fn new(workspace: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"orkworks-schema-3-staging-import-v1\n");
        hasher.update(workspace.as_bytes());
        hasher.update(b"\n--sources--\n");
        Self(hasher)
    }

    pub(super) fn entry(&mut self, entry: &InventoryFileEntry) {
        self.0.update(entry.relative_path.as_bytes());
        self.0.update(b"\t");
        self.0.update(entry.byte_len.to_string().as_bytes());
        self.0.update(b"\t");
        self.0.update(entry.sha256.as_bytes());
        self.0.update(b"\n");
    }

    pub(super) fn externals(&mut self) {
        self.0.update(b"--externals--\n");
    }

    pub(super) fn finish(self) -> String {
        hex::encode(self.0.finalize())
    }
}

pub(super) fn compute_staging_import_digest(
    workspace: &str,
    source_files: &[InventoryFileEntry],
    external_files: &[InventoryFileEntry],
) -> String {
    let mut digest = ImportDigest::new(workspace);
    source_files.iter().for_each(|entry| digest.entry(entry));
    digest.externals();
    external_files.iter().for_each(|entry| digest.entry(entry));
    digest.finish()
}

pub(super) fn compute_organization_digest(
    records: &[OrganizationRecord],
) -> std::result::Result<String, BackupError> {
    let mut hasher = Sha256::new();
    hasher.update(b"orkworks-schema-3-org-digest-v1\n");
    for record in records {
        let normalized = encode_normalized_v2_record_bytes(record).map_err(|_| {
            BackupError::CorruptBackup("failed to encode organization record".into())
        })?;
        hasher.update(&normalized);
        hasher.update(b"\n");
    }
    Ok(hex::encode(hasher.finalize()))
}

fn hash_legacy_inventory_streaming(
    legacy_root: &Path,
) -> std::io::Result<(Vec<InventoryFileEntry>, Vec<InventoryFileEntry>)> {
    let mut source_entries = Vec::new();
    for subdir in ["sessions", "session-state"] {
        if let Some(files) = collect_sorted_dir_files(legacy_root, subdir, false)? {
            for (rel, _) in files {
                source_entries.push(hash_regular_file_entry(legacy_root, &rel)?);
            }
        }
    }
    source_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let mut external_entries = Vec::new();
    for subdir in ["events", "session-images"] {
        if let Some(files) = collect_sorted_dir_files(legacy_root, subdir, true)? {
            for (rel, _) in files {
                external_entries.push(hash_regular_file_entry(legacy_root, &rel)?);
            }
        }
    }
    external_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok((source_entries, external_entries))
}

fn json_file_stem<'a>(relative_path: &'a str, expected_prefix: &str) -> Option<&'a str> {
    let rest = relative_path.strip_prefix(expected_prefix)?;
    if rest.contains('/') {
        return None;
    }
    rest.strip_suffix(".json")
}

fn handover_file_stem<'a>(relative_path: &'a str, expected_prefix: &str) -> Option<&'a str> {
    let rest = relative_path.strip_prefix(expected_prefix)?;
    if rest.contains('/') {
        return None;
    }
    rest.strip_suffix(".handover")
}

fn stage_import_from_legacy_with_hook<F>(
    legacy_root: &Path,
    staging_db_path: &Path,
    workspace: &str,
    before_source_recheck: F,
) -> std::result::Result<StagingImportManifest, StagingImportError>
where
    F: FnOnce(),
{
    if staging_db_path.exists() {
        return Err(StagingImportError::Store(StoreError::Conflict));
    }

    let session_paths =
        collect_sorted_dir_files(legacy_root, "sessions", false)?.unwrap_or_default();
    let org_paths =
        collect_sorted_dir_files(legacy_root, "session-state", false)?.unwrap_or_default();

    let mut guard = RemovePathOnDrop::file(staging_db_path.to_path_buf());
    let mut store = SchemaV3ParityStore::create(staging_db_path, workspace)?;

    let mut issues: Vec<StagingImportIssue> = Vec::new();
    let mut source_files: Vec<InventoryFileEntry> =
        Vec::with_capacity(session_paths.len() + org_paths.len());
    let mut sessions_by_id: BTreeMap<String, String> = BTreeMap::new();

    // Stream sessions one bounded file at a time into staging, retaining only inventory hashes
    // and (id -> created_at) identities rather than buffering all legacy payloads in memory.
    for (relative_path, _) in &session_paths {
        let Some(stem) = json_file_stem(relative_path, "sessions/") else {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "unexpected non-json or nested file in sessions/".into(),
            });
            continue;
        };
        if !is_valid_session_id(stem) {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "invalid session filename identity".into(),
            });
            continue;
        }
        let (entry, bytes) = match read_bounded_file(legacy_root, relative_path, MAX_RECORD as u64)?
        {
            BoundedFileRead::WithinLimit(entry, bytes) => (entry, bytes),
            BoundedFileRead::TooLarge { .. } => {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "session metadata exceeds 1 MiB limit".into(),
                });
                continue;
            }
        };
        source_files.push(entry);

        let doc: serde_json::Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(_) => {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "invalid session JSON".into(),
                });
                continue;
            }
        };
        drop(bytes);

        let (canonical_doc, record) = match super::canonical(doc) {
            Ok(pair) => pair,
            Err(err) => {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: format!("invalid canonical session metadata: {err:?}"),
                });
                continue;
            }
        };
        if record.metadata.id != stem {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "session filename does not match metadata.id".into(),
            });
            continue;
        }
        if record.metadata.workspace != workspace {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "session workspace does not match target workspace".into(),
            });
            continue;
        }
        if sessions_by_id
            .insert(
                record.metadata.id.clone(),
                record.metadata.created_at.clone(),
            )
            .is_some()
        {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "duplicate session id".into(),
            });
            continue;
        }
        if let Err(err) = store.insert_session(canonical_doc) {
            if is_storage_failure(&err) {
                return Err(err.into());
            }
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: format!("failed to insert session into staging: {err:?}"),
            });
        }
    }

    let mut associated_ids: BTreeSet<String> = BTreeSet::new();
    let mut imported_fence_ids: BTreeSet<String> = BTreeSet::new();
    let mut orphan_organization_records: Vec<OrphanOrganizationEntry> = Vec::new();

    // Stream organization records (4 KiB) and legacy `.handover` fences (256 B) one bounded file
    // at a time directly into staging.
    for (relative_path, _) in &org_paths {
        if let Some(stem) = handover_file_stem(relative_path, "session-state/") {
            if !is_valid_session_id(stem) {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "invalid handover filename identity".into(),
                });
                continue;
            }
            let (entry, bytes) =
                match read_bounded_file(legacy_root, relative_path, MAX_HANDOVER_BYTES)? {
                    BoundedFileRead::WithinLimit(entry, bytes) => (entry, bytes),
                    BoundedFileRead::TooLarge { .. } => {
                        issues.push(StagingImportIssue {
                            relative_path: relative_path.clone(),
                            reason: "handover marker exceeds 256-byte limit".into(),
                        });
                        continue;
                    }
                };
            source_files.push(entry);

            let Ok(owner_id) = std::str::from_utf8(&bytes) else {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "handover marker is not valid UTF-8".into(),
                });
                continue;
            };
            if !is_valid_session_id(owner_id) {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "handover marker body is not a valid session identity".into(),
                });
                continue;
            }
            if !sessions_by_id.contains_key(stem) {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "orphan handover marker without matching session".into(),
                });
                continue;
            }
            if let Err(err) = store.import_legacy_transfer_fence(stem, owner_id) {
                if is_storage_failure(&err) {
                    return Err(err.into());
                }
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: format!("handover marker failed schema-4 validation: {err:?}"),
                });
                continue;
            }
            imported_fence_ids.insert(stem.to_owned());
            continue;
        }
        let Some(stem) = json_file_stem(relative_path, "session-state/") else {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "unexpected non-json/non-handover or nested file in session-state/".into(),
            });
            continue;
        };
        if !is_valid_session_id(stem) {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: "invalid organization filename identity".into(),
            });
            continue;
        }
        let (entry, bytes) = match read_bounded_file(legacy_root, relative_path, MAX_RECORD_BYTES)?
        {
            BoundedFileRead::WithinLimit(entry, bytes) => (entry, bytes),
            BoundedFileRead::TooLarge { .. } => {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: "invalid organization record: TooLarge".into(),
                });
                continue;
            }
        };
        let entry_byte_len = entry.byte_len;
        let entry_sha256 = entry.sha256.clone();
        source_files.push(entry);

        let decoded = match decode_organization_record_bytes(&bytes, stem) {
            Ok(rec) => rec,
            Err(err) => {
                issues.push(StagingImportIssue {
                    relative_path: relative_path.clone(),
                    reason: format!("invalid organization record: {err:?}"),
                });
                continue;
            }
        };
        if let Err(err) = encode_normalized_v2_record_bytes(&decoded) {
            issues.push(StagingImportIssue {
                relative_path: relative_path.clone(),
                reason: format!("normalized v2 organization record exceeds bounds: {err:?}"),
            });
            continue;
        }
        match sessions_by_id.get(&decoded.session_id) {
            Some(expected_created_at) => {
                if decoded.created_at != *expected_created_at {
                    issues.push(StagingImportIssue {
                        relative_path: relative_path.clone(),
                        reason: "creation_identity_mismatch: organization createdAt does not match session createdAt".into(),
                    });
                    continue;
                }
                if let Err(err) = store.import_legacy_organization_bytes(
                    &decoded.session_id,
                    &decoded.created_at,
                    &bytes,
                ) {
                    if is_storage_failure(&err) {
                        return Err(err.into());
                    }
                    issues.push(StagingImportIssue {
                        relative_path: relative_path.clone(),
                        reason: format!("organization row failed schema-3 validation: {err:?}"),
                    });
                    continue;
                }
                associated_ids.insert(decoded.session_id);
            }
            None => {
                orphan_organization_records.push(OrphanOrganizationEntry {
                    relative_path: relative_path.clone(),
                    session_id: decoded.session_id,
                    created_at: decoded.created_at,
                    byte_len: entry_byte_len,
                    sha256: entry_sha256,
                    reason: "orphan_no_session".into(),
                });
            }
        }
    }

    if !issues.is_empty() {
        drop(store);
        return Err(StagingImportError::Rejected { issues });
    }

    let mut external_files = Vec::new();
    for subdir in ["events", "session-images"] {
        if let Some(files) = collect_sorted_dir_files(legacy_root, subdir, true)? {
            for (rel, _) in files {
                external_files.push(hash_regular_file_entry(legacy_root, &rel)?);
            }
        }
    }
    external_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    source_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    let import_digest = compute_staging_import_digest(workspace, &source_files, &external_files);

    store.set_import_digest(&import_digest)?;

    // Post-import verification: verify session identities, complete organization rows, and proven absence.
    let stored_identities = store.session_identities()?;
    let expected_identities: Vec<(String, String)> = sessions_by_id
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if stored_identities != expected_identities {
        drop(store);
        return Err(StagingImportError::Store(StoreError::Corrupt));
    }
    let exported_orgs = store.export_all_organization_rows()?;
    if exported_orgs.len() != associated_ids.len() {
        drop(store);
        return Err(StagingImportError::Store(StoreError::Corrupt));
    }
    let exported_fences = store.export_all_transfer_fences()?;
    if exported_fences.len() != imported_fence_ids.len() {
        drop(store);
        return Err(StagingImportError::Store(StoreError::Corrupt));
    }
    let mut proven_absent_sessions = 0usize;
    for (id, created_at) in &stored_identities {
        match store.read_organization_row(id, created_at)? {
            OrganizationLookup::Present(_) if associated_ids.contains(id.as_str()) => {}
            OrganizationLookup::ProvenAbsent if !associated_ids.contains(id.as_str()) => {
                proven_absent_sessions += 1;
            }
            _ => {
                drop(store);
                return Err(StagingImportError::Store(StoreError::Corrupt));
            }
        }
    }

    let epoch = store.header_snapshot()?.epoch;
    drop(store);

    // Reopen verification ensures persisted file integrity and schema-3 shape after close.
    let reopened = SchemaV3ParityStore::open(staging_db_path, workspace)?;
    let reopened_header = reopened.header_snapshot()?;
    if reopened_header.epoch != epoch
        || reopened_header.import_digest.as_deref() != Some(import_digest.as_str())
    {
        drop(reopened);
        return Err(StagingImportError::Store(StoreError::Corrupt));
    }
    drop(reopened);

    // Recheck source inventory with streaming hashes; any change aborts and removes staging DB.
    before_source_recheck();
    let (re_sources, re_externals) = hash_legacy_inventory_streaming(legacy_root)?;

    let changed_paths =
        diff_inventories(&source_files, &re_sources, &external_files, &re_externals);
    if !changed_paths.is_empty() {
        return Err(StagingImportError::SourceDrift { changed_paths });
    }

    guard.disarm();
    Ok(StagingImportManifest {
        manifest_version: STAGING_MANIFEST_VERSION,
        schema_version: ORDINARY_ORG_PARITY_SCHEMA_VERSION,
        workspace: workspace.to_owned(),
        epoch,
        import_digest,
        imported_sessions: sessions_by_id.len(),
        imported_organization_rows: associated_ids.len(),
        imported_transfer_fences: imported_fence_ids.len(),
        proven_absent_sessions,
        source_files,
        external_files,
        orphan_organization_records,
    })
}

fn diff_inventories(
    before_sources: &[InventoryFileEntry],
    after_sources: &[InventoryFileEntry],
    before_externals: &[InventoryFileEntry],
    after_externals: &[InventoryFileEntry],
) -> Vec<String> {
    let mut before_map: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
    for e in before_sources.iter().chain(before_externals.iter()) {
        before_map.insert(&e.relative_path, (&e.sha256, e.byte_len));
    }
    let mut after_map: BTreeMap<&str, (&str, u64)> = BTreeMap::new();
    for e in after_sources.iter().chain(after_externals.iter()) {
        after_map.insert(&e.relative_path, (&e.sha256, e.byte_len));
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

pub(crate) fn capture_schema_v3_backup(
    store: &SchemaV3ParityStore,
    external_root: Option<&Path>,
    backup_dir: &Path,
) -> std::result::Result<SchemaV3BackupManifest, BackupError> {
    if backup_dir.exists() {
        return Err(BackupError::Conflict(
            "backup destination directory already exists".into(),
        ));
    }

    let header = store.header_snapshot()?;
    let sessions = store.session_identities()?;
    let org_rows = store.export_all_organization_rows()?;
    let organization_digest = compute_organization_digest(&org_rows)?;
    let (transfer_fence_count, transfer_fences_digest) =
        if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
            let (count, digest) = compute_transfer_fences_digest(store.conn())?;
            (Some(count), Some(digest))
        } else {
            (None, None)
        };

    std::fs::create_dir_all(backup_dir)?;
    let mut guard = RemovePathOnDrop::dir(backup_dir.to_path_buf());

    let db_rel = "session-store.sqlite";
    let db_dest = backup_dir.join(db_rel);
    store.vacuum_snapshot_into(&db_dest)?;
    let (database_bytes, database_sha256, _) = hash_file_streaming_with_prefix(&db_dest)?;

    let mut external_files = Vec::new();
    let mut missing_optional_payloads = Vec::new();
    match external_root {
        Some(ext_root) => {
            for subdir in ["events", "session-images"] {
                match collect_sorted_dir_files(ext_root, subdir, true)? {
                    Some(files) => {
                        for (rel, src_path) in files {
                            let dst = backup_dir.join("external").join(&rel);
                            if let Some(parent) = dst.parent() {
                                std::fs::create_dir_all(parent)?;
                            }
                            std::fs::copy(&src_path, &dst)?;
                            let (byte_len, sha256, _) = hash_file_streaming_with_prefix(&dst)?;
                            external_files.push(InventoryFileEntry {
                                relative_path: rel,
                                byte_len,
                                sha256,
                            });
                        }
                    }
                    None => missing_optional_payloads.push(subdir.to_owned()),
                }
            }
        }
        None => {
            missing_optional_payloads.push("events".into());
            missing_optional_payloads.push("session-images".into());
        }
    }
    external_files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let manifest = SchemaV3BackupManifest {
        manifest_version: BACKUP_MANIFEST_VERSION,
        schema_version: header.schema_version,
        workspace: header.workspace.clone(),
        epoch: header.epoch,
        generation: header.generation,
        import_digest: header.import_digest,
        database_relative_path: db_rel.to_owned(),
        database_bytes,
        database_sha256,
        session_count: sessions.len(),
        organization_count: org_rows.len(),
        organization_digest,
        transfer_fence_count,
        transfer_fences_digest,
        external_files,
        missing_optional_payloads,
        excluded_categories: BACKUP_EXCLUDED_CATEGORIES
            .iter()
            .map(|c| (*c).to_owned())
            .collect(),
        action_grants_restorable: false,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| BackupError::InvalidManifest(err.to_string()))?;
    std::fs::write(backup_dir.join("backup-manifest.json"), manifest_bytes)?;

    // Self-validate before acknowledging capture success.
    validate_schema_v3_backup(backup_dir, &header.workspace)?;
    guard.disarm();
    Ok(manifest)
}

pub(crate) fn validate_schema_v3_backup(
    backup_dir: &Path,
    expected_workspace: &str,
) -> std::result::Result<ValidatedSchemaV3Backup, BackupError> {
    let manifest_path = backup_dir.join("backup-manifest.json");
    ensure_regular_non_symlink(&manifest_path).map_err(|err| {
        BackupError::InvalidManifest(format!("invalid backup manifest file: {err}"))
    })?;
    let manifest_bytes = std::fs::read(&manifest_path).map_err(|err| {
        BackupError::InvalidManifest(format!("unreadable backup manifest: {err}"))
    })?;
    let manifest: SchemaV3BackupManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| BackupError::InvalidManifest(format!("invalid backup manifest: {err}")))?;

    if manifest.manifest_version != BACKUP_MANIFEST_VERSION {
        return Err(BackupError::InvalidManifest(
            "unsupported backup manifest version".into(),
        ));
    }
    if !matches!(
        manifest.schema_version,
        ORDINARY_ORG_PARITY_SCHEMA_V3 | ORDINARY_ORG_PARITY_SCHEMA_VERSION
    ) {
        return Err(BackupError::UnsupportedSchema(format!(
            "manifest schema version {} is not supported schema 3 or 4",
            manifest.schema_version
        )));
    }
    match manifest.schema_version {
        ORDINARY_ORG_PARITY_SCHEMA_V3 => {
            if manifest.transfer_fence_count.is_some() || manifest.transfer_fences_digest.is_some()
            {
                return Err(BackupError::InvalidManifest(
                    "schema 3 backup manifest must not carry transfer fence fields".into(),
                ));
            }
        }
        ORDINARY_ORG_PARITY_SCHEMA_VERSION => {
            if manifest.transfer_fence_count.is_none() || manifest.transfer_fences_digest.is_none()
            {
                return Err(BackupError::InvalidManifest(
                    "schema 4 backup manifest must carry transfer fence count and digest".into(),
                ));
            }
        }
        _ => unreachable!(),
    }
    if manifest.workspace != expected_workspace {
        return Err(BackupError::Conflict(
            "backup workspace does not match expected workspace".into(),
        ));
    }
    if manifest.action_grants_restorable {
        return Err(BackupError::InvalidManifest(
            "past action grants must never be restorable".into(),
        ));
    }
    if manifest.database_relative_path != "session-store.sqlite" {
        return Err(BackupError::InvalidManifest(
            "unexpected database relative path in backup manifest".into(),
        ));
    }
    if manifest.generation < 0
        || uuid::Uuid::parse_str(&manifest.epoch)
            .map(|u| u.to_string() != manifest.epoch)
            .unwrap_or(true)
    {
        return Err(BackupError::InvalidManifest(
            "invalid epoch or generation in backup manifest".into(),
        ));
    }
    for required_exclusion in BACKUP_EXCLUDED_CATEGORIES {
        if !manifest
            .excluded_categories
            .iter()
            .any(|c| c == required_exclusion)
        {
            return Err(BackupError::InvalidManifest(format!(
                "backup manifest missing required exclusion category {required_exclusion}"
            )));
        }
    }

    // Scan top-level backup_dir entries before opening SQLite so unexpected files (e.g. smuggled
    // action grants or stray WAL/SHM sidecars) are rejected prior to any SQLite file access.
    let backup_entries = std::fs::read_dir(backup_dir)
        .map_err(|err| BackupError::CorruptBackup(format!("unreadable backup dir: {err}")))?;
    for entry in backup_entries {
        let entry = entry.map_err(|err| {
            BackupError::CorruptBackup(format!("unreadable backup dir entry: {err}"))
        })?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return Err(BackupError::CorruptBackup(
                "non-UTF-8 entry in backup directory".into(),
            ));
        };
        if !matches!(
            name_str,
            "backup-manifest.json" | "session-store.sqlite" | "external"
        ) {
            return Err(BackupError::CorruptBackup(format!(
                "unexpected entry in backup directory: {name_str}"
            )));
        }
    }

    let db_path = backup_dir.join(&manifest.database_relative_path);
    let (actual_db_bytes, actual_db_sha256, header_prefix) =
        hash_file_streaming_with_prefix(&db_path).map_err(|err| {
            BackupError::CorruptBackup(format!("invalid or unreadable backup database: {err}"))
        })?;
    if actual_db_bytes != manifest.database_bytes || actual_db_sha256 != manifest.database_sha256 {
        return Err(BackupError::CorruptBackup(
            "backup database size or sha256 mismatch".into(),
        ));
    }
    let db_version = inspect_sqlite_backup_header(&header_prefix)?;
    if db_version != manifest.schema_version {
        return Err(BackupError::UnsupportedSchema(format!(
            "backup database schema version {db_version} does not match manifest schema version {}",
            manifest.schema_version
        )));
    }

    // Open strictly read-only accepting schema 3 or 4 so old schema 1, reserved schema 2,
    // unknown versions, bad quick_check, and missing parity columns/indexes/FKs are refused
    // without mutating backup bytes or creating WAL sidecars.
    let store =
        SchemaV3ParityStore::open_read_only_accepting_v3_or_v4(&db_path, expected_workspace)?;
    let header = store.header_snapshot()?;
    if header.schema_version != manifest.schema_version
        || header.epoch != manifest.epoch
        || header.generation != manifest.generation
        || header.import_digest != manifest.import_digest
    {
        return Err(BackupError::CorruptBackup(
            "backup database header does not match manifest".into(),
        ));
    }
    let sessions = store.session_identities()?;
    if sessions.len() != manifest.session_count {
        return Err(BackupError::CorruptBackup(
            "backup session count does not match manifest".into(),
        ));
    }
    let org_rows = store.export_all_organization_rows()?;
    if org_rows.len() != manifest.organization_count {
        return Err(BackupError::CorruptBackup(
            "backup organization count does not match manifest".into(),
        ));
    }
    let actual_org_digest = compute_organization_digest(&org_rows)?;
    if actual_org_digest != manifest.organization_digest {
        return Err(BackupError::CorruptBackup(
            "backup organization digest does not match manifest".into(),
        ));
    }
    if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
        let (actual_fence_count, actual_fence_digest) =
            compute_transfer_fences_digest(store.conn())?;
        if Some(actual_fence_count) != manifest.transfer_fence_count
            || Some(actual_fence_digest.as_str()) != manifest.transfer_fences_digest.as_deref()
        {
            return Err(BackupError::CorruptBackup(
                "backup transfer_fences count or digest does not match manifest".into(),
            ));
        }
    }
    drop(store);

    // Validate all listed external files and verify no unlisted/excluded files exist under external/.
    let external_root = backup_dir.join("external");
    let mut expected_external_paths = BTreeSet::new();
    for entry in &manifest.external_files {
        if !is_safe_relative_path(&entry.relative_path)
            || !(entry.relative_path.starts_with("events/")
                || entry.relative_path.starts_with("session-images/"))
        {
            return Err(BackupError::InvalidManifest(format!(
                "unsafe or disallowed external path: {}",
                entry.relative_path
            )));
        }
        if entry
            .relative_path
            .split('/')
            .any(is_excluded_external_name)
        {
            return Err(BackupError::InvalidManifest(format!(
                "excluded file category present in manifest: {}",
                entry.relative_path
            )));
        }
        if !expected_external_paths.insert(entry.relative_path.clone()) {
            return Err(BackupError::InvalidManifest(format!(
                "duplicate external file entry: {}",
                entry.relative_path
            )));
        }
        let file_path = external_root.join(&entry.relative_path);
        let (actual_bytes, actual_sha256, _) = hash_file_streaming_with_prefix(&file_path)
            .map_err(|err| {
                BackupError::CorruptBackup(format!(
                    "missing or invalid external payload {}: {err}",
                    entry.relative_path
                ))
            })?;
        if actual_bytes != entry.byte_len || actual_sha256 != entry.sha256 {
            return Err(BackupError::CorruptBackup(format!(
                "external payload hash/size mismatch: {}",
                entry.relative_path
            )));
        }
    }

    match std::fs::symlink_metadata(&external_root) {
        Ok(ext_meta) => {
            if ext_meta.file_type().is_symlink() || !ext_meta.is_dir() {
                return Err(BackupError::CorruptBackup(
                    "backup external path must be a regular directory".into(),
                ));
            }
            let mut actual_files = Vec::new();
            collect_recursive(&external_root, "", false, &mut actual_files).map_err(|err| {
                BackupError::CorruptBackup(format!("invalid external tree: {err}"))
            })?;
            let actual_set: BTreeSet<String> = actual_files
                .into_iter()
                .map(|(rel, _)| rel.trim_start_matches('/').to_owned())
                .collect();
            if actual_set != expected_external_paths {
                return Err(BackupError::CorruptBackup(
                    "unexpected or unlisted external files present in backup".into(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if !expected_external_paths.is_empty() {
                return Err(BackupError::CorruptBackup(
                    "backup external directory is missing".into(),
                ));
            }
        }
        Err(err) => {
            return Err(BackupError::CorruptBackup(format!(
                "unreadable backup external directory: {err}"
            )));
        }
    }

    Ok(ValidatedSchemaV3Backup {
        manifest,
        database_path: db_path,
    })
}

pub(crate) fn restore_schema_v3_backup(
    backup_dir: &Path,
    expected_workspace: &str,
    dest_dir: &Path,
) -> std::result::Result<RestoredSchemaV3Backup, BackupError> {
    let validated = validate_schema_v3_backup(backup_dir, expected_workspace)?;
    if dest_dir.exists() {
        return Err(BackupError::Conflict(
            "restore destination already exists; quiescent empty destination required".into(),
        ));
    }

    std::fs::create_dir_all(dest_dir)?;
    let mut guard = RemovePathOnDrop::dir(dest_dir.to_path_buf());

    let restored_db_path = dest_dir.join(&validated.manifest.database_relative_path);
    std::fs::copy(&validated.database_path, &restored_db_path)?;
    let (restored_db_bytes, restored_db_sha256, _) =
        hash_file_streaming_with_prefix(&restored_db_path)?;
    if restored_db_bytes != validated.manifest.database_bytes
        || restored_db_sha256 != validated.manifest.database_sha256
    {
        return Err(BackupError::CorruptBackup(
            "restored database verification failed".into(),
        ));
    }

    for entry in &validated.manifest.external_files {
        let src = backup_dir.join("external").join(&entry.relative_path);
        let dst = dest_dir.join("external").join(&entry.relative_path);
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&src, &dst)?;
        let (actual_bytes, actual_sha256, _) = hash_file_streaming_with_prefix(&dst)?;
        if actual_bytes != entry.byte_len || actual_sha256 != entry.sha256 {
            return Err(BackupError::CorruptBackup(format!(
                "restored external payload verification failed: {}",
                entry.relative_path
            )));
        }
    }

    // Reopen restored DB and confirm full schema parity + organization/transfer-fence digests.
    let reopened = if validated.manifest.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
        SchemaV3ParityStore::open(&restored_db_path, expected_workspace)?
    } else {
        SchemaV3ParityStore::open_read_only_accepting_v3_or_v4(
            &restored_db_path,
            expected_workspace,
        )?
    };
    let header = reopened.header_snapshot()?;
    let org_rows = reopened.export_all_organization_rows()?;
    let org_digest = compute_organization_digest(&org_rows)?;
    if header.schema_version != validated.manifest.schema_version
        || header.epoch != validated.manifest.epoch
        || header.generation != validated.manifest.generation
        || header.import_digest != validated.manifest.import_digest
        || org_digest != validated.manifest.organization_digest
    {
        return Err(BackupError::CorruptBackup(
            "restored database header or organization digest mismatch".into(),
        ));
    }
    if header.schema_version == ORDINARY_ORG_PARITY_SCHEMA_VERSION {
        let (fence_count, fence_digest) = compute_transfer_fences_digest(reopened.conn())?;
        if Some(fence_count) != validated.manifest.transfer_fence_count
            || Some(fence_digest.as_str()) != validated.manifest.transfer_fences_digest.as_deref()
        {
            return Err(BackupError::CorruptBackup(
                "restored database transfer_fences digest mismatch".into(),
            ));
        }
    }
    drop(reopened);

    guard.disarm();
    Ok(RestoredSchemaV3Backup {
        restored_external_files: validated.manifest.external_files.len(),
        manifest: validated.manifest,
        restored_db_path,
        action_grants_restored: false,
        live_runtime_authority_granted: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_archive::{
        ManagedHookFileRecord, ManagedWorktreeCleanupStatus, SessionState,
    };
    use rusqlite::Connection;

    const WORKSPACE: &str = "/workspace/org-parity-staging";
    const CREATED: &str = "2026-01-01T00:00:00Z";
    const CHANGED: &str = "2026-01-02T00:00:00Z";
    const ARCHIVED: &str = "2026-01-03T00:00:00Z";

    fn legacy_session_json(id: &str, created_at: &str, status: &str) -> Vec<u8> {
        let mut meta = crate::test_support::test_session_metadata(
            id,
            &format!("Session {id}"),
            WORKSPACE,
            status,
            created_at,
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
        serde_json::to_vec_pretty(&doc).unwrap()
    }

    fn sha256_file(path: &Path) -> String {
        let bytes = std::fs::read(path).unwrap();
        hex::encode(Sha256::digest(&bytes))
    }

    fn seed_valid_legacy_root(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        std::fs::create_dir_all(root.join("session-state")).unwrap();
        std::fs::create_dir_all(root.join("events")).unwrap();
        std::fs::create_dir_all(root.join("session-images")).unwrap();

        let mut snapshots = BTreeMap::new();
        let files: Vec<(PathBuf, Vec<u8>)> = vec![
            (
                root.join("sessions/v1-arch.json"),
                legacy_session_json("v1-arch", CREATED, "ended"),
            ),
            (
                root.join("sessions/v1-closed.json"),
                legacy_session_json("v1-closed", CREATED, "ended"),
            ),
            (
                root.join("sessions/v2-wt.json"),
                legacy_session_json("v2-wt", CREATED, "ended"),
            ),
            (
                root.join("sessions/unorg.json"),
                legacy_session_json("unorg", CREATED, "running"),
            ),
            (
                root.join("session-state/v1-arch.json"),
                serde_json::to_vec(&serde_json::json!({
                    "version": 1,
                    "sessionId": "v1-arch",
                    "createdAt": CREATED,
                    "state": "archived",
                    "revision": 3,
                    "changedAt": CHANGED
                }))
                .unwrap(),
            ),
            (
                root.join("session-state/v1-closed.json"),
                serde_json::to_vec(&serde_json::json!({
                    "version": 1,
                    "sessionId": "v1-closed",
                    "createdAt": CREATED,
                    "state": "closed",
                    "revision": 2,
                    "changedAt": CHANGED
                }))
                .unwrap(),
            ),
            (
                root.join("session-state/v2-wt.json"),
                serde_json::to_vec(&serde_json::json!({
                    "version": 2,
                    "sessionId": "v2-wt",
                    "createdAt": CREATED,
                    "state": "archived",
                    "favorited": true,
                    "archivedAt": ARCHIVED,
                    "restoredAt": null,
                    "managedWorktree": {
                        "root": "/work/trees/v2-wt",
                        "commonDir": "/work/repo/.git",
                        "branch": "feat/v2",
                        "baseRef": "main",
                        "cleanupStatus": "retained_dirty",
                        "cleanupNote": "dirty files",
                        "hookNote": "installed",
                        "managedHookFiles": [
                            {"relativePath": ".claude/settings.local.json", "sha256": "deadbeef"}
                        ]
                    },
                    "revision": 5,
                    "changedAt": ARCHIVED
                }))
                .unwrap(),
            ),
            (
                root.join("session-state/orphan-1.json"),
                serde_json::to_vec(&serde_json::json!({
                    "version": 2,
                    "sessionId": "orphan-1",
                    "createdAt": CREATED,
                    "state": "archived",
                    "favorited": true,
                    "archivedAt": ARCHIVED,
                    "restoredAt": null,
                    "managedWorktree": null,
                    "revision": 1,
                    "changedAt": ARCHIVED
                }))
                .unwrap(),
            ),
            (
                root.join("events/v2-wt.ndjson"),
                b"{\"event\":\"summary\"}\n".to_vec(),
            ),
            (
                root.join("session-images/v2-wt.png"),
                b"fake-png-bytes".to_vec(),
            ),
        ];
        for (path, bytes) in files {
            std::fs::write(&path, &bytes).unwrap();
            snapshots.insert(path, bytes);
        }
        snapshots
    }

    #[test]
    fn staging_import_captures_complete_manifest_promotes_v1_preserves_sources_and_inventories_orphans(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        let original_bytes = seed_valid_legacy_root(&legacy_root);
        let staging_db = dir.path().join("staging-v3.sqlite");

        let manifest = stage_import_from_legacy(&legacy_root, &staging_db, WORKSPACE).unwrap();
        assert_eq!(manifest.manifest_version, STAGING_MANIFEST_VERSION);
        assert_eq!(manifest.schema_version, ORDINARY_ORG_PARITY_SCHEMA_VERSION);
        assert_eq!(manifest.workspace, WORKSPACE);
        assert_eq!(manifest.imported_sessions, 4);
        assert_eq!(manifest.imported_organization_rows, 3);
        assert_eq!(manifest.proven_absent_sessions, 1);
        assert_eq!(manifest.orphan_organization_records.len(), 1);
        assert_eq!(
            manifest.orphan_organization_records[0].session_id,
            "orphan-1"
        );
        assert_eq!(
            manifest.orphan_organization_records[0].reason,
            "orphan_no_session"
        );
        assert_eq!(manifest.external_files.len(), 2);

        // Source payloads must remain byte-for-byte unchanged (never mutated/promoted on disk).
        for (path, before) in &original_bytes {
            assert_eq!(
                std::fs::read(path).unwrap(),
                *before,
                "source file must remain untouched: {}",
                path.display()
            );
        }

        // Reopen staged schema-3 DB and verify import_digest, v1 promotion, v2 worktree, proven absence, and orphan exclusion.
        let store = SchemaV3ParityStore::open(&staging_db, WORKSPACE).unwrap();
        let header = store.header_snapshot().unwrap();
        assert_eq!(header.epoch, manifest.epoch);
        assert_eq!(
            header.import_digest.as_deref(),
            Some(manifest.import_digest.as_str())
        );

        let OrganizationLookup::Present(v1_arch) =
            store.read_organization_row("v1-arch", CREATED).unwrap()
        else {
            panic!("expected v1-arch");
        };
        assert_eq!(v1_arch.state, SessionState::Archived);
        assert!(v1_arch.favorited);
        assert_eq!(v1_arch.archived_at.as_deref(), Some(CHANGED));
        assert_eq!(v1_arch.revision, 3);

        let OrganizationLookup::Present(v1_closed) =
            store.read_organization_row("v1-closed", CREATED).unwrap()
        else {
            panic!("expected v1-closed");
        };
        assert_eq!(v1_closed.state, SessionState::Closed);
        assert!(!v1_closed.favorited);
        assert_eq!(v1_closed.archived_at, None);

        let OrganizationLookup::Present(v2_wt) =
            store.read_organization_row("v2-wt", CREATED).unwrap()
        else {
            panic!("expected v2-wt");
        };
        assert_eq!(
            v2_wt.managed_worktree.as_ref().unwrap().cleanup_status,
            ManagedWorktreeCleanupStatus::RetainedDirty
        );
        assert_eq!(
            v2_wt.managed_worktree.as_ref().unwrap().managed_hook_files,
            vec![ManagedHookFileRecord {
                relative_path: ".claude/settings.local.json".into(),
                sha256: "deadbeef".into(),
            }]
        );

        assert_eq!(
            store.read_organization_row("unorg", CREATED).unwrap(),
            OrganizationLookup::ProvenAbsent
        );
        assert_eq!(
            store.read_organization_row("orphan-1", CREATED).unwrap(),
            OrganizationLookup::SessionMissing
        );
        // Favorites query returns promoted v1-arch and v2-wt.
        let favs = store.list_favorites(10, None).unwrap();
        assert_eq!(favs.rows.len(), 2);
    }

    #[test]
    fn staging_import_fails_closed_on_mismatched_creation_corrupt_unknown_version_and_near_limit_overflow(
    ) {
        // 1. Mismatched creation identity (reused session ID).
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("legacy-mismatch");
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            std::fs::create_dir_all(root.join("session-state")).unwrap();
            std::fs::write(
                root.join("sessions/reused.json"),
                legacy_session_json("reused", "2026-02-01T00:00:00Z", "ended"),
            )
            .unwrap();
            let org_bytes = serde_json::to_vec(&serde_json::json!({
                "version": 2, "sessionId": "reused", "createdAt": CREATED,
                "state": "archived", "favorited": true, "archivedAt": ARCHIVED,
                "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": ARCHIVED
            }))
            .unwrap();
            std::fs::write(root.join("session-state/reused.json"), &org_bytes).unwrap();
            let staging_db = dir.path().join("out.sqlite");
            let err = stage_import_from_legacy(&root, &staging_db, WORKSPACE).unwrap_err();
            let StagingImportError::Rejected { issues } = err else {
                panic!("expected Rejected, got {err:?}");
            };
            assert!(issues
                .iter()
                .any(|i| i.relative_path == "session-state/reused.json"
                    && i.reason.contains("creation")));
            assert!(!staging_db.exists());
            assert_eq!(
                std::fs::read(root.join("session-state/reused.json")).unwrap(),
                org_bytes
            );
        }

        // 2. Corrupt JSON, unknown org version, bad timestamp, and valid <=4 KiB v2 record that
        // overflows 4 KiB once normalized with defaulted managedWorktree keys.
        let near_limit_v2_raw = {
            let base = serde_json::json!({
                "version": 2,
                "sessionId": "bad-org",
                "createdAt": CREATED,
                "state": "archived",
                "favorited": true,
                "archivedAt": ARCHIVED,
                "restoredAt": null,
                "managedWorktree": {
                    "root": "",
                    "commonDir": "/repo/.git",
                    "branch": "main",
                    "baseRef": "main",
                    "cleanupStatus": "active"
                },
                "revision": 1,
                "changedAt": CHANGED
            });
            let base_len = serde_json::to_vec(&base).unwrap().len();
            let root_pad = "x".repeat(4096 - base_len - 10);
            let mut val = base;
            val["managedWorktree"]["root"] = serde_json::json!(format!("/{root_pad}"));
            let raw = serde_json::to_vec(&val).unwrap();
            assert!(
                raw.len() <= 4096,
                "raw v2 fixture must be <= 4096 bytes, got {}",
                raw.len()
            );
            let decoded = decode_organization_record_bytes(&raw, "bad-org")
                .expect("near-limit raw v2 fixture must decode cleanly before normalization");
            assert!(
                encode_normalized_v2_record_bytes(&decoded).is_err(),
                "normalized v2 record must exceed 4096 bytes"
            );
            raw
        };

        for (case_name, org_payload, expected_reason_substr) in [
            (
                "corrupt-json",
                b"{not-valid-json".to_vec(),
                "invalid organization record",
            ),
            (
                "unknown-version",
                serde_json::to_vec(&serde_json::json!({
                    "version": 99, "sessionId": "bad-org", "createdAt": CREATED,
                    "state": "archived", "revision": 1, "changedAt": CHANGED
                }))
                .unwrap(),
                "invalid organization record",
            ),
            (
                "bad-timestamp",
                serde_json::to_vec(&serde_json::json!({
                    "version": 2, "sessionId": "bad-org", "createdAt": CREATED,
                    "state": "archived", "favorited": true, "archivedAt": "not-rfc3339",
                    "restoredAt": null, "managedWorktree": null, "revision": 1, "changedAt": CHANGED
                }))
                .unwrap(),
                "organization row failed schema-3 validation",
            ),
            (
                "near-limit-v2-normalized-growth",
                near_limit_v2_raw,
                "normalized v2 organization record exceeds bounds",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join(case_name);
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            std::fs::create_dir_all(root.join("session-state")).unwrap();
            std::fs::write(
                root.join("sessions/bad-org.json"),
                legacy_session_json("bad-org", CREATED, "ended"),
            )
            .unwrap();
            std::fs::write(root.join("session-state/bad-org.json"), &org_payload).unwrap();
            let staging_db = dir.path().join("out.sqlite");

            let err = stage_import_from_legacy(&root, &staging_db, WORKSPACE).unwrap_err();
            let StagingImportError::Rejected { issues } = err else {
                panic!("case {case_name} should return Rejected, got {err:?}");
            };
            assert!(
                issues.iter().any(|i| i.relative_path == "session-state/bad-org.json"
                    && i.reason.contains(expected_reason_substr)),
                "case {case_name} expected issue for session-state/bad-org.json containing '{expected_reason_substr}', got {issues:?}"
            );
            assert!(
                !staging_db.exists(),
                "case {case_name} must clean up partial staging DB"
            );
            assert_eq!(
                std::fs::read(root.join("session-state/bad-org.json")).unwrap(),
                org_payload
            );
        }

        // 3. Oversized session file (> 1 MiB) is rejected via bounded pre-check without creating staging DB.
        {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("oversized-session");
            std::fs::create_dir_all(root.join("sessions")).unwrap();
            let oversized = vec![b' '; MAX_RECORD + 16];
            std::fs::write(root.join("sessions/huge.json"), &oversized).unwrap();
            let staging_db = dir.path().join("out.sqlite");
            let err = stage_import_from_legacy(&root, &staging_db, WORKSPACE).unwrap_err();
            let StagingImportError::Rejected { issues } = err else {
                panic!("expected Rejected for oversized session, got {err:?}");
            };
            assert!(
                issues
                    .iter()
                    .any(|i| i.relative_path == "sessions/huge.json"
                        && i.reason.contains("exceeds 1 MiB limit")),
                "unexpected oversized session issues: {issues:?}"
            );
            assert!(!staging_db.exists());
        }
    }

    #[test]
    fn staging_import_aborts_on_source_drift_during_import_and_refuses_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        seed_valid_legacy_root(&legacy_root);

        // Existing target staging DB is refused without modifying it.
        let existing_db = dir.path().join("existing.sqlite");
        std::fs::write(&existing_db, b"keep-existing").unwrap();
        assert!(matches!(
            stage_import_from_legacy(&legacy_root, &existing_db, WORKSPACE),
            Err(StagingImportError::Store(StoreError::Conflict))
        ));
        assert_eq!(std::fs::read(&existing_db).unwrap(), b"keep-existing");

        // Source file mutation before post-import recheck aborts with SourceDrift and removes staging DB.
        let staging_db = dir.path().join("drift.sqlite");
        let mutated_path = legacy_root.join("session-state/v1-closed.json");
        let err = stage_import_from_legacy_with_hook(&legacy_root, &staging_db, WORKSPACE, || {
            let mut bytes = std::fs::read(&mutated_path).unwrap();
            bytes.push(b'\n');
            std::fs::write(&mutated_path, bytes).unwrap();
        })
        .unwrap_err();
        assert!(matches!(
            err,
            StagingImportError::SourceDrift { ref changed_paths }
                if changed_paths.iter().any(|p| p == "session-state/v1-closed.json")
        ));
        assert!(!staging_db.exists());
    }

    #[test]
    fn schema_v3_backup_capture_validate_and_restore_bind_epoch_org_digest_externals_and_exclusions(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        seed_valid_legacy_root(&legacy_root);
        // Legitimate session payloads whose session IDs contain "token" or "relay" MUST be kept,
        // while locks, pids, runtime credentials, relay mailboxes, and action grants are excluded.
        std::fs::write(
            legacy_root.join("events/fix-token-refresh.ndjson"),
            b"{\"event\":\"token-session\"}\n",
        )
        .unwrap();
        std::fs::write(
            legacy_root.join("events/fix-token-refresh.terminal-size"),
            b"{\"cols\":120,\"rows\":40}\n",
        )
        .unwrap();
        std::fs::write(
            legacy_root.join("session-images/relay-debug.png"),
            b"png-relay-session",
        )
        .unwrap();
        std::fs::write(legacy_root.join("events/session.lock"), b"lock").unwrap();
        std::fs::write(legacy_root.join("events/daemon.pid"), b"12345").unwrap();
        std::fs::write(legacy_root.join("events/runtime-token.json"), b"secret").unwrap();
        std::fs::write(legacy_root.join("events/relay-mailbox.json"), b"transient").unwrap();
        std::fs::write(legacy_root.join("events/action-grants.json"), b"old-grant").unwrap();

        let staging_db = dir.path().join("v3.sqlite");
        let import_manifest =
            stage_import_from_legacy(&legacy_root, &staging_db, WORKSPACE).unwrap();
        let store = SchemaV3ParityStore::open(&staging_db, WORKSPACE).unwrap();

        let backup_dir = dir.path().join("backup-v3");
        let backup_manifest =
            capture_schema_v3_backup(&store, Some(&legacy_root), &backup_dir).unwrap();
        assert_eq!(backup_manifest.manifest_version, BACKUP_MANIFEST_VERSION);
        assert_eq!(
            backup_manifest.schema_version,
            ORDINARY_ORG_PARITY_SCHEMA_VERSION
        );
        assert_eq!(backup_manifest.workspace, WORKSPACE);
        assert_eq!(backup_manifest.epoch, import_manifest.epoch);
        assert_eq!(
            backup_manifest.import_digest.as_deref(),
            Some(import_manifest.import_digest.as_str())
        );
        assert_eq!(backup_manifest.session_count, 4);
        assert_eq!(backup_manifest.organization_count, 3);
        assert!(!backup_manifest.action_grants_restorable);
        assert_eq!(backup_manifest.external_files.len(), 5);
        assert!(backup_manifest
            .external_files
            .iter()
            .any(|e| e.relative_path == "events/fix-token-refresh.ndjson"));
        assert!(backup_manifest
            .external_files
            .iter()
            .any(|e| e.relative_path == "events/fix-token-refresh.terminal-size"));
        assert!(backup_manifest
            .external_files
            .iter()
            .any(|e| e.relative_path == "session-images/relay-debug.png"));
        for excluded in BACKUP_EXCLUDED_CATEGORIES {
            assert!(
                backup_manifest
                    .excluded_categories
                    .iter()
                    .any(|c| c == excluded),
                "missing excluded category {excluded}"
            );
        }
        // Confirm excluded files were NOT copied into backup_dir/external.
        for excluded_rel in [
            "events/session.lock",
            "events/daemon.pid",
            "events/runtime-token.json",
            "events/relay-mailbox.json",
            "events/action-grants.json",
        ] {
            assert!(!backup_dir.join("external").join(excluded_rel).exists());
        }

        // Validate succeeds repeatedly without mutating backup DB bytes (strict read-only open).
        let db_hash_before = sha256_file(&backup_dir.join("session-store.sqlite"));
        let validated = validate_schema_v3_backup(&backup_dir, WORKSPACE).unwrap();
        assert_eq!(validated.manifest, backup_manifest);
        assert_eq!(
            sha256_file(&backup_dir.join("session-store.sqlite")),
            db_hash_before
        );
        assert!(!backup_dir.join("session-store.sqlite-wal").exists());
        assert!(!backup_dir.join("session-store.sqlite-shm").exists());

        // Restore into quiescent destination succeeds without restoring past action grants or live runtime authority.
        let restore_dest = dir.path().join("restored");
        let restored = restore_schema_v3_backup(&backup_dir, WORKSPACE, &restore_dest).unwrap();
        assert!(!restored.action_grants_restored);
        assert!(!restored.live_runtime_authority_granted);
        assert_eq!(restored.restored_external_files, 5);
        assert_eq!(
            std::fs::read(restore_dest.join("external/events/fix-token-refresh.terminal-size"))
                .unwrap(),
            b"{\"cols\":120,\"rows\":40}\n"
        );
        assert_eq!(
            std::fs::read(restore_dest.join("external/events/v2-wt.ndjson")).unwrap(),
            b"{\"event\":\"summary\"}\n"
        );
        let reopened = SchemaV3ParityStore::open(&restored.restored_db_path, WORKSPACE).unwrap();
        assert_eq!(
            reopened.header_snapshot().unwrap().epoch,
            backup_manifest.epoch
        );
        assert_eq!(reopened.export_all_organization_rows().unwrap().len(), 3);

        // Restoring into an existing destination is refused without clobbering.
        assert!(matches!(
            restore_schema_v3_backup(&backup_dir, WORKSPACE, &restore_dest),
            Err(BackupError::Conflict(_))
        ));
    }

    #[test]
    fn backup_validator_and_restore_refuse_old_schema_1_reserved_schema_2_and_broken_shape() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        seed_valid_legacy_root(&legacy_root);
        let staging_db = dir.path().join("v3.sqlite");
        stage_import_from_legacy(&legacy_root, &staging_db, WORKSPACE).unwrap();
        let store = SchemaV3ParityStore::open(&staging_db, WORKSPACE).unwrap();

        let valid_backup = dir.path().join("valid-backup");
        let manifest = capture_schema_v3_backup(&store, None, &valid_backup).unwrap();

        // 1. Old schema-1 SQLite DB swapped into backup (even with updated manifest hash/size) is refused.
        {
            let b = dir.path().join("b-schema1");
            std::fs::create_dir_all(&b).unwrap();
            let v1_db = b.join("session-store.sqlite");
            crate::session_store::org_parity::create_legacy_schema_v1_fixture(&v1_db, WORKSPACE);
            let mut m = manifest.clone();
            m.database_bytes = std::fs::metadata(&v1_db).unwrap().len();
            m.database_sha256 = sha256_file(&v1_db);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::UnsupportedSchema(_))
            ));
            let dest = dir.path().join("dest-schema1");
            assert!(matches!(
                restore_schema_v3_backup(&b, WORKSPACE, &dest),
                Err(BackupError::UnsupportedSchema(_))
            ));
            assert!(!dest.exists());
        }

        // 2. Reserved linked schema-2 SQLite DB and manifest schema_version != 3 are refused.
        {
            let b = dir.path().join("b-db-schema2");
            std::fs::create_dir_all(&b).unwrap();
            let db = b.join("session-store.sqlite");
            std::fs::copy(valid_backup.join("session-store.sqlite"), &db).unwrap();
            {
                let conn = Connection::open(&db).unwrap();
                conn.pragma_update(None, "user_version", 2_i64).unwrap();
                conn.execute("UPDATE store_header SET schema_version=2", [])
                    .unwrap();
            }
            let mut m = manifest.clone();
            m.database_bytes = std::fs::metadata(&db).unwrap().len();
            m.database_sha256 = sha256_file(&db);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::UnsupportedSchema(_))
            ));
        }
        for bad_ver in [1_i64, 2_i64] {
            let b = dir.path().join(format!("b-manifest-v{bad_ver}"));
            std::fs::create_dir_all(&b).unwrap();
            std::fs::copy(
                valid_backup.join("session-store.sqlite"),
                b.join("session-store.sqlite"),
            )
            .unwrap();
            let mut m = manifest.clone();
            m.schema_version = bad_ver;
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::UnsupportedSchema(_))
            ));
        }

        // 3. Broken schema-3 shape (dropped history_favorites index or missing sessions.metadata)
        // is refused even if DB hash matches.
        for (case_name, alter_sql) in [
            ("b-no-index", "DROP INDEX history_favorites"),
            (
                "b-no-metadata-col",
                "ALTER TABLE sessions DROP COLUMN metadata",
            ),
        ] {
            let b = dir.path().join(case_name);
            std::fs::create_dir_all(&b).unwrap();
            let db = b.join("session-store.sqlite");
            std::fs::copy(valid_backup.join("session-store.sqlite"), &db).unwrap();
            {
                let conn = Connection::open(&db).unwrap();
                conn.execute(alter_sql, []).unwrap();
            }
            let mut m = manifest.clone();
            m.database_bytes = std::fs::metadata(&db).unwrap().len();
            m.database_sha256 = sha256_file(&db);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(
                matches!(
                    validate_schema_v3_backup(&b, WORKSPACE),
                    Err(BackupError::UnsupportedSchema(_))
                ),
                "case {case_name} should return UnsupportedSchema"
            );
        }

        // 4. Manifest claiming action_grants_restorable=true is refused.
        {
            let b = dir.path().join("b-grants");
            std::fs::create_dir_all(&b).unwrap();
            std::fs::copy(
                valid_backup.join("session-store.sqlite"),
                b.join("session-store.sqlite"),
            )
            .unwrap();
            let mut m = manifest.clone();
            m.action_grants_restorable = true;
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::InvalidManifest(_))
            ));
        }
    }

    #[test]
    fn backup_validator_fails_closed_on_tampered_db_epoch_org_row_external_hash_and_path_traversal()
    {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy");
        seed_valid_legacy_root(&legacy_root);
        let staging_db = dir.path().join("v3.sqlite");
        stage_import_from_legacy(&legacy_root, &staging_db, WORKSPACE).unwrap();
        let store = SchemaV3ParityStore::open(&staging_db, WORKSPACE).unwrap();

        let backup_dir = dir.path().join("backup-src");
        let manifest = capture_schema_v3_backup(&store, Some(&legacy_root), &backup_dir).unwrap();

        // Foreign workspace refused.
        assert!(matches!(
            validate_schema_v3_backup(&backup_dir, "/foreign/workspace"),
            Err(BackupError::Conflict(_))
        ));

        // Tampered external file hash refused.
        {
            let b = dir.path().join("b-ext-tamper");
            copy_dir_all(&backup_dir, &b);
            std::fs::write(b.join("external/events/v2-wt.ndjson"), b"tampered").unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // Missing external file refused.
        {
            let b = dir.path().join("b-ext-missing");
            copy_dir_all(&backup_dir, &b);
            std::fs::remove_file(b.join("external/events/v2-wt.ndjson")).unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // Path traversal in manifest external_files refused.
        {
            let b = dir.path().join("b-traversal");
            copy_dir_all(&backup_dir, &b);
            let mut m = manifest.clone();
            m.external_files[0].relative_path = "../escape.txt".into();
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::InvalidManifest(_))
            ));
        }

        // Mismatched epoch in manifest refused.
        {
            let b = dir.path().join("b-epoch");
            copy_dir_all(&backup_dir, &b);
            let mut m = manifest.clone();
            m.epoch = uuid::Uuid::new_v4().to_string();
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // Tampered organization row with recomputed DB hash still caught by organization_digest / decode check.
        {
            let b = dir.path().join("b-org-tamper");
            copy_dir_all(&backup_dir, &b);
            let db = b.join("session-store.sqlite");
            {
                let conn = Connection::open(&db).unwrap();
                conn.execute("UPDATE organization SET favorited=0 WHERE id='v1-arch'", [])
                    .unwrap();
            }
            let mut m = manifest.clone();
            m.database_bytes = std::fs::metadata(&db).unwrap().len();
            m.database_sha256 = sha256_file(&db);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // Smuggled unlisted file in backup root or external/ tree is refused.
        for smuggled_rel in ["action-grants.json", "external/action-grants.json"] {
            let b = dir
                .path()
                .join(format!("b-smuggled-{}", smuggled_rel.replace('/', "-")));
            copy_dir_all(&backup_dir, &b);
            std::fs::write(b.join(smuggled_rel), b"smuggled").unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // WAL-mode schema-3 backup DB is refused before opening without creating -shm sidecars.
        {
            let b = dir.path().join("b-wal-mode");
            copy_dir_all(&backup_dir, &b);
            let db = b.join("session-store.sqlite");
            let mut raw = std::fs::read(&db).unwrap();
            raw[18] = 2;
            raw[19] = 2;
            std::fs::write(&db, &raw).unwrap();
            let mut m = manifest.clone();
            m.database_bytes = raw.len() as u64;
            m.database_sha256 = sha256_hex(&raw);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
            assert!(!b.join("session-store.sqlite-shm").exists());
        }

        // Dangling symlink at <backup_dir>/external is rejected even when external_files is empty.
        #[cfg(unix)]
        {
            let b = dir.path().join("b-dangling-external");
            let empty_manifest = capture_schema_v3_backup(&store, None, &b).unwrap();
            assert!(empty_manifest.external_files.is_empty());
            std::os::unix::fs::symlink(dir.path().join("nonexistent-target"), b.join("external"))
                .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }

        // Drift: sessions.favorited=1 with no organization row is refused even if DB hash is updated.
        {
            let b = dir.path().join("b-fav-drift");
            copy_dir_all(&backup_dir, &b);
            let db = b.join("session-store.sqlite");
            {
                let conn = Connection::open(&db).unwrap();
                conn.execute("UPDATE sessions SET favorited=1 WHERE id='unorg'", [])
                    .unwrap();
            }
            let mut m = manifest.clone();
            m.database_bytes = std::fs::metadata(&db).unwrap().len();
            m.database_sha256 = sha256_file(&db);
            std::fs::write(
                b.join("backup-manifest.json"),
                serde_json::to_vec(&m).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                validate_schema_v3_backup(&b, WORKSPACE),
                Err(BackupError::CorruptBackup(_))
            ));
        }
    }

    #[test]
    fn staging_import_imports_valid_handover_fences_and_rejects_orphan_or_malformed_markers() {
        let dir = tempfile::tempdir().unwrap();
        let legacy_root = dir.path().join("legacy-valid");
        seed_valid_legacy_root(&legacy_root);
        // Predecessor fence pointing to a successor that doesn't exist in sessions/ (valid)
        std::fs::write(
            legacy_root.join("session-state/v1-closed.handover"),
            b"deleted-succ-99",
        )
        .unwrap();
        // Successor self-fence (valid)
        std::fs::write(legacy_root.join("session-state/v2-wt.handover"), b"v2-wt").unwrap();

        let staging_db = dir.path().join("staged.sqlite");
        let manifest = stage_import_from_legacy(&legacy_root, &staging_db, WORKSPACE).unwrap();
        assert_eq!(manifest.schema_version, ORDINARY_ORG_PARITY_SCHEMA_VERSION);
        assert_eq!(manifest.imported_transfer_fences, 2);
        assert!(manifest
            .source_files
            .iter()
            .any(|e| e.relative_path == "session-state/v1-closed.handover"));
        assert!(manifest
            .source_files
            .iter()
            .any(|e| e.relative_path == "session-state/v2-wt.handover"));

        let store = SchemaV3ParityStore::open(&staging_db, WORKSPACE).unwrap();
        let header = store.header_snapshot().unwrap();
        assert_eq!(
            header.generation,
            (manifest.imported_sessions
                + manifest.imported_organization_rows
                + manifest.imported_transfer_fences) as i64
        );
        let fences = store.export_all_transfer_fences().unwrap();
        assert_eq!(fences.len(), 2);
        assert_eq!(fences[0].session_id, "v1-closed");
        assert_eq!(fences[0].owner_session_id, "deleted-succ-99");
        assert_eq!(
            fences[0].role,
            super::super::org_parity::TransferFenceRole::Predecessor
        );
        assert_eq!(fences[0].canonical_root, None);
        assert_eq!(fences[0].fenced_at, None);
        assert_eq!(fences[1].session_id, "v2-wt");
        assert_eq!(fences[1].owner_session_id, "v2-wt");
        assert_eq!(
            fences[1].role,
            super::super::org_parity::TransferFenceRole::Successor
        );
        drop(store);

        // Reject orphan, invalid UTF-8, oversized (>256B), and invalid-ID .handover markers
        let oversized = vec![b'a'; 257];
        let bad_cases: [(&str, &[u8]); 4] = [
            ("session-state/orphan-session.handover", b"succ-1"),
            ("session-state/v1-closed.handover", &[0xff, 0xfe]),
            ("session-state/v1-closed.handover", oversized.as_slice()),
            ("session-state/v1-closed.handover", b"bad/owner id"),
        ];
        for (idx, (rel, body)) in bad_cases.into_iter().enumerate() {
            let root = dir.path().join(format!("legacy-bad-{idx}"));
            seed_valid_legacy_root(&root);
            std::fs::write(root.join(rel), body).unwrap();
            let db = dir.path().join(format!("bad-{idx}.sqlite"));
            assert!(
                matches!(
                    stage_import_from_legacy(&root, &db, WORKSPACE),
                    Err(StagingImportError::Rejected { .. })
                ),
                "expected Rejected for bad handover case {idx} ({rel})"
            );
            assert!(!db.exists(), "partial staging DB must be removed");
        }
    }

    #[test]
    fn staging_backup_validates_and_restores_both_v3_and_v4_with_transfer_fences_digest() {
        let dir = tempfile::tempdir().unwrap();
        // 1. Schema 4 backup includes transfer_fence_count and transfer_fences_digest.
        let legacy_root = dir.path().join("legacy-v4");
        seed_valid_legacy_root(&legacy_root);
        std::fs::write(
            legacy_root.join("session-state/v1-closed.handover"),
            b"succ-x",
        )
        .unwrap();
        let v4_db = dir.path().join("v4.sqlite");
        stage_import_from_legacy(&legacy_root, &v4_db, WORKSPACE).unwrap();
        let v4_store = SchemaV3ParityStore::open(&v4_db, WORKSPACE).unwrap();
        let v4_backup_dir = dir.path().join("backup-v4");
        let v4_manifest =
            capture_schema_v3_backup(&v4_store, Some(&legacy_root), &v4_backup_dir).unwrap();
        assert_eq!(v4_manifest.schema_version, 4);
        assert_eq!(v4_manifest.transfer_fence_count, Some(1));
        assert!(v4_manifest
            .transfer_fences_digest
            .as_deref()
            .is_some_and(|d| d.len() == 64));

        // Tampering with transfer_fences fails validation even if DB sha256 is recomputed.
        let tampered_dir = dir.path().join("backup-v4-tampered");
        copy_dir_all(&v4_backup_dir, &tampered_dir);
        let tampered_db = tampered_dir.join("session-store.sqlite");
        {
            let conn = Connection::open(&tampered_db).unwrap();
            conn.execute(
                "UPDATE transfer_fences SET owner_session_id='succ-y' WHERE session_id='v1-closed'",
                [],
            )
            .unwrap();
        }
        let mut m = v4_manifest.clone();
        m.database_bytes = std::fs::metadata(&tampered_db).unwrap().len();
        m.database_sha256 = sha256_file(&tampered_db);
        std::fs::write(
            tampered_dir.join("backup-manifest.json"),
            serde_json::to_vec(&m).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_schema_v3_backup(&tampered_dir, WORKSPACE),
            Err(BackupError::CorruptBackup(_))
        ));

        let restored_v4 = dir.path().join("restored-v4");
        let restored = restore_schema_v3_backup(&v4_backup_dir, WORKSPACE, &restored_v4).unwrap();
        assert_eq!(restored.manifest.transfer_fence_count, Some(1));

        // 2. Schema 3 backup captures schema_version=3 with None transfer_fence fields and restores.
        let v3_db = dir.path().join("v3.sqlite");
        super::super::org_parity::create_legacy_schema_v3_fixture(&v3_db, WORKSPACE);
        let v3_store =
            SchemaV3ParityStore::open_read_only_accepting_v3_or_v4(&v3_db, WORKSPACE).unwrap();
        let v3_backup_dir = dir.path().join("backup-v3");
        let v3_manifest = capture_schema_v3_backup(&v3_store, None, &v3_backup_dir).unwrap();
        assert_eq!(v3_manifest.schema_version, 3);
        assert_eq!(v3_manifest.transfer_fence_count, None);
        assert_eq!(v3_manifest.transfer_fences_digest, None);

        // Mismatch: schema_version=3 manifest claiming Some(transfer_fence_count) is rejected.
        let bad_v3_dir = dir.path().join("backup-v3-bad");
        copy_dir_all(&v3_backup_dir, &bad_v3_dir);
        let mut bad_m = v3_manifest.clone();
        bad_m.transfer_fence_count = Some(0);
        std::fs::write(
            bad_v3_dir.join("backup-manifest.json"),
            serde_json::to_vec(&bad_m).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            validate_schema_v3_backup(&bad_v3_dir, WORKSPACE),
            Err(BackupError::InvalidManifest(_))
        ));

        let restored_v3 = dir.path().join("restored-v3");
        let r3 = restore_schema_v3_backup(&v3_backup_dir, WORKSPACE, &restored_v3).unwrap();
        assert_eq!(r3.manifest.schema_version, 3);
    }

    fn copy_dir_all(src: &Path, dst: &Path) {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let target = dst.join(entry.file_name());
            if path.is_dir() {
                copy_dir_all(&path, &target);
            } else {
                std::fs::copy(&path, &target).unwrap();
            }
        }
    }
}
