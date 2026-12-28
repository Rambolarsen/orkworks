//! Sidecar-owned session organization, independent of producer metadata snapshots.
use crate::durable_file::{replace as publish_staged_file, sync_directory};
use crate::metadata::session_storage::{JsonRecordDir, SessionStorage};
use crate::session_projection::SessionFileStamp;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::SystemTime,
};

pub(crate) const MAX_RECORD_BYTES: u64 = 4096;
const MAX_CACHED_ACTION_TOKENS: usize = 4096;
const RECORD_VERSION_V1: u8 = 1;
const RECORD_VERSION_V2: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SessionState {
    Active,
    Closed,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ManagedWorktreeCleanupStatus {
    Active,
    Removed,
    RetainedDirty,
    RemovalFailed,
}

impl ManagedWorktreeCleanupStatus {
    pub(crate) fn protects_from_deletion(self) -> bool {
        !matches!(self, Self::Removed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ManagedHookFileRecord {
    pub(crate) relative_path: String,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ManagedWorktreeRecord {
    pub(crate) root: String,
    pub(crate) common_dir: String,
    pub(crate) branch: String,
    pub(crate) base_ref: String,
    pub(crate) cleanup_status: ManagedWorktreeCleanupStatus,
    #[serde(default)]
    pub(crate) cleanup_note: Option<String>,
    #[serde(default)]
    pub(crate) hook_note: Option<String>,
    #[serde(default)]
    pub(crate) managed_hook_files: Vec<ManagedHookFileRecord>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedWorktreeProjection {
    pub(crate) root: String,
    pub(crate) branch: String,
    pub(crate) base_ref: String,
    pub(crate) cleanup_status: ManagedWorktreeCleanupStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cleanup_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hook_note: Option<String>,
}

impl From<ManagedWorktreeRecord> for ManagedWorktreeProjection {
    fn from(value: ManagedWorktreeRecord) -> Self {
        Self {
            root: value.root,
            branch: value.branch,
            base_ref: value.base_ref,
            cleanup_status: value.cleanup_status,
            cleanup_note: value.cleanup_note,
            hook_note: value.hook_note,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrganizationProjection {
    pub(crate) session_state: Option<SessionState>,
    pub(crate) session_action_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) session_state_error: Option<String>,
    pub(crate) favorited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) archived_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) managed_worktree: Option<ManagedWorktreeProjection>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecordV1 {
    version: u8,
    session_id: String,
    created_at: String,
    state: SessionState,
    revision: u64,
    changed_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecordV2 {
    version: u8,
    session_id: String,
    created_at: String,
    state: SessionState,
    favorited: bool,
    archived_at: Option<String>,
    restored_at: Option<String>,
    managed_worktree: Option<ManagedWorktreeRecord>,
    revision: u64,
    changed_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrganizationRecord {
    pub(crate) version: u8,
    pub(crate) session_id: String,
    pub(crate) created_at: String,
    pub(crate) state: SessionState,
    pub(crate) favorited: bool,
    pub(crate) archived_at: Option<String>,
    pub(crate) restored_at: Option<String>,
    pub(crate) managed_worktree: Option<ManagedWorktreeRecord>,
    pub(crate) revision: u64,
    pub(crate) changed_at: String,
}

impl OrganizationRecord {
    pub(crate) fn protects_from_auto_delete(&self) -> bool {
        self.favorited
            || self
                .managed_worktree
                .as_ref()
                .is_some_and(|worktree| worktree.cleanup_status.protects_from_deletion())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OrganizationStateDetails {
    pub(crate) state: SessionState,
    pub(crate) revision: u64,
    pub(crate) favorited: bool,
    pub(crate) archived_at: Option<String>,
    pub(crate) restored_at: Option<String>,
    pub(crate) managed_worktree: Option<ManagedWorktreeRecord>,
}

impl OrganizationStateDetails {
    pub(crate) fn protects_from_auto_delete(&self) -> bool {
        self.favorited
            || self
                .managed_worktree
                .as_ref()
                .is_some_and(|worktree| worktree.cleanup_status.protects_from_deletion())
    }
}

struct CachedOrganizationRecord {
    stamp: SessionFileStamp,
    record: OrganizationRecord,
}

struct CachedActionToken {
    created_at: String,
    revision: u64,
    state: SessionState,
    runtime_key: String,
    cleanup_status: Option<ManagedWorktreeCleanupStatus>,
    token: String,
}

#[derive(Default)]
struct OrganizationCache {
    records: HashMap<String, CachedOrganizationRecord>,
    tokens: HashMap<String, CachedActionToken>,
}

impl OrganizationCache {
    fn invalidate(&mut self, id: &str) {
        self.records.remove(id);
        self.tokens.remove(id);
    }
}

pub(crate) struct OrganizationDirectorySnapshot {
    existing: Option<HashSet<String>>,
}

/// Pure settlement of a cache miss captured by a successful list projection.
#[must_use = "settle the captured action token before returning the projection"]
pub(crate) struct DeferredActionToken {
    store: Arc<OrganizationStore>,
    id: String,
    created_at: String,
    revision: u64,
    state: SessionState,
    runtime_key: Cow<'static, str>,
    cleanup_status: Option<ManagedWorktreeCleanupStatus>,
}

impl DeferredActionToken {
    pub(crate) fn owner(&self) -> &Arc<OrganizationStore> {
        &self.store
    }

    pub(crate) fn settle(self) -> String {
        self.store.action_token(
            &self.id,
            &self.created_at,
            self.revision,
            self.state,
            &self.runtime_key,
            self.cleanup_status,
        )
    }
}

pub(crate) struct OrganizationStore {
    root_dir: PathBuf,
    records: JsonRecordDir,
    claim_dir: PathBuf,
    pub(crate) instance_id: String,
    pending: Mutex<HashSet<String>>,
    cache: Mutex<OrganizationCache>,
}

/// Optional request-local decode candidates. Neither ownership nor bytes may
/// be inferred from a matching path, directory entry or file stamp.
pub(crate) struct PreparedOrganization {
    owner: Weak<OrganizationStore>,
    records: HashMap<String, PreparedOrganizationRecord>,
}

impl PreparedOrganization {
    #[cfg(unix)]
    pub(crate) fn new(
        owner: Weak<OrganizationStore>,
        records: HashMap<String, PreparedOrganizationRecord>,
    ) -> Self {
        Self { owner, records }
    }

    fn take(&mut self, owner: &OrganizationStore, id: &str) -> Option<PreparedOrganizationRecord> {
        if !std::ptr::eq(self.owner.as_ptr(), owner) {
            return None;
        }
        self.records.remove(id)
    }
}

pub(crate) struct PreparedOrganizationRecord {
    bytes: Vec<u8>,
    record: OrganizationRecord,
}

impl PreparedOrganizationRecord {
    #[cfg(unix)]
    pub(crate) fn decode(bytes: Vec<u8>, id: &str) -> io::Result<Self> {
        if bytes.len() as u64 > MAX_RECORD_BYTES || !is_valid_session_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid session state record",
            ));
        }
        let record = parse_record_bytes(&bytes, id)?;
        Ok(Self { bytes, record })
    }
}

/// Whether any durable organization record under `root` (the
/// `session-state/` directory) requires the same retention protection the
/// staged cleanup loop applies: the owning read path
/// (`OrganizationStore::read`) protects anything it would report as an
/// error — bounded-size violations, decode failures, non-current record
/// fields (unknown `version`, a stored identity that does not match its file
/// name, zero `revision`, a persisted `active` state the store never
/// writes) and every invalid-name record — plus any `favorited: true` record
/// (including pre-upgrade `version: 1` `archived` records, which auto-promote
/// to `favorited: true` on read) and any non-removed `managedWorktree`
/// (`active`, `retained_dirty`, or `removal_failed`). Ordinary non-favorited
/// `closed` or clean `archived` records do not protect a deleted source's
/// history. Startup workspace GC uses this as its conservative protection
/// check; identity-bound staged retention (`runtime::retention`) remains the
/// authoritative runtime protection.
pub(crate) fn dir_has_retention_protected_records(root: &Path) -> bool {
    let mut entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        // A missing directory holds nothing to protect; an existing but
        // unlistable directory protects exactly like an unreadable record
        // file. (No record can exist under a non-directory path.)
        Err(_) => {
            return fs::symlink_metadata(root)
                .map(|metadata| metadata.is_dir())
                .unwrap_or(false)
        }
    };
    loop {
        let Some(entry) = entries.next() else { break };
        let Ok(entry) = entry else { return true };
        if !entry.path().is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        let Some(id) = file_name.strip_suffix(".json") else {
            return true;
        };
        if !is_valid_session_id(id) {
            return true;
        }
        let Ok(record) = read_record_file(&entry.path(), id) else {
            return true;
        };
        if record.protects_from_auto_delete() {
            return true;
        }
    }
    false
}

pub(crate) fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Bounded read and strict v1/v2 decode of one durable organization record file,
/// mirroring `OrganizationStore::read`'s size and validation rules: any read
/// error, oversized file, invalid version, mismatched ID, zero revision, or
/// persisted `active` state is rejected as invalid (and therefore protected).
fn read_record_file(path: &Path, expected_id: &str) -> io::Result<OrganizationRecord> {
    let file = fs::File::open(path)?;
    decode_record_from_reader(file, expected_id, None)
}

fn decode_record_from_reader(
    file: fs::File,
    expected_id: &str,
    prepared: Option<PreparedOrganizationRecord>,
) -> io::Result<OrganizationRecord> {
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Session state exceeds limit",
        ));
    }
    if let Some(prepared) =
        prepared.filter(|value| value.bytes == bytes && value.record.session_id == expected_id)
    {
        #[cfg(all(test, unix))]
        PREPARED_ORGANIZATION_REUSES.with(|count| count.set(count.get() + 1));
        return Ok(prepared.record);
    }
    parse_record_bytes(&bytes, expected_id)
}

#[allow(dead_code)] // Consumed by private schema-3 organization parity slice (#1244).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrganizationCodecError {
    Invalid,
    TooLarge,
}

#[allow(dead_code)] // Consumed by private schema-3 organization parity slice (#1244).
pub(crate) fn decode_organization_record_bytes(
    bytes: &[u8],
    expected_id: &str,
) -> std::result::Result<OrganizationRecord, OrganizationCodecError> {
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(OrganizationCodecError::TooLarge);
    }
    if !is_valid_session_id(expected_id) {
        return Err(OrganizationCodecError::Invalid);
    }
    parse_record_bytes(bytes, expected_id).map_err(|_| OrganizationCodecError::Invalid)
}

#[allow(dead_code)] // Consumed by private schema-3 organization parity slice (#1244).
pub(crate) fn encode_normalized_v2_record_bytes(
    record: &OrganizationRecord,
) -> std::result::Result<Vec<u8>, OrganizationCodecError> {
    if !is_valid_session_id(&record.session_id)
        || record.created_at.is_empty()
        || record.revision == 0
        || record.state == SessionState::Active
    {
        return Err(OrganizationCodecError::Invalid);
    }
    let normalized = RecordV2 {
        version: RECORD_VERSION_V2,
        session_id: record.session_id.clone(),
        created_at: record.created_at.clone(),
        state: record.state,
        favorited: record.favorited,
        archived_at: record.archived_at.clone(),
        restored_at: record.restored_at.clone(),
        managed_worktree: record.managed_worktree.clone(),
        revision: record.revision,
        changed_at: record.changed_at.clone(),
    };
    let bytes = serde_json::to_vec(&normalized).map_err(|_| OrganizationCodecError::Invalid)?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(OrganizationCodecError::TooLarge);
    }
    Ok(bytes)
}

fn parse_record_bytes(bytes: &[u8], expected_id: &str) -> io::Result<OrganizationRecord> {
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid session state record")
        })?;

    let record = match version {
        1 => {
            let v1: RecordV1 = serde_json::from_value(value)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if v1.version != RECORD_VERSION_V1
                || v1.session_id != expected_id
                || v1.revision == 0
                || v1.state == SessionState::Active
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid session state record",
                ));
            }
            // Upgrade contract (ADR 0124): pre-existing v1 archived records were
            // archived under the "exempt from retention forever" contract. Auto-promote
            // them on read to favorited: true with archivedAt = changedAt.
            let promoted_archive = v1.state == SessionState::Archived;
            OrganizationRecord {
                version: RECORD_VERSION_V1,
                session_id: v1.session_id,
                created_at: v1.created_at,
                state: v1.state,
                favorited: promoted_archive,
                archived_at: promoted_archive.then(|| v1.changed_at.clone()),
                restored_at: None,
                managed_worktree: None,
                revision: v1.revision,
                changed_at: v1.changed_at,
            }
        }
        2 => {
            let v2: RecordV2 = serde_json::from_value(value)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if v2.version != RECORD_VERSION_V2
                || v2.session_id != expected_id
                || v2.revision == 0
                || v2.state == SessionState::Active
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid session state record",
                ));
            }
            OrganizationRecord {
                version: RECORD_VERSION_V2,
                session_id: v2.session_id,
                created_at: v2.created_at,
                state: v2.state,
                favorited: v2.favorited,
                archived_at: v2.archived_at,
                restored_at: v2.restored_at,
                managed_worktree: v2.managed_worktree,
                revision: v2.revision,
                changed_at: v2.changed_at,
            }
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Unsupported session state version",
            ));
        }
    };

    Ok(record)
}

pub(crate) struct Reservation {
    store: Arc<OrganizationStore>,
    id: String,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.store.pending.lock().unwrap().remove(&self.id);
    }
}

#[cfg(test)]
thread_local! {
    static ORG_FILE_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(all(test, unix))]
thread_local! {
    static PREPARED_ORGANIZATION_REUSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
#[cfg(all(test, unix))]
pub(crate) fn take_prepared_organization_reuses() -> usize {
    PREPARED_ORGANIZATION_REUSES.with(|count| count.replace(0))
}
#[cfg(all(test, unix))]
pub(crate) fn take_organization_file_opens() -> usize {
    ORG_FILE_OPENS.with(|count| count.replace(0))
}

#[cfg(test)]
thread_local! {
    static ACTION_TOKEN_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn install_action_token_hook(hook: impl FnOnce() + 'static) {
    ACTION_TOKEN_HOOK.with(|slot| {
        assert!(slot.replace(Some(Box::new(hook))).is_none());
    });
}

#[cfg(test)]
pub(crate) fn take_action_token_hook() -> Option<Box<dyn FnOnce()>> {
    ACTION_TOKEN_HOOK.with(|slot| slot.replace(None))
}

impl OrganizationStore {
    #[cfg(test)]
    pub(crate) fn reset_projection_cache_for_test(&self) {
        *self.cache.lock().unwrap() = Default::default();
    }
    #[cfg(test)]
    pub(crate) fn new(root: &Path) -> Self {
        Self::with_storage(root, SessionStorage::LegacyJson)
    }
    pub(crate) fn with_storage(root: &Path, storage: SessionStorage) -> Self {
        Self {
            root_dir: root.to_path_buf(),
            records: JsonRecordDir::organization(root, storage),
            // Workspace metadata lives under workspaces/<workspace hash>.
            // A linked checkout opened separately must see the same claim.
            claim_dir: match root.file_name().and_then(|s| s.to_str()) {
                Some(name) if name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()) => {
                    root.parent().unwrap_or(root).to_path_buf()
                }
                _ => root.to_path_buf(),
            },
            instance_id: uuid::Uuid::new_v4().to_string(),
            pending: Mutex::new(HashSet::new()),
            cache: Mutex::new(OrganizationCache::default()),
        }
    }
    pub(crate) fn snapshot_directory(&self) -> OrganizationDirectorySnapshot {
        let Ok(directory) = self.records.path() else {
            // Unknown, not empty: per-record reads then report the refusal.
            return OrganizationDirectorySnapshot { existing: None };
        };
        match fs::read_dir(directory) {
            Ok(entries) => {
                let mut existing = HashSet::new();
                for entry in entries {
                    let Ok(entry) = entry else {
                        // Fail safe on directory read errors: fall back to per-file opens.
                        return OrganizationDirectorySnapshot { existing: None };
                    };
                    if let Some(name) = entry.file_name().to_str() {
                        // Case-fold ASCII stems and `.json` suffix so macOS/Windows
                        // case-insensitive filesystems never skip a case-variant file.
                        // Check the suffix on bytes first so non-ASCII filenames never
                        // slice `&str` off a UTF-8 character boundary.
                        let bytes = name.as_bytes();
                        if bytes.len() > 5
                            && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b".json")
                        {
                            existing.insert(name[..bytes.len() - 5].to_ascii_lowercase());
                        }
                    }
                }
                self.cache
                    .lock()
                    .unwrap()
                    .records
                    .retain(|id, _| existing.contains(&id.to_ascii_lowercase()));
                OrganizationDirectorySnapshot {
                    existing: Some(existing),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.cache.lock().unwrap().records.clear();
                OrganizationDirectorySnapshot {
                    existing: Some(HashSet::new()),
                }
            }
            Err(_) => OrganizationDirectorySnapshot { existing: None },
        }
    }
    fn path(&self, id: &str) -> io::Result<PathBuf> {
        if !is_valid_session_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid session identity",
            ));
        }
        Ok(self.records.path()?.join(format!("{id}.json")))
    }
    pub(crate) fn read(
        &self,
        id: &str,
        created_at: &str,
    ) -> io::Result<Option<OrganizationRecord>> {
        self.read_cached(id, created_at, None, None)
    }
    fn read_cached(
        &self,
        id: &str,
        created_at: &str,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
    ) -> io::Result<Option<OrganizationRecord>> {
        self.read_cached_at(id, created_at, snapshot, preparation, SystemTime::now())
    }
    fn read_cached_at(
        &self,
        id: &str,
        created_at: &str,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
    ) -> io::Result<Option<OrganizationRecord>> {
        self.records.path()?;
        if snapshot_omits_id(snapshot, id) && is_valid_session_id(id) {
            return Ok(None);
        }
        let path = self.path(id)?;
        let before = fs::symlink_metadata(&path);
        match &before {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.cache.lock().unwrap().records.remove(id);
                return Ok(None);
            }
            Ok(before_meta) if SessionFileStamp::is_cache_eligible(before_meta, now) => {
                let stamp = SessionFileStamp::from_metadata(before_meta);
                let cached = self
                    .cache
                    .lock()
                    .unwrap()
                    .records
                    .get(id)
                    .filter(|entry| entry.stamp == stamp)
                    .map(|entry| entry.record.clone());
                if let Some(record) = cached {
                    // An orphan from a deleted session must never attach to a reused ID.
                    return Ok((record.created_at == created_at).then_some(record));
                }
            }
            _ => {}
        }
        self.read_uncached_after_stat(id, created_at, &path, before, preparation, now)
    }
    fn read_uncached_after_stat(
        &self,
        id: &str,
        created_at: &str,
        path: &Path,
        before: io::Result<fs::Metadata>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
    ) -> io::Result<Option<OrganizationRecord>> {
        #[cfg(test)]
        ORG_FILE_OPENS.with(|count| count.set(count.get() + 1));
        let file = match crate::durable_file::open_metadata_file(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.cache.lock().unwrap().records.remove(id);
                return Ok(None);
            }
            Err(e) => {
                self.cache.lock().unwrap().records.remove(id);
                return Err(e);
            }
        };
        // Consult preparation only after a cache miss and successful current
        // open. The bounded authoritative read still precedes exact reuse.
        let candidate = preparation.and_then(|prepared| prepared.take(self, id));
        let record = match decode_record_from_reader(file, id, candidate) {
            Ok(record) => record,
            Err(e) => {
                self.cache.lock().unwrap().records.remove(id);
                return Err(e);
            }
        };
        let after = fs::symlink_metadata(path);
        if let (Ok(before_meta), Ok(after_meta)) = (&before, &after) {
            if SessionFileStamp::is_cache_eligible(before_meta, now)
                && SessionFileStamp::is_cache_eligible(after_meta, now)
            {
                let before_stamp = SessionFileStamp::from_metadata(before_meta);
                if before_stamp == SessionFileStamp::from_metadata(after_meta) {
                    self.cache.lock().unwrap().records.insert(
                        id.to_owned(),
                        CachedOrganizationRecord {
                            stamp: before_stamp,
                            record: record.clone(),
                        },
                    );
                } else {
                    self.cache.lock().unwrap().records.remove(id);
                }
            } else {
                self.cache.lock().unwrap().records.remove(id);
            }
        } else {
            self.cache.lock().unwrap().records.remove(id);
        }
        // An orphan from a deleted session must never attach to a reused ID.
        Ok((record.created_at == created_at).then_some(record))
    }
    pub(crate) fn read_details(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
    ) -> io::Result<OrganizationStateDetails> {
        self.read_details_cached(id, created_at, closed, runtime_active, None, None)
    }
    fn read_details_cached(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
    ) -> io::Result<OrganizationStateDetails> {
        self.read_details_cached_at(
            id,
            created_at,
            closed,
            runtime_active,
            snapshot,
            preparation,
            SystemTime::now(),
        )
    }
    fn read_details_cached_at(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
    ) -> io::Result<OrganizationStateDetails> {
        let record = self.read_cached_at(id, created_at, snapshot, preparation, now)?;
        Ok(details_from_record_ref(
            record.as_ref(),
            closed,
            runtime_active,
        ))
    }
    pub(crate) fn state(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
    ) -> io::Result<(SessionState, u64)> {
        let details = self.read_details(id, created_at, closed, runtime_active)?;
        Ok((details.state, details.revision))
    }
    pub(crate) fn write(&self, id: &str, created_at: &str, state: SessionState) -> io::Result<()> {
        let now = crate::workspace_runtime::iso_now();
        self.write_at(id, created_at, state, &now)
    }
    pub(crate) fn write_at(
        &self,
        id: &str,
        created_at: &str,
        state: SessionState,
        now: &str,
    ) -> io::Result<()> {
        self.write_with_managed_worktree_at(id, created_at, state, now, None)
    }

    pub(crate) fn write_with_managed_worktree_at(
        &self,
        id: &str,
        created_at: &str,
        state: SessionState,
        now: &str,
        cleanup: Option<(ManagedWorktreeCleanupStatus, Option<String>)>,
    ) -> io::Result<()> {
        if state == SessionState::Active {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Active is runtime-derived",
            ));
        }
        let existing = self.read(id, created_at)?;
        let revision = existing
            .as_ref()
            .map_or(0, |r| r.revision)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Session state revision exhausted"))?;
        let favorited = existing.as_ref().is_some_and(|r| r.favorited);
        let mut managed_worktree = existing.and_then(|r| r.managed_worktree);
        if let (Some(wt), Some((cleanup_status, cleanup_note))) =
            (managed_worktree.as_mut(), cleanup)
        {
            wt.cleanup_status = cleanup_status;
            wt.cleanup_note = cleanup_note;
        }
        let (archived_at, restored_at) = match state {
            SessionState::Archived => (Some(now.to_owned()), None),
            SessionState::Closed => (None, Some(now.to_owned())),
            SessionState::Active => unreachable!("checked above"),
        };
        let record = RecordV2 {
            version: RECORD_VERSION_V2,
            session_id: id.into(),
            created_at: created_at.into(),
            state,
            favorited,
            archived_at,
            restored_at,
            managed_worktree,
            revision,
            changed_at: now.into(),
        };
        self.publish_v2_record(id, &record)
    }

    pub(crate) fn set_managed_worktree(
        &self,
        id: &str,
        created_at: &str,
        worktree: ManagedWorktreeRecord,
    ) -> io::Result<()> {
        let now = crate::workspace_runtime::iso_now();
        let existing = self.read(id, created_at)?;
        let revision = existing
            .as_ref()
            .map_or(0, |r| r.revision)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Session state revision exhausted"))?;
        let stored_state = existing.as_ref().map_or(SessionState::Closed, |r| r.state);
        let favorited = existing.as_ref().is_some_and(|r| r.favorited);
        let archived_at = existing.as_ref().and_then(|r| r.archived_at.clone());
        let restored_at = existing.as_ref().and_then(|r| r.restored_at.clone());
        let record = RecordV2 {
            version: RECORD_VERSION_V2,
            session_id: id.into(),
            created_at: created_at.into(),
            state: stored_state,
            favorited,
            archived_at,
            restored_at,
            managed_worktree: Some(worktree),
            revision,
            changed_at: now,
        };
        self.publish_v2_record(id, &record)
    }

    pub(crate) fn update_managed_worktree_cleanup(
        &self,
        id: &str,
        created_at: &str,
        cleanup_status: ManagedWorktreeCleanupStatus,
        cleanup_note: Option<String>,
    ) -> io::Result<()> {
        let now = crate::workspace_runtime::iso_now();
        let existing = self.read(id, created_at)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Managed worktree record does not exist",
            )
        })?;
        let Some(mut wt) = existing.managed_worktree else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "Session has no managed worktree",
            ));
        };
        wt.cleanup_status = cleanup_status;
        wt.cleanup_note = cleanup_note;
        let revision = existing
            .revision
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Session state revision exhausted"))?;
        let record = RecordV2 {
            version: RECORD_VERSION_V2,
            session_id: id.into(),
            created_at: created_at.into(),
            state: existing.state,
            favorited: existing.favorited,
            archived_at: existing.archived_at,
            restored_at: existing.restored_at,
            managed_worktree: Some(wt),
            revision,
            changed_at: now,
        };
        self.publish_v2_record(id, &record)
    }

    pub(crate) fn has_active_managed_worktree(
        &self,
        id: &str,
        created_at: &str,
    ) -> io::Result<bool> {
        Ok(self.read(id, created_at)?.is_some_and(|record| {
            record
                .managed_worktree
                .is_some_and(|wt| wt.cleanup_status.protects_from_deletion())
        }))
    }

    pub(crate) fn removed_managed_worktree(
        &self,
        id: &str,
        created_at: &str,
    ) -> io::Result<Option<ManagedWorktreeRecord>> {
        Ok(self
            .read(id, created_at)?
            .and_then(|record| record.managed_worktree)
            .filter(|wt| wt.cleanup_status == ManagedWorktreeCleanupStatus::Removed))
    }
    pub(crate) fn set_favorited(
        &self,
        id: &str,
        created_at: &str,
        favorited: bool,
    ) -> io::Result<()> {
        let now = crate::workspace_runtime::iso_now();
        self.set_favorited_at(id, created_at, favorited, &now)
    }
    pub(crate) fn set_favorited_at(
        &self,
        id: &str,
        created_at: &str,
        favorited: bool,
        now: &str,
    ) -> io::Result<()> {
        let existing = self.read(id, created_at)?;
        let revision = existing
            .as_ref()
            .map_or(0, |r| r.revision)
            .checked_add(1)
            .ok_or_else(|| io::Error::other("Session state revision exhausted"))?;
        let stored_state = existing.as_ref().map_or(SessionState::Closed, |r| r.state);
        let archived_at = match stored_state {
            SessionState::Archived => {
                if !favorited {
                    // Unfavoriting an already-Archived session grants a fresh full
                    // archived-deletion grace window (ADR 0124).
                    Some(now.to_owned())
                } else {
                    existing
                        .as_ref()
                        .and_then(|r| r.archived_at.clone())
                        .or_else(|| Some(now.to_owned()))
                }
            }
            SessionState::Closed | SessionState::Active => None,
        };
        let restored_at = existing.as_ref().and_then(|r| r.restored_at.clone());
        let managed_worktree = existing.and_then(|r| r.managed_worktree);
        let record = RecordV2 {
            version: RECORD_VERSION_V2,
            session_id: id.into(),
            created_at: created_at.into(),
            state: stored_state,
            favorited,
            archived_at,
            restored_at,
            managed_worktree,
            revision,
            changed_at: now.into(),
        };
        self.publish_v2_record(id, &record)
    }
    fn publish_v2_record(&self, id: &str, record: &RecordV2) -> io::Result<()> {
        let bytes = serde_json::to_vec(record)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(io::Error::other("Session identity exceeds limit"));
        }
        let target = self.path(id)?;
        let result = publish_record(self.records.path()?, &target, &bytes, sync_directory);
        self.cache.lock().unwrap().invalidate(id);
        result?;
        if let Some(wt) = &record.managed_worktree {
            if wt.cleanup_status == ManagedWorktreeCleanupStatus::Removed {
                let root = crate::session_location::normalize_windows_path(&wt.root);
                self.release_root(&root, id)?;
            }
        }
        Ok(())
    }

    pub(crate) fn remove(&self, id: &str) -> io::Result<()> {
        let target = self.path(id)?;
        let result = match fs::remove_file(target) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        self.cache.lock().unwrap().invalidate(id);
        result
    }
    fn transfer_marker(&self, id: &str) -> io::Result<PathBuf> {
        Ok(self.path(id)?.with_extension("handover"))
    }

    pub(crate) fn transfer_blocked(&self, id: &str) -> bool {
        if !is_valid_session_id(id) || self.records.path().is_err() {
            return false;
        }
        self.transfer_marker(id)
            .and_then(|path| path.try_exists())
            .unwrap_or(true)
    }

    // Cleanup can be off-lock under another session's reservation. A bound
    // session must never take a directory managed by that other record.
    pub(crate) fn another_manager(&self, root: &Path, id: &str) -> io::Result<bool> {
        let entries = match fs::read_dir(self.records.path()?) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                return Ok(true);
            };
            let Some(other) = name.strip_suffix(".json") else {
                continue;
            };
            if other == id {
                continue;
            }
            if !entry.file_type()?.is_file() || !is_valid_session_id(other) {
                return Ok(true);
            }
            let Some(record) = read_record_file(&path, other)?.managed_worktree else {
                continue;
            };
            if record.cleanup_status.protects_from_deletion() {
                let other_root = Path::new(&record.root);
                if other_root == root || other_root.canonicalize().ok().as_deref() == Some(root) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    // An existing sidecar may have writers invisible to us. Keep its
    // workspace lease until both session fences are durable.
    fn transfer_leases(
        &self,
        root: &Path,
    ) -> io::Result<Vec<crate::workspace_runtime::WorkspaceLease>> {
        use crate::workspace_runtime::{read_origin_file, workspace_hash, WorkspaceLease};

        let target = self.claim_dir.join(workspace_hash(root));
        if target.try_exists()? && !target.symlink_metadata()?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut leases = vec![WorkspaceLease::acquire(&target)?];
        let common_dir = |path: &Path| {
            let repo = git2::Repository::discover(path).ok()?;
            crate::session_location::canonical_git_path(repo.commondir()).ok()
        };
        let common = common_dir(root);
        let busy = || io::Error::from(io::ErrorKind::WouldBlock);
        for entry in fs::read_dir(&self.claim_dir)? {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.len() != 16 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            if !entry.file_type()?.is_dir() {
                return Err(busy());
            }
            if path == self.root_dir {
                continue;
            }
            if path != target {
                // A sibling checkout may host a session bound to this root.
                // Missing origins cannot prove a live workspace is unrelated.
                if let Some(origin) = read_origin_file(&path) {
                    let other = &origin.canonical_path;
                    if workspace_hash(other) == name
                        && crate::session_location::canonical_git_path(other)
                            .is_ok_and(|dir| !dir.starts_with(root))
                        && common_dir(other).is_some_and(|dir| Some(&dir) != common.as_ref())
                    {
                        continue;
                    }
                }
                leases.push(WorkspaceLease::acquire(&path)?);
            }
            if crate::session_store::has_cutover_evidence(&path)? {
                if crate::session_store::inspect_sqlite_workspace_worktree_conflict(
                    &path, None, root,
                )? {
                    return Err(busy());
                }
                continue;
            }
            let other = Self::with_storage(&path, SessionStorage::LegacyJson);
            let records = other.records.path()?;
            if !records.try_exists()? {
                continue;
            }
            if !records.symlink_metadata()?.is_dir() || other.another_manager(root, "")? {
                return Err(busy());
            }
        }
        Ok(leases)
    }

    fn root_claim(&self, root: &str) -> io::Result<PathBuf> {
        let digest = Sha256::digest(root.as_bytes());
        Ok(self.claim_dir.join(format!("root-{digest:x}.owner")))
    }

    // The workspace lock serializes cleanup and admission. Never release
    // another owner's claim, or the predecessor's permanent session fence.
    pub(crate) fn release_root(&self, root: &str, id: &str) -> io::Result<()> {
        let path = self.root_claim(root)?;
        match fs::read(&path) {
            Ok(owner) if owner == id.as_bytes() => {
                fs::remove_file(path)?;
                sync_directory(&self.claim_dir)
            }
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn permits_directory(&self, cwd: &str, id: &str) -> bool {
        let path = Path::new(cwd);
        let canonical = crate::session_location::canonical_git_path(path);
        canonical
            .as_deref()
            .unwrap_or(path)
            .ancestors()
            .all(|dir| dir.to_str().is_some_and(|root| self.permits_root(root, id)))
    }

    pub(crate) fn permits_root(&self, root: &str, id: &str) -> bool {
        let Ok(path) = self.root_claim(root) else {
            return false;
        };
        match fs::read(path) {
            Ok(owner) => !id.is_empty() && owner == id.as_bytes(),
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        }
    }

    /// Acquires the exclusive cross-workspace root claim and all sibling
    /// workspace leases (inspecting both LegacyJson and SQLite siblings
    /// read-only). Releases the tentative root claim if any check fails.
    #[cfg_attr(not(test), allow(dead_code))] // Consumed by ActivatedSql transfer admission in Slice 3.
    pub(crate) fn acquire_transfer_root_and_leases(
        &self,
        to: &str,
        root: &str,
    ) -> io::Result<Vec<crate::workspace_runtime::WorkspaceLease>> {
        self.acquire_transfer_root_with_leases(to, root, || self.transfer_leases(Path::new(root)))
    }

    fn acquire_transfer_root_with_leases(
        &self,
        to: &str,
        root: &str,
        acquire: impl FnOnce() -> io::Result<Vec<crate::workspace_runtime::WorkspaceLease>>,
    ) -> io::Result<Vec<crate::workspace_runtime::WorkspaceLease>> {
        if !is_valid_session_id(to) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid session identity",
            ));
        }
        fs::create_dir_all(&self.claim_dir)?;
        // Reserve first: a new workspace hash can appear during enumeration.
        // Its first admission must already see the claim. Existing writers
        // hold a lease and force rejection before either session is fenced.
        let claim_path = self.root_claim(root)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&claim_path)?;
        let write_result = (|| -> io::Result<()> {
            file.write_all(to.as_bytes())?;
            file.sync_all()?;
            drop(file);
            sync_directory(&self.claim_dir)
        })();
        if let Err(error) = write_result {
            let _ = fs::remove_file(&claim_path);
            let _ = sync_directory(&self.claim_dir);
            return Err(error);
        }
        match acquire() {
            Ok(leases) => Ok(leases),
            Err(error) => {
                if let Err(cleanup_error) = self.release_root(root, to) {
                    tracing::warn!(
                        ?cleanup_error,
                        "failed to release tentative worktree transfer root claim"
                    );
                }
                Err(error)
            }
        }
    }

    // All callers hold the workspace lock. Exclusive creation is the durable
    // boundary even when two independent processes attempt the same transfer.
    pub(crate) fn reserve_transfer(&self, from: &str, to: &str, root: &str) -> io::Result<()> {
        self.reserve_with_leases(from, to, root, || self.transfer_leases(Path::new(root)))
    }

    fn reserve_with_leases(
        &self,
        from: &str,
        to: &str,
        root: &str,
        acquire: impl FnOnce() -> io::Result<Vec<crate::workspace_runtime::WorkspaceLease>>,
    ) -> io::Result<()> {
        let dir = self.records.path()?;
        fs::create_dir_all(dir)?;
        if let Some(parent) = dir.parent() {
            sync_directory(parent)?;
        }
        let claim = |path: PathBuf| -> io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            file.write_all(to.as_bytes())?;
            file.sync_all()?;
            sync_directory(dir)
        };
        let _leases = self.acquire_transfer_root_with_leases(to, root, acquire)?;
        claim(self.transfer_marker(from)?)?;
        claim(self.transfer_marker(to)?)
    }

    pub(crate) fn finish_transfer(&self, id: &str) -> io::Result<()> {
        let marker = self.transfer_marker(id)?;
        if fs::read(&marker)? != id.as_bytes() {
            return Err(io::Error::other("Worktree owner mismatch"));
        }
        fs::remove_file(marker)?;
        sync_directory(self.records.path()?)
    }

    pub(crate) fn pending(&self, id: &str) -> bool {
        self.transfer_blocked(id) || self.pending.lock().unwrap().contains(id)
    }
    pub(crate) fn reserve(self: &Arc<Self>, id: &str) -> Option<Reservation> {
        if self.transfer_blocked(id) {
            return None;
        }
        self.pending
            .lock()
            .unwrap()
            .insert(id.into())
            .then(|| Reservation {
                store: self.clone(),
                id: id.into(),
            })
    }
    fn cached_action_token(
        &self,
        id: &str,
        created_at: &str,
        revision: u64,
        state: SessionState,
        runtime_key: &str,
        cleanup_status: Option<ManagedWorktreeCleanupStatus>,
    ) -> Option<String> {
        let cache = self.cache.lock().unwrap();
        lookup_cached_token(
            &cache,
            id,
            created_at,
            revision,
            state,
            runtime_key,
            cleanup_status,
        )
    }

    fn action_token(
        &self,
        id: &str,
        created_at: &str,
        revision: u64,
        state: SessionState,
        runtime_key: &str,
        cleanup_status: Option<ManagedWorktreeCleanupStatus>,
    ) -> String {
        #[cfg(test)]
        if let Some(hook) = take_action_token_hook() {
            hook();
        }
        if let Some(token) =
            self.cached_action_token(id, created_at, revision, state, runtime_key, cleanup_status)
        {
            return token;
        }
        // Length-delimited JSON avoids ambiguous concatenations. This is
        // a stale-action precondition, never a credential.
        let payload = serde_json::to_vec(&(
            &self.instance_id,
            id,
            created_at,
            revision,
            state,
            runtime_key,
            cleanup_status,
        ))
        .unwrap();
        let token = hex::encode(Sha256::digest(payload));
        let mut cache = self.cache.lock().unwrap();
        if cache.tokens.len() >= MAX_CACHED_ACTION_TOKENS && !cache.tokens.contains_key(id) {
            cache.tokens.clear();
        }
        cache.tokens.insert(
            id.to_owned(),
            CachedActionToken {
                created_at: created_at.to_owned(),
                revision,
                state,
                runtime_key: runtime_key.to_owned(),
                cleanup_status,
                token: token.clone(),
            },
        );
        token
    }
    pub(crate) fn project(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        runtime_key: &str,
    ) -> OrganizationProjection {
        self.project_with_snapshot(
            id,
            created_at,
            closed,
            runtime_active,
            runtime_key,
            None,
            None,
        )
    }
    /// The projection of organization data read from SQLite. A token that is not
    /// cached is left for the caller to settle outside shared guards.
    pub(crate) fn project_saved(
        self: &Arc<Self>,
        id: &str,
        created_at: &str,
        runtime_key: Cow<'static, str>,
        saved: Option<&crate::session_store::EffectiveOrganizationView>,
    ) -> (OrganizationProjection, Option<DeferredActionToken>) {
        let Some(saved) = saved else {
            return (unavailable_organization_projection(), None);
        };
        let state = saved.effective_state;
        let revision = saved.revision;
        let managed_worktree = saved.managed_worktree_projection.clone();
        let cleanup_status = managed_worktree.as_ref().map(|wt| wt.cleanup_status);
        let session_action_token = self.cached_action_token(
            id,
            created_at,
            revision,
            state,
            &runtime_key,
            cleanup_status,
        );
        let deferred = session_action_token.is_none().then(|| DeferredActionToken {
            store: self.clone(),
            id: id.to_owned(),
            created_at: created_at.to_owned(),
            revision,
            state,
            runtime_key,
            cleanup_status,
        });
        let projection = OrganizationProjection {
            session_state: Some(state),
            session_action_token,
            session_state_error: None,
            favorited: saved.favorited,
            archived_at: saved.effective_archived_at.clone(),
            managed_worktree,
        };
        (projection, deferred)
    }

    pub(crate) fn project_with_snapshot(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        runtime_key: &str,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
    ) -> OrganizationProjection {
        self.project_with_snapshot_at(
            id,
            created_at,
            closed,
            runtime_active,
            runtime_key,
            snapshot,
            preparation,
            SystemTime::now(),
        )
    }

    pub(crate) fn project_with_snapshot_at(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        runtime_key: &str,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
    ) -> OrganizationProjection {
        self.project_with_snapshot_using(
            id,
            created_at,
            closed,
            runtime_active,
            snapshot,
            preparation,
            now,
            |revision, state, cleanup_status| {
                Some(self.action_token(
                    id,
                    created_at,
                    revision,
                    state,
                    runtime_key,
                    cleanup_status,
                ))
            },
        )
    }

    /// Only list/stream projection uses this path. Current authority is read
    /// under the existing fence; a successful exact cache hit needs no receipt.
    pub(crate) fn project_with_deferred_token(
        self: &Arc<Self>,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        runtime_key: &str,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
    ) -> (OrganizationProjection, Option<DeferredActionToken>) {
        self.project_with_deferred_token_at(
            id,
            created_at,
            closed,
            runtime_active,
            Cow::Owned(runtime_key.to_owned()),
            snapshot,
            preparation,
            SystemTime::now(),
        )
    }

    /// Batch-friendly deferred projection reusing a single batch `now`,
    /// avoiding path allocation when `snapshot` omits `id`, and checking both
    /// record and token caches under one `self.cache` lock on cache hits.
    pub(crate) fn project_with_deferred_token_at(
        self: &Arc<Self>,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        runtime_key: Cow<'static, str>,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
    ) -> (OrganizationProjection, Option<DeferredActionToken>) {
        if !is_valid_session_id(id) || self.records.path().is_err() {
            return (unavailable_organization_projection(), None);
        }
        if snapshot_omits_id(snapshot, id) {
            let details = details_from_record_ref(None, closed, runtime_active);
            let cached_token = {
                let cache = self.cache.lock().unwrap();
                lookup_cached_token(&cache, id, created_at, 0, details.state, &runtime_key, None)
            };
            return finish_deferred_projection(
                self,
                id,
                created_at,
                runtime_key,
                details,
                cached_token,
            );
        }
        let Ok(path) = self.path(id) else {
            return (unavailable_organization_projection(), None);
        };
        let before = fs::symlink_metadata(&path);
        match &before {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let details = details_from_record_ref(None, closed, runtime_active);
                let cached_token = {
                    let mut cache = self.cache.lock().unwrap();
                    cache.records.remove(id);
                    lookup_cached_token(
                        &cache,
                        id,
                        created_at,
                        0,
                        details.state,
                        &runtime_key,
                        None,
                    )
                };
                return finish_deferred_projection(
                    self,
                    id,
                    created_at,
                    runtime_key,
                    details,
                    cached_token,
                );
            }
            Ok(before_meta) if SessionFileStamp::is_cache_eligible(before_meta, now) => {
                let stamp = SessionFileStamp::from_metadata(before_meta);
                let hit = {
                    let cache = self.cache.lock().unwrap();
                    cache
                        .records
                        .get(id)
                        .filter(|entry| entry.stamp == stamp)
                        .map(|entry| {
                            let matched =
                                (entry.record.created_at == created_at).then_some(&entry.record);
                            let details = details_from_record_ref(matched, closed, runtime_active);
                            let cleanup_status = details
                                .managed_worktree
                                .as_ref()
                                .map(|wt| wt.cleanup_status);
                            let cached_token = lookup_cached_token(
                                &cache,
                                id,
                                created_at,
                                details.revision,
                                details.state,
                                &runtime_key,
                                cleanup_status,
                            );
                            (details, cached_token)
                        })
                };
                if let Some((details, cached_token)) = hit {
                    return finish_deferred_projection(
                        self,
                        id,
                        created_at,
                        runtime_key,
                        details,
                        cached_token,
                    );
                }
            }
            _ => {}
        }
        match self.read_uncached_after_stat(id, created_at, &path, before, preparation, now) {
            Ok(record) => {
                let details = details_from_record_ref(record.as_ref(), closed, runtime_active);
                let cleanup_status = details
                    .managed_worktree
                    .as_ref()
                    .map(|wt| wt.cleanup_status);
                let cached_token = self.cached_action_token(
                    id,
                    created_at,
                    details.revision,
                    details.state,
                    &runtime_key,
                    cleanup_status,
                );
                finish_deferred_projection(self, id, created_at, runtime_key, details, cached_token)
            }
            Err(_) => (unavailable_organization_projection(), None),
        }
    }

    fn project_with_snapshot_using(
        &self,
        id: &str,
        created_at: &str,
        closed: bool,
        runtime_active: bool,
        snapshot: Option<&OrganizationDirectorySnapshot>,
        preparation: Option<&mut PreparedOrganization>,
        now: SystemTime,
        token: impl FnOnce(u64, SessionState, Option<ManagedWorktreeCleanupStatus>) -> Option<String>,
    ) -> OrganizationProjection {
        match self.read_details_cached_at(
            id,
            created_at,
            closed,
            runtime_active,
            snapshot,
            preparation,
            now,
        ) {
            Ok(details) => {
                let cleanup_status = details
                    .managed_worktree
                    .as_ref()
                    .map(|wt| wt.cleanup_status);
                let token = token(details.revision, details.state, cleanup_status);
                OrganizationProjection {
                    session_state: Some(details.state),
                    session_action_token: token,
                    session_state_error: None,
                    favorited: details.favorited,
                    archived_at: details.archived_at,
                    managed_worktree: details
                        .managed_worktree
                        .map(ManagedWorktreeProjection::from),
                }
            }
            Err(_) => unavailable_organization_projection(),
        }
    }
}

fn lowercase_ascii_cow(id: &str) -> Cow<'_, str> {
    if id.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(id.to_ascii_lowercase())
    } else {
        Cow::Borrowed(id)
    }
}

fn snapshot_omits_id(snapshot: Option<&OrganizationDirectorySnapshot>, id: &str) -> bool {
    snapshot
        .and_then(|snap| snap.existing.as_ref())
        .is_some_and(|existing| {
            existing.is_empty() || !existing.contains(lowercase_ascii_cow(id).as_ref())
        })
}

fn details_from_record_ref(
    record: Option<&OrganizationRecord>,
    closed: bool,
    runtime_active: bool,
) -> OrganizationStateDetails {
    let revision = record.map_or(0, |r| r.revision);
    let stored_state = record.map(|r| r.state);
    let state = if stored_state == Some(SessionState::Archived) && !runtime_active {
        // Producer lifecycle snapshots cannot revoke sidecar organization.
        SessionState::Archived
    } else if runtime_active || !closed {
        SessionState::Active
    } else {
        stored_state.unwrap_or(SessionState::Closed)
    };
    let favorited = record.is_some_and(|r| r.favorited);
    let archived_at = if state == SessionState::Archived {
        record.and_then(|r| r.archived_at.clone())
    } else {
        None
    };
    let restored_at = record.and_then(|r| r.restored_at.clone());
    let managed_worktree = record.and_then(|r| r.managed_worktree.clone());
    OrganizationStateDetails {
        state,
        revision,
        favorited,
        archived_at,
        restored_at,
        managed_worktree,
    }
}

fn lookup_cached_token(
    cache: &OrganizationCache,
    id: &str,
    created_at: &str,
    revision: u64,
    state: SessionState,
    runtime_key: &str,
    cleanup_status: Option<ManagedWorktreeCleanupStatus>,
) -> Option<String> {
    cache
        .tokens
        .get(id)
        .filter(|entry| {
            entry.created_at == created_at
                && entry.revision == revision
                && entry.state == state
                && entry.runtime_key == runtime_key
                && entry.cleanup_status == cleanup_status
        })
        .map(|entry| entry.token.clone())
}

fn unavailable_organization_projection() -> OrganizationProjection {
    OrganizationProjection {
        session_state_error: Some(
            "Session state unavailable; refresh after resolving the storage error".into(),
        ),
        ..Default::default()
    }
}

fn finish_deferred_projection(
    store: &Arc<OrganizationStore>,
    id: &str,
    created_at: &str,
    runtime_key: Cow<'static, str>,
    details: OrganizationStateDetails,
    cached_token: Option<String>,
) -> (OrganizationProjection, Option<DeferredActionToken>) {
    let cleanup_status = details
        .managed_worktree
        .as_ref()
        .map(|wt| wt.cleanup_status);
    let (token, pending) = match cached_token {
        Some(token) => (Some(token), None),
        None => (
            None,
            Some(DeferredActionToken {
                store: store.clone(),
                id: id.to_owned(),
                created_at: created_at.to_owned(),
                revision: details.revision,
                state: details.state,
                runtime_key,
                cleanup_status,
            }),
        ),
    };
    let projection = OrganizationProjection {
        session_state: Some(details.state),
        session_action_token: token,
        session_state_error: None,
        favorited: details.favorited,
        archived_at: details.archived_at,
        managed_worktree: details
            .managed_worktree
            .map(ManagedWorktreeProjection::from),
    };
    (projection, pending)
}

fn publish_record(
    root: &Path,
    target: &Path,
    bytes: &[u8],
    sync: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir_all(root)?;
    // Persist creation of session-state itself before publishing a record.
    if let Some(parent) = root.parent() {
        sync(parent)?;
    }
    let mut staging = tempfile::NamedTempFile::new_in(root)?;
    staging.write_all(bytes)?;
    staging.as_file().sync_all()?;
    // Closing the staged handle also supports native Windows rename rules.
    let staged_path = staging.into_temp_path();
    publish_staged_file(&staged_path, target)?;
    // File sync alone does not persist the renamed directory entry on Unix.
    // Never acknowledge an archive decision before this durability barrier.
    sync(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn prepared_organization_preserves_legacy_promotion_and_current_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.json");
        let bytes = serde_json::to_vec(&RecordV1 {
            version: RECORD_VERSION_V1,
            session_id: "legacy".into(),
            created_at: "2026-11-30T10:00:00Z".into(),
            state: SessionState::Archived,
            revision: 1,
            changed_at: "2026-12-01T00:00:00Z".into(),
        })
        .unwrap();
        fs::write(&path, &bytes).unwrap();
        let candidate = PreparedOrganizationRecord::decode(bytes.clone(), "legacy").unwrap();
        let current = decode_record_from_reader(
            crate::durable_file::open_metadata_file(&path).unwrap(),
            "legacy",
            Some(candidate),
        )
        .unwrap();
        assert_eq!(current, parse_record_bytes(&bytes, "legacy").unwrap());
        assert!(current.favorited && current.state == SessionState::Archived);
        assert_eq!(take_prepared_organization_reuses(), 1);
        for changed in [b"{".to_vec(), vec![b' '; MAX_RECORD_BYTES as usize + 1]] {
            let candidate = PreparedOrganizationRecord::decode(bytes.clone(), "legacy").unwrap();
            fs::write(&path, changed).unwrap();
            assert!(decode_record_from_reader(
                crate::durable_file::open_metadata_file(&path).unwrap(),
                "legacy",
                Some(candidate)
            )
            .is_err());
            assert_eq!(take_prepared_organization_reuses(), 0);
        }
        assert!(PreparedOrganizationRecord::decode(bytes, "other-id").is_err());
    }

    #[test]
    fn publication_cannot_acknowledge_a_failed_directory_sync() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("session-state");
        let target = root.join("one.json");
        let result = publish_record(&root, &target, b"record", |path| {
            if path == root {
                Err(io::Error::other("directory sync failed"))
            } else {
                sync_directory(path)
            }
        });
        assert!(
            result.is_err(),
            "archive success must include directory-entry durability"
        );
        assert_eq!(
            fs::read(target).unwrap(),
            b"record",
            "failure can occur after rename and must still be reported"
        );
    }

    #[test]
    fn archive_survives_restart_and_restore_preserves_identity() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        assert_eq!(
            store.state("old", "created", true, false).unwrap(),
            (SessionState::Closed, 0)
        );
        store
            .write("old", "created", SessionState::Archived)
            .unwrap();
        let reopened = OrganizationStore::new(dir.path());
        assert_eq!(
            reopened.state("old", "created", true, false).unwrap(),
            (SessionState::Archived, 1)
        );
        assert_eq!(
            reopened.state("old", "replacement", true, false).unwrap(),
            (SessionState::Closed, 0)
        );
        reopened
            .write("old", "created", SessionState::Closed)
            .unwrap();
        assert_eq!(
            reopened.state("old", "created", true, false).unwrap(),
            (SessionState::Closed, 2)
        );
    }
    #[test]
    fn malformed_and_oversized_records_disable_mutation_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        fs::create_dir_all(store.records.path().unwrap()).unwrap();
        for bytes in [b"bad".to_vec(), vec![b' '; 4097]] {
            fs::write(store.path("old").unwrap(), &bytes).unwrap();
            let projected = store.project("old", "created", true, false, "none");
            assert_eq!(projected.session_state, None);
            assert_eq!(projected.session_action_token, None);
            assert!(store
                .write("old", "created", SessionState::Archived)
                .is_err());
            assert_eq!(fs::read(store.path("old").unwrap()).unwrap(), bytes);
        }
    }
    #[test]
    fn failed_publication_preserves_record_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        store
            .write("old", "created", SessionState::Archived)
            .unwrap();
        let before = fs::read(store.path("old").unwrap()).unwrap();
        // Reject an invalid next identity before publication; keep the archive intact.
        assert!(store
            .write("old", &"x".repeat(5000), SessionState::Closed)
            .is_err());
        assert_eq!(fs::read(store.path("old").unwrap()).unwrap(), before);
        assert!(store.state("../escape", "created", true, false).is_err());
    }
    #[test]
    fn archive_survives_lifecycle_regression_but_real_runtime_wins() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        store
            .write("old", "created", SessionState::Archived)
            .unwrap();
        assert_eq!(
            store.state("old", "created", false, false).unwrap().0,
            SessionState::Archived
        );
        assert_eq!(
            store.state("old", "created", false, true).unwrap().0,
            SessionState::Active
        );
        store.write("old", "created", SessionState::Closed).unwrap();
        assert_eq!(store.state("old", "created", false, false).unwrap().0, SessionState::Active,
            "a stored Closed choice can predate a resumed run and cannot prove current finalization");
    }

    #[test]
    fn reservations_release_on_cancellation_and_tokens_bind_store_runtime_revision() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(OrganizationStore::new(dir.path()));
        let first = store
            .project("old", "created", true, false, "generation1")
            .session_action_token;
        assert_ne!(
            first,
            store
                .project("old", "created", true, false, "generation2")
                .session_action_token
        );
        let reservation = store.reserve("old").unwrap();
        assert!(store.reserve("old").is_none());
        drop(reservation);
        assert!(!store.pending("old"));
        store
            .write("old", "created", SessionState::Archived)
            .unwrap();
        assert_ne!(
            first,
            store
                .project("old", "created", true, false, "generation1")
                .session_action_token
        );
        assert_ne!(
            first,
            OrganizationStore::new(dir.path())
                .project("old", "created", true, false, "generation1")
                .session_action_token
        );
    }

    #[test]
    fn v1_archived_records_auto_promote_to_favorited_with_archived_at_and_v1_closed_stays_unfavorited(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        fs::create_dir_all(store.records.path().unwrap()).unwrap();
        fs::write(
            store.path("v1-archived").unwrap(),
            r#"{"version":1,"sessionId":"v1-archived","createdAt":"2025-01-01T00:00:00Z","state":"archived","revision":2,"changedAt":"2025-02-03T04:05:06Z"}"#,
        )
        .unwrap();
        fs::write(
            store.path("v1-closed").unwrap(),
            r#"{"version":1,"sessionId":"v1-closed","createdAt":"2025-01-01T00:00:00Z","state":"closed","revision":1,"changedAt":"2025-02-03T04:05:06Z"}"#,
        )
        .unwrap();

        let archived = store
            .read_details("v1-archived", "2025-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(archived.state, SessionState::Archived);
        assert_eq!(archived.revision, 2);
        assert!(archived.favorited);
        assert_eq!(
            archived.archived_at.as_deref(),
            Some("2025-02-03T04:05:06Z")
        );
        assert_eq!(archived.restored_at, None);
        assert_eq!(archived.managed_worktree, None);

        let projected = store.project(
            "v1-archived",
            "2025-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert!(projected.favorited);
        assert_eq!(
            projected.archived_at.as_deref(),
            Some("2025-02-03T04:05:06Z")
        );

        let closed = store
            .read_details("v1-closed", "2025-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(closed.state, SessionState::Closed);
        assert!(!closed.favorited);
        assert_eq!(closed.archived_at, None);
    }

    #[test]
    fn v2_writes_persist_favorited_across_archive_restore_and_reset_clocks() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());

        // Favorite while active/closed, then archive, then restore, then unfavorite while archived.
        store
            .set_favorited_at("s1", "2026-01-01T00:00:00Z", true, "2026-01-02T00:00:00Z")
            .unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path("s1").unwrap()).unwrap()).unwrap();
        assert_eq!(raw["version"], 2);
        assert_eq!(raw["favorited"], true);
        assert!(raw["managedWorktree"].is_null());

        store
            .write_at(
                "s1",
                "2026-01-01T00:00:00Z",
                SessionState::Archived,
                "2026-01-05T00:00:00Z",
            )
            .unwrap();
        let archived = store
            .read_details("s1", "2026-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(archived.state, SessionState::Archived);
        assert!(archived.favorited);
        assert_eq!(
            archived.archived_at.as_deref(),
            Some("2026-01-05T00:00:00Z")
        );
        assert_eq!(archived.restored_at, None);

        // Restore clears archivedAt, stamps restoredAt, and preserves favorited.
        store
            .write_at(
                "s1",
                "2026-01-01T00:00:00Z",
                SessionState::Closed,
                "2026-01-06T00:00:00Z",
            )
            .unwrap();
        let restored = store
            .read_details("s1", "2026-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(restored.state, SessionState::Closed);
        assert!(restored.favorited);
        assert_eq!(restored.archived_at, None);
        assert_eq!(
            restored.restored_at.as_deref(),
            Some("2026-01-06T00:00:00Z")
        );

        // Re-archive, then unfavorite -> resets archivedAt = now for fresh deletion window.
        store
            .write_at(
                "s1",
                "2026-01-01T00:00:00Z",
                SessionState::Archived,
                "2026-01-07T00:00:00Z",
            )
            .unwrap();
        store
            .set_favorited_at("s1", "2026-01-01T00:00:00Z", false, "2026-02-20T12:00:00Z")
            .unwrap();
        let unfavorited = store
            .read_details("s1", "2026-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(unfavorited.state, SessionState::Archived);
        assert!(!unfavorited.favorited);
        assert_eq!(
            unfavorited.archived_at.as_deref(),
            Some("2026-02-20T12:00:00Z")
        );
    }

    #[test]
    fn deferred_action_token_exact_managed_cleanup_tuple() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(OrganizationStore::new(dir.path()));
        let id = "managed";
        let created_at = "2026-12-11T00:00:00Z";
        let key = "remembered";
        for cleanup_status in [
            ManagedWorktreeCleanupStatus::Active,
            ManagedWorktreeCleanupStatus::RetainedDirty,
            ManagedWorktreeCleanupStatus::RemovalFailed,
            ManagedWorktreeCleanupStatus::Removed,
        ] {
            store
                .set_managed_worktree(
                    id,
                    created_at,
                    ManagedWorktreeRecord {
                        root: dir.path().join("synthetic-worktree").display().to_string(),
                        common_dir: dir.path().join("synthetic-git").display().to_string(),
                        branch: "synthetic".into(),
                        base_ref: "main".into(),
                        cleanup_status,
                        cleanup_note: None,
                        hook_note: None,
                        managed_hook_files: vec![],
                    },
                )
                .unwrap();
            let expected = store.project(id, created_at, true, false, key);
            let details = store.read_details(id, created_at, true, false).unwrap();
            let expected_bytes = serde_json::to_vec(&(
                &store.instance_id,
                id,
                created_at,
                details.revision,
                details.state,
                key,
                Some(cleanup_status),
            ))
            .unwrap();
            assert_eq!(
                expected.session_action_token.as_deref(),
                Some(hex::encode(Sha256::digest(expected_bytes)).as_str())
            );
            store.reset_projection_cache_for_test();
            let (mut projection, receipt) =
                store.project_with_deferred_token(id, created_at, true, false, key, None, None);
            assert!(projection.session_action_token.is_none());
            let receipt = receipt.unwrap();
            assert!(Arc::ptr_eq(receipt.owner(), &store));
            projection.session_action_token = Some(receipt.settle());
            assert_eq!(projection, expected);
            let (cached, receipt) =
                store.project_with_deferred_token(id, created_at, true, false, key, None, None);
            assert!(receipt.is_none());
            assert_eq!(cached, expected);
        }
    }

    #[test]
    fn v2_round_trips_managed_worktree_and_fails_closed_on_unknown_version() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        fs::create_dir_all(store.records.path().unwrap()).unwrap();
        let wt_json = serde_json::json!({
            "version": 2,
            "sessionId": "wt1",
            "createdAt": "2026-01-01T00:00:00Z",
            "state": "archived",
            "favorited": false,
            "archivedAt": "2026-01-05T00:00:00Z",
            "restoredAt": null,
            "managedWorktree": {
                "root": "/tmp/.orkworks/worktrees/abc/wt1",
                "commonDir": "/tmp/repo/.git",
                "branch": "orkworks/test-123456",
                "baseRef": "origin/main",
                "cleanupStatus": "retained_dirty",
                "cleanupNote": "2 modified files",
                "hookNote": null,
                "managedHookFiles": [
                    { "relativePath": ".claude/settings.local.json", "sha256": "deadbeef" }
                ]
            },
            "revision": 1,
            "changedAt": "2026-01-05T00:00:00Z"
        });
        fs::write(
            store.path("wt1").unwrap(),
            serde_json::to_vec(&wt_json).unwrap(),
        )
        .unwrap();
        let details = store
            .read_details("wt1", "2026-01-01T00:00:00Z", true, false)
            .unwrap();
        assert!(details.protects_from_auto_delete());
        assert_eq!(
            details.managed_worktree.as_ref().unwrap().cleanup_status,
            ManagedWorktreeCleanupStatus::RetainedDirty
        );
        // Preserves managedWorktree across favorite toggles.
        store
            .set_favorited_at("wt1", "2026-01-01T00:00:00Z", true, "2026-01-06T00:00:00Z")
            .unwrap();
        let after = store
            .read_details("wt1", "2026-01-01T00:00:00Z", true, false)
            .unwrap();
        assert_eq!(
            after.managed_worktree.as_ref().unwrap().branch,
            "orkworks/test-123456"
        );

        // Unknown version fails closed without overwriting.
        let future = br#"{"version":99,"sessionId":"future","createdAt":"2026-01-01T00:00:00Z","state":"closed","revision":1,"changedAt":"2026-01-01T00:00:00Z"}"#;
        fs::write(store.path("future").unwrap(), future).unwrap();
        let projected = store.project("future", "2026-01-01T00:00:00Z", true, false, "remembered");
        assert_eq!(projected.session_state, None);
        assert_eq!(projected.session_action_token, None);
        assert!(projected.session_state_error.is_some());
        assert!(store
            .set_favorited("future", "2026-01-01T00:00:00Z", true)
            .is_err());
        assert_eq!(fs::read(store.path("future").unwrap()).unwrap(), future);
    }

    #[test]
    fn organization_store_caches_aged_records_and_avoids_rereading_unchanged_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = OrganizationStore::new(dir.path());
        store
            .write_at(
                "aged-archived",
                "2026-01-01T00:00:00Z",
                SessionState::Archived,
                "2026-01-02T00:00:00Z",
            )
            .unwrap();
        store
            .write_at(
                "fresh-archived",
                "2026-01-01T00:00:00Z",
                SessionState::Archived,
                "2026-01-02T00:00:00Z",
            )
            .unwrap();
        // Age only the first record outside the 2-second racy-stat window.
        let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
        fs::OpenOptions::new()
            .write(true)
            .open(store.path("aged-archived").unwrap())
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        // Warm pass reads both files.
        let warm_aged = store.project(
            "aged-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        let warm_fresh = store.project(
            "fresh-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert_eq!(warm_aged.session_state, Some(SessionState::Archived));
        assert_eq!(warm_fresh.session_state, Some(SessionState::Archived));

        // Second pass should not reopen the aged record, while the fresh record
        // inside the racy-stat window must still be re-read from disk.
        ORG_FILE_OPENS.with(|count| count.set(0));
        let second_aged = store.project(
            "aged-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert_eq!(second_aged, warm_aged);
        assert_eq!(
            ORG_FILE_OPENS.with(|count| count.get()),
            0,
            "unchanged aged organization record must hit the stat cache"
        );

        ORG_FILE_OPENS.with(|count| count.set(0));
        let second_fresh = store.project(
            "fresh-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert_eq!(second_fresh, warm_fresh);
        assert_eq!(
            ORG_FILE_OPENS.with(|count| count.get()),
            1,
            "fresh organization record inside racy-stat window must still re-read"
        );

        // Mutations invalidate the cache immediately.
        store
            .set_favorited_at(
                "aged-archived",
                "2026-01-01T00:00:00Z",
                true,
                "2026-01-03T00:00:00Z",
            )
            .unwrap();
        let favorited = store.project(
            "aged-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert!(favorited.favorited);
        assert_ne!(
            favorited.session_action_token,
            warm_aged.session_action_token
        );

        // Directory snapshots skip missing files with zero opens, ignore non-ASCII
        // stray filenames without panicking, and deleting a cached file on disk is
        // observed immediately.
        fs::write(store.records.path().unwrap().join("a日本語"), b"stray").unwrap();
        let snapshot = store.snapshot_directory();
        ORG_FILE_OPENS.with(|count| count.set(0));
        for missing in 0..5 {
            let projected = store.project_with_snapshot(
                &format!("missing-{missing}"),
                "2026-01-01T00:00:00Z",
                true,
                false,
                "remembered",
                Some(&snapshot),
                None,
            );
            assert_eq!(projected.session_state, Some(SessionState::Closed));
        }
        assert_eq!(
            ORG_FILE_OPENS.with(|count| count.get()),
            0,
            "directory snapshot must skip missing organization files without opening them"
        );

        fs::remove_file(store.path("aged-archived").unwrap()).unwrap();
        let after_delete = store.project(
            "aged-archived",
            "2026-01-01T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert_eq!(after_delete.session_state, Some(SessionState::Closed));
        assert!(!after_delete.favorited);
    }

    #[test]
    fn project_with_deferred_token_at_matches_project_across_cache_hits_misses_orphans_and_invalid_ids(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(OrganizationStore::new(dir.path()));
        let created = "2026-01-01T00:00:00Z";
        let changed = "2026-01-02T00:00:00Z";

        // Mixed-case ID tests case-folded snapshot_directory matching.
        store
            .write_at("Mixed-Case-1", created, SessionState::Archived, changed)
            .unwrap();
        store
            .set_favorited_at("Mixed-Case-1", created, true, changed)
            .unwrap();
        let aged_time = SystemTime::now() - std::time::Duration::from_secs(60);
        fs::OpenOptions::new()
            .write(true)
            .open(store.path("Mixed-Case-1").unwrap())
            .unwrap()
            .set_modified(aged_time)
            .unwrap();

        let snapshot = store.snapshot_directory();
        let now = SystemTime::now();
        let key = crate::session_application::session_actions::runtime_key_cow(None);
        assert!(matches!(key, std::borrow::Cow::Borrowed("remembered")));

        // Cold read populates cache and defers action token settlement.
        let (mut cold, deferred) = store.project_with_deferred_token_at(
            "Mixed-Case-1",
            created,
            true,
            false,
            key.clone(),
            Some(&snapshot),
            None,
            now,
        );
        assert!(cold.session_action_token.is_none());
        cold.session_action_token = Some(deferred.expect("cold read defers token").settle());
        let expected = store.project("Mixed-Case-1", created, true, false, "remembered");
        assert_eq!(cold, expected);

        // Warm read hits both record cache and token cache in a single lock with zero opens.
        ORG_FILE_OPENS.with(|count| count.set(0));
        let (warm, deferred_warm) = store.project_with_deferred_token_at(
            "Mixed-Case-1",
            created,
            true,
            false,
            key.clone(),
            Some(&snapshot),
            None,
            now,
        );
        assert!(
            deferred_warm.is_none(),
            "warm cache hit must reuse cached token inline"
        );
        assert_eq!(warm, expected);
        assert_eq!(ORG_FILE_OPENS.with(|count| count.get()), 0);

        // Orphan created_at mismatch must never inherit archived/favorited state.
        let (mut orphan, deferred_orphan) = store.project_with_deferred_token_at(
            "Mixed-Case-1",
            "2026-09-09T00:00:00Z",
            true,
            false,
            key.clone(),
            Some(&snapshot),
            None,
            now,
        );
        if let Some(tok) = deferred_orphan {
            orphan.session_action_token = Some(tok.settle());
        }
        let expected_orphan = store.project(
            "Mixed-Case-1",
            "2026-09-09T00:00:00Z",
            true,
            false,
            "remembered",
        );
        assert_eq!(orphan, expected_orphan);
        assert_eq!(orphan.session_state, Some(SessionState::Closed));
        assert!(!orphan.favorited);

        // Missing file fast-path skips disk opens and matches project().
        ORG_FILE_OPENS.with(|count| count.set(0));
        let (mut missing, deferred_missing) = store.project_with_deferred_token_at(
            "absent-lowercase",
            created,
            true,
            false,
            key.clone(),
            Some(&snapshot),
            None,
            now,
        );
        if let Some(tok) = deferred_missing {
            missing.session_action_token = Some(tok.settle());
        }
        assert_eq!(ORG_FILE_OPENS.with(|count| count.get()), 0);
        assert_eq!(
            missing,
            store.project("absent-lowercase", created, true, false, "remembered")
        );

        // Invalid session ID still returns session_state_error even with a directory snapshot.
        let (invalid, deferred_invalid) = store.project_with_deferred_token_at(
            "../bad",
            created,
            true,
            false,
            key,
            Some(&snapshot),
            None,
            now,
        );
        assert!(deferred_invalid.is_none());
        assert!(invalid.session_state_error.is_some());
        assert_eq!(invalid.session_state, None);
    }
}

#[test]
fn interrupted_transfer_keeps_both_sessions_fenced_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = OrganizationStore::new(dir.path());
    store.reserve_transfer("codex", "claude", "root").unwrap();
    let reopened = Arc::new(OrganizationStore::new(dir.path()));
    assert!(reopened.reserve("codex").is_none());
    assert!(reopened.pending("claude"));
    assert!(!reopened.permits_root("root", "someone-else"));
    assert!(reopened.reserve_transfer("codex", "other", "root").is_err());
    assert!(reopened.finish_transfer("codex").is_err());
    reopened.finish_transfer("claude").unwrap();
    assert!(!reopened.pending("claude"));
    assert!(reopened.permits_root("root", "claude"));
    assert!(reopened.pending("codex"));
    reopened.release_root("root", "other").unwrap();
    assert!(!reopened.permits_root("root", "other"));
    reopened.release_root("root", "claude").unwrap();
    assert!(reopened.permits_root("root", "other"));
    assert!(reopened.pending("codex"));
}

#[test]
fn transfer_checks_other_workspace_before_writing_fences() {
    use crate::workspace_runtime::{workspace_hash, WorkspaceLease};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("linked");
    fs::create_dir(&root).unwrap();
    let root = crate::session_location::canonical_git_path(&root).unwrap();
    let path = root.to_str().unwrap();
    let store = OrganizationStore::new(&dir.path().join("0123456789abcdef"));
    let target = dir.path().join(workspace_hash(&root));
    let held = WorkspaceLease::acquire(&target).unwrap();
    assert!(store.reserve_transfer("source", "next", path).is_err());
    assert!(!store.pending("source"));
    assert!(store.permits_root(path, "peer"));
    drop(held);

    let unknown = dir.path().join("fedcba9876543210");
    let held = WorkspaceLease::acquire(&unknown).unwrap();
    assert!(store.reserve_transfer("source", "next", path).is_err());
    assert!(!store.pending("source"));
    drop(held);
    let sibling = OrganizationStore::new(&target);
    let record = ManagedWorktreeRecord {
        root: path.into(),
        common_dir: "common".into(),
        branch: "branch".into(),
        base_ref: "main".into(),
        cleanup_status: ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
        hook_note: None,
        managed_hook_files: vec![],
    };
    sibling.set_managed_worktree("peer", "now", record).unwrap();
    assert!(store.reserve_transfer("source", "next", path).is_err());
    assert!(!store.pending("next"));
    sibling.remove("peer").unwrap();
    store
        .reserve_with_leases("source", "next", path, || {
            let leases = store.transfer_leases(&root)?;
            let child = root.join("new-subdir");
            fs::create_dir(&child)?;
            let fresh = dir.path().join(workspace_hash(&child));
            let _live = WorkspaceLease::acquire(&fresh)?;
            let opened = OrganizationStore::new(&fresh);
            assert!(!opened.permits_directory(child.to_str().unwrap(), ""));
            assert!(!store.pending("source"));
            Ok(leases)
        })
        .unwrap();
    assert!(!sibling.permits_root(path, "peer"));

    let loser = OrganizationStore::new(&unknown);
    assert!(loser.reserve_transfer("other", "later", path).is_err());
    assert!(!loser.pending("other"));
    assert!(!loser.pending("later"));
}

#[test]
fn transfer_rejects_another_manager_even_during_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(OrganizationStore::new(&dir.path().join("0123456789abcdef")));
    let root = dir.path().join("linked");
    fs::create_dir(&root).unwrap();
    let path = root.to_str().unwrap();
    let record = ManagedWorktreeRecord {
        root: path.into(),
        common_dir: "common".into(),
        branch: "test".into(),
        base_ref: "main".into(),
        cleanup_status: ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
        hook_note: None,
        managed_hook_files: vec![],
    };
    store.set_managed_worktree("owner", "now", record).unwrap();
    let _cleanup = store.reserve("owner").unwrap();
    assert!(store.another_manager(&root, "bound").unwrap());
    assert!(!store.another_manager(&root, "owner").unwrap());
    let canonical = crate::session_location::canonical_git_path(&root).unwrap();
    let key = canonical.to_str().unwrap();
    store.reserve_transfer("owner", "next", key).unwrap();
    let child = root.join("nested");
    fs::create_dir(&child).unwrap();
    let sibling = OrganizationStore::new(&dir.path().join("fedcba9876543210"));
    assert!(!sibling.permits_directory(child.to_str().unwrap(), "peer"));
    assert!(!store.permits_directory(child.to_str().unwrap(), "peer"));
    assert!(store.permits_directory(child.to_str().unwrap(), "next"));
}

#[tokio::test]
async fn activated_sql_organization_store_acquires_transfer_root_and_inspects_sibling_sqlite_workspaces(
) {
    use crate::workspace_runtime::{workspace_hash, WorkspaceLease};

    let dir = tempfile::tempdir().unwrap();
    let linked_root = dir.path().join("linked-wt");
    fs::create_dir(&linked_root).unwrap();
    let linked_root = crate::session_location::canonical_git_path(&linked_root).unwrap();
    let root_str = linked_root.to_str().unwrap();

    // Workspace A: actual activated schema-4 SQLite workspace holding its own
    // WorkspaceLease AND an active managed worktree at `root_str`, proving
    // `transfer_leases` skips `self.root_dir` instead of self-deadlocking or
    // self-conflicting.
    let ws_a_path = dir.path().join("workspace-a");
    fs::create_dir(&ws_a_path).unwrap();
    let ws_a_str = ws_a_path.to_str().unwrap();
    let ws_a_dir = dir.path().join(workspace_hash(&ws_a_path));
    fs::create_dir(&ws_a_dir).unwrap();
    let wt_record = ManagedWorktreeRecord {
        root: root_str.into(),
        common_dir: "common".into(),
        branch: "feat/sibling".into(),
        base_ref: "main".into(),
        cleanup_status: ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
        hook_note: None,
        managed_hook_files: vec![],
    };
    let store_a_db =
        crate::session_store::SessionStore::initialize(ws_a_dir.clone(), ws_a_str.to_owned())
            .await
            .unwrap();
    let mut a_meta = crate::test_support::test_session_metadata(
        "ws-a-pred",
        "Pred",
        ws_a_str.to_owned(),
        "ended",
        "2026-01-01T00:00:00Z",
        "2026-01-02T00:00:00Z",
    );
    a_meta.lifecycle = "dead".into();
    a_meta.lifecycle_phase = "ended".into();
    store_a_db
        .create_with_worktree(serde_json::to_value(&a_meta).unwrap(), wt_record.clone())
        .await
        .unwrap();
    store_a_db.close().await.unwrap();
    crate::session_store::activate_store_fixture(&ws_a_dir, ws_a_str);
    let _lease_a = WorkspaceLease::acquire(&ws_a_dir).unwrap();
    let store_a = OrganizationStore::with_storage(&ws_a_dir, SessionStorage::ActivatedSql);

    // Sibling workspace B: activated schema-4 SQLite store WITHOUT origin.json.
    let sibling_ws_path = dir.path().join("sibling-repo");
    fs::create_dir(&sibling_ws_path).unwrap();
    let sibling_ws_str = sibling_ws_path.to_str().unwrap();
    let ws_b_dir = dir.path().join(workspace_hash(&sibling_ws_path));
    fs::create_dir(&ws_b_dir).unwrap();

    let sibling_store =
        crate::session_store::SessionStore::initialize(ws_b_dir.clone(), sibling_ws_str.to_owned())
            .await
            .unwrap();
    let mut sib_meta = crate::test_support::test_session_metadata(
        "sib-peer",
        "Sibling",
        sibling_ws_str.to_owned(),
        "ended",
        "2026-01-01T00:00:00Z",
        "2026-01-02T00:00:00Z",
    );
    sib_meta.lifecycle = "dead".into();
    sib_meta.lifecycle_phase = "ended".into();
    sibling_store
        .create_with_worktree(serde_json::to_value(&sib_meta).unwrap(), wt_record)
        .await
        .unwrap();
    sibling_store.close().await.unwrap();
    crate::session_store::activate_store_fixture(&ws_b_dir, sibling_ws_str);
    assert!(!ws_b_dir.join("origin.json").exists());

    // Sibling workspace C: healthy schema-3 SQLite workspace (with origin.json)
    // and no competing worktree, proving read-only v3 acceptance.
    let sibling_v3_path = dir.path().join("sibling-v3");
    fs::create_dir(&sibling_v3_path).unwrap();
    let sibling_v3_str = sibling_v3_path.to_str().unwrap();
    let ws_c_dir = dir.path().join(workspace_hash(&sibling_v3_path));
    fs::create_dir(&ws_c_dir).unwrap();
    crate::workspace_runtime::write_origin_file_if_absent(&ws_c_dir, &sibling_v3_path);
    let v3_store =
        crate::session_store::SessionStore::initialize(ws_c_dir.clone(), sibling_v3_str.to_owned())
            .await
            .unwrap();
    v3_store.close().await.unwrap();
    let v3_db_path = ws_c_dir.join("session-store").join("v1.sqlite");
    let v3_epoch: String = {
        let conn = rusqlite::Connection::open(&v3_db_path).unwrap();
        conn.execute_batch(
            "DROP TABLE transfer_fences;
             UPDATE store_header SET schema_version = 3, import_digest = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE singleton = 1;
             PRAGMA user_version = 3;",
        )
        .unwrap();
        conn.query_row(
            "SELECT epoch FROM store_header WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    fs::write(
        ws_c_dir.join("format.json"),
        serde_json::json!({
            "formatVersion": 2,
            "schemaVersion": 3,
            "workspace": sibling_v3_str,
            "epoch": v3_epoch,
            "importDigest": "a".repeat(64),
            "activatedAt": "2026-12-01T00:00:00Z",
        })
        .to_string(),
    )
    .unwrap();

    // Active managed worktree in sibling SQLite workspace blocks transfer and cleans up tentative root claim.
    let err = store_a
        .acquire_transfer_root_and_leases("succ-1", root_str)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(store_a.permits_root(root_str, "other"));

    // Once sibling worktree is marked Removed, transfer succeeds even without origin.json.
    let sibling_store =
        crate::session_store::SessionStore::open(ws_b_dir.clone(), sibling_ws_str.to_owned())
            .await
            .unwrap();
    sibling_store
        .apply_organization_mutation(crate::session_store::OrganizationMutation {
            id: "sib-peer".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            expected_revision: 1,
            now: "2026-01-03T00:00:00Z".into(),
            intent:
                crate::session_store::OrganizationMutationIntent::UpdateManagedWorktreeCleanup {
                    cleanup_status: ManagedWorktreeCleanupStatus::Removed,
                    cleanup_note: None,
                },
        })
        .await
        .unwrap();
    sibling_store.close().await.unwrap();

    let leases = store_a
        .acquire_transfer_root_and_leases("succ-1", root_str)
        .unwrap();
    assert!(!leases.is_empty());
    assert!(store_a.permits_root(root_str, "succ-1"));
    assert!(!store_a.permits_root(root_str, "other"));
    store_a.release_root(root_str, "succ-1").unwrap();
    drop(leases);

    // Pending deletion_jobs in sibling SQLite workspace fails closed and cleans up tentative root claim.
    let db_path = ws_b_dir.join("session-store").join("v1.sqlite");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute(
            "INSERT INTO deletion_jobs (id, created_at, progress) VALUES ('sib-peer', '2026-01-01T00:00:00Z', 0)",
            [],
        )
        .unwrap();
    let err = store_a
        .acquire_transfer_root_and_leases("succ-2", root_str)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(store_a.permits_root(root_str, "other"));

    // Tombstoned session (deleted = 1) in sibling SQLite workspace fails closed and cleans up tentative root claim.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("DELETE FROM deletion_jobs", []).unwrap();
        conn.execute("UPDATE sessions SET deleted = 1 WHERE id = 'sib-peer'", [])
            .unwrap();
    }
    let err = store_a
        .acquire_transfer_root_and_leases("succ-tomb", root_str)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(store_a.permits_root(root_str, "other"));

    // Corrupt sibling SQLite DB fails closed and cleans up tentative root claim.
    fs::write(&db_path, b"corrupt-sqlite-bytes").unwrap();
    let err = store_a
        .acquire_transfer_root_and_leases("succ-3", root_str)
        .err()
        .unwrap();
    assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    assert!(store_a.permits_root(root_str, "other"));
}
