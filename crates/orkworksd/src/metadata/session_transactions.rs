//! Durable revisions and the storage boundary for the versioned metadata API.
//! Legacy snapshot writers remain unconditional; they still advance the revision.
//! This module does not enable native clearing or coordinate external file writes.

mod plain_input;
#[cfg(all(test, unix))]
pub(crate) use plain_input::observe_deferred_sync;
pub(crate) use plain_input::PlainInputDirectorySync;

use super::{normalize_session_metadata, MetadataStore, SessionMetadata};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Opaque to callers; only this module interprets or advances the counter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct MetadataRevision(u64);

impl TryFrom<String> for MetadataRevision {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let revision = value
            .parse::<u64>()
            .map_err(|_| "invalid metadata revision")?;
        if revision.to_string() != value {
            return Err("invalid metadata revision");
        }
        Ok(Self(revision))
    }
}

impl From<MetadataRevision> for String {
    fn from(value: MetadataRevision) -> Self {
        value.0.to_string()
    }
}

impl MetadataRevision {
    pub(crate) fn next(&self) -> io::Result<Self> {
        self.0.checked_add(1).map(Self).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "metadata revision exhausted")
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct RevisionedSession {
    #[serde(flatten)]
    pub(crate) metadata: SessionMetadata,
    #[serde(rename = "metadataRevision", default)]
    pub(crate) revision: MetadataRevision,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct WriteScope {
    pub(crate) attention: bool,
    pub(crate) work: bool,
    #[serde(skip)]
    pub(crate) summary: bool,
}

impl WriteScope {
    pub(crate) const ALL: Self = Self {
        attention: true,
        work: true,
        summary: true,
    };
    pub(crate) const ATTENTION: Self = Self {
        attention: true,
        work: false,
        summary: false,
    };
    #[cfg(test)]
    pub(crate) const WORK: Self = Self {
        attention: false,
        work: true,
        summary: false,
    };
    pub(crate) const NONE: Self = Self {
        attention: false,
        work: false,
        summary: false,
    };
}

/// Storage errors remain distinct so the future HTTP adapter can distinguish
/// revision conflicts from missing/unreadable records without guessing.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))] // The authenticated API follows in #788.
pub(crate) enum SessionTransactionError {
    Conflict,
    Io(io::Error),
}

impl From<io::Error> for SessionTransactionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl std::fmt::Display for SessionTransactionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str("metadata revision conflict"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SessionTransactionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Conflict => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl MetadataStore {
    /// Read without quarantining or rewriting. Missing, malformed, and unreadable
    /// records are distinct outcomes; legacy records have revision zero.
    pub(crate) fn try_read_revisioned_session(
        &self,
        id: &str,
    ) -> io::Result<Option<RevisionedSession>> {
        read_revisioned_session_at(&self.sessions_dir().join(format!("{id}.json")), id)
    }

    pub(crate) fn try_read_revisioned_session_with_prepared(
        &self,
        id: &str,
        prepared: PreparedSessionRecord,
    ) -> io::Result<Option<RevisionedSession>> {
        read_revisioned_session_using(
            &self.sessions_dir().join(format!("{id}.json")),
            id,
            Some(prepared),
        )
    }

    /// Attempt publication without parking behind another writer under the workspace lock.
    pub(crate) fn publish_output_recency(
        &self,
        id: &str,
        staged: &StagedOutputRecency,
    ) -> Result<(), SessionTransactionError> {
        super::session_reader::try_with_session_write_lock(&self.session_write_locks, id, || {
            let current = self.try_read_revisioned_session(id)?;
            let Some(current) = current else {
                return Err(io::Error::from(io::ErrorKind::NotFound).into());
            };
            if current.metadata.created_at != staged.created_at {
                return Err(
                    io::Error::new(io::ErrorKind::InvalidData, "session was replaced").into(),
                );
            }
            if current.revision != staged.expected_revision {
                return Err(SessionTransactionError::Conflict);
            }
            crate::durable_file::replace(&staged.file, &staged.path)?;
            Ok(())
        })
        .ok_or(SessionTransactionError::Conflict)?
    }
}

pub(crate) struct StagedOutputRecency {
    path: PathBuf,
    file: tempfile::TempPath,
    expected_revision: MetadataRevision,
    created_at: String,
}

impl StagedOutputRecency {
    pub(crate) fn prepare(path: &Path, id: &str, timestamp: &str) -> io::Result<Option<Self>> {
        let Ok(incoming) = chrono::DateTime::parse_from_rfc3339(timestamp) else {
            return Ok(None);
        };
        let Some(mut record) = read_revisioned_session_at(path, id)? else {
            return Ok(None);
        };
        if record
            .metadata
            .last_output_at
            .as_deref()
            .and_then(|stored| chrono::DateTime::parse_from_rfc3339(stored).ok())
            .is_some_and(|stored| incoming < stored)
        {
            return Ok(None);
        }
        let expected_revision = record.revision;
        record.revision = expected_revision.next()?;
        record.metadata.last_output_at = Some(timestamp.to_owned());
        let json = serde_json::to_vec_pretty(&record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let file = super::atomic_write::stage(path, &json)?;
        Ok(Some(Self {
            path: path.to_owned(),
            file,
            expected_revision,
            created_at: record.metadata.created_at,
        }))
    }

    pub(crate) fn sync_after_publish(self) -> io::Result<()> {
        super::atomic_write::sync_parent(&self.path)
    }
}

pub(crate) struct PreparedSessionRecord {
    bytes: Vec<u8>,
    record: RevisionedSession,
}

impl PreparedSessionRecord {
    #[cfg(unix)]
    pub(crate) fn decode(bytes: Vec<u8>, id: &str) -> io::Result<Self> {
        let record = decode_revisioned_record(&bytes, id)?;
        Ok(Self { bytes, record })
    }
}

#[cfg(test)]
thread_local! {
    static PREPARED_READ_REUSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(all(test, unix))]
pub(crate) fn take_prepared_read_reuses() -> usize {
    PREPARED_READ_REUSES.with(|count| count.replace(0))
}

fn read_revisioned_session_at(path: &Path, id: &str) -> io::Result<Option<RevisionedSession>> {
    read_revisioned_session_using(path, id, None)
}

fn read_revisioned_session_using(
    path: &Path,
    id: &str,
    prepared: Option<PreparedSessionRecord>,
) -> io::Result<Option<RevisionedSession>> {
    let bytes = match crate::durable_file::read_metadata_file(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut record = match prepared {
        Some(prepared) if prepared.bytes == bytes && prepared.record.metadata.id == id => {
            #[cfg(test)]
            PREPARED_READ_REUSES.with(|count| count.set(count.get() + 1));
            prepared.record
        }
        _ => decode_revisioned_record(&bytes, id)?,
    };
    record.metadata.provenance.hydrate_legacy(
        &record.metadata.metadata_source,
        record.metadata.metadata_confidence,
        fs::metadata(path)
            .ok()
            .and_then(|stamp| stamp.modified().ok()),
    );
    Ok(Some(record))
}

fn decode_revisioned_record(bytes: &[u8], id: &str) -> io::Result<RevisionedSession> {
    let mut record: RevisionedSession = serde_json::from_slice(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if record.metadata.id != id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "session identity mismatch",
        ));
    }
    record.metadata = normalize_session_metadata(record.metadata);
    Ok(record)
}

impl MetadataStore {
    /// Check and mutate the latest record while holding the same per-session
    /// lock as owned native clears, from read through atomic replacement.
    ///
    /// The mutation must not reenter this store for the same session. It may
    /// modify fields but cannot change session identity. Any error leaves the
    /// durable record, revision, and ownership unchanged. External filesystem
    /// replacements and legacy read/modify/write callers are not transactions.
    #[cfg_attr(not(test), allow(dead_code))] // Consumed by the API in #788.
    pub(crate) fn try_update_session(
        &self,
        id: &str,
        expected_revision: &MetadataRevision,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<()>,
    ) -> Result<RevisionedSession, SessionTransactionError> {
        self.try_update_session_scoped(id, expected_revision, WriteScope::ALL, mutate)
    }

    pub(crate) fn try_update_session_scoped(
        &self,
        id: &str,
        expected_revision: &MetadataRevision,
        scope: WriteScope,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<()>,
    ) -> Result<RevisionedSession, SessionTransactionError> {
        self.update_session_locked(id, Some(expected_revision), scope, mutate)
    }

    /// Internal producers read and arbitrate the latest record inside this
    /// closure. It shares the same lane as versioned API and native writes.
    pub(crate) fn mutate_session(
        &self,
        id: &str,
        scope: WriteScope,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<()>,
    ) -> Result<RevisionedSession, SessionTransactionError> {
        self.update_session_locked(id, None, scope, mutate)
    }

    /// Conditional internal mutation. A false decision is a true no-op:
    /// revision, scope clocks, durable ownership, and bytes stay untouched.
    pub(crate) fn mutate_session_optional(
        &self,
        id: &str,
        scope: WriteScope,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<bool>,
    ) -> Result<Option<RevisionedSession>, SessionTransactionError> {
        self.with_session_write_lock(id, || {
            let mut record = self
                .try_read_revisioned_session(id)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "session record missing"))?;
            if !mutate(&mut record.metadata)? {
                return Ok(None);
            }
            self.commit_session_record(id, &mut record, scope)?;
            Ok(Some(record))
        })
    }

    /// Stage the record, run a required side effect under the same session
    /// lane, then publish. A side-effect failure leaves the original record,
    /// revision, clocks, and attention ownership intact.
    pub(crate) fn mutate_session_decided_before_replace(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<Option<WriteScope>>,
        before_replace: impl FnOnce(&SessionMetadata) -> io::Result<()>,
    ) -> Result<Option<RevisionedSession>, SessionTransactionError> {
        self.with_session_write_lock(id, || {
            let mut record = self
                .try_read_revisioned_session(id)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "session record missing"))?;
            let Some(scope) = mutate(&mut record.metadata)? else {
                return Ok(None);
            };
            let next_revision = record.revision.next()?;
            self.commit_session_record_with_revision_before_replace(
                id,
                &mut record,
                scope,
                next_revision,
                before_replace,
            )?;
            Ok(Some(record))
        })
    }

    /// Internal arbitration can decide which provenance scopes were actually
    /// accepted after it reads the latest record inside the writer lane.
    pub(crate) fn mutate_session_decided(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<Option<WriteScope>>,
    ) -> Result<Option<RevisionedSession>, SessionTransactionError> {
        self.with_session_write_lock(id, || {
            let mut record = self
                .try_read_revisioned_session(id)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "session record missing"))?;
            let Some(scope) = mutate(&mut record.metadata)? else {
                return Ok(None);
            };
            self.commit_session_record(id, &mut record, scope)?;
            Ok(Some(record))
        })
    }

    fn update_session_locked(
        &self,
        id: &str,
        expected_revision: Option<&MetadataRevision>,
        scope: WriteScope,
        mutate: impl FnOnce(&mut SessionMetadata) -> io::Result<()>,
    ) -> Result<RevisionedSession, SessionTransactionError> {
        self.with_session_write_lock(id, || {
            let mut record = self
                .try_read_revisioned_session(id)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "session record missing"))?;
            if expected_revision.is_some_and(|expected| &record.revision != expected) {
                return Err(SessionTransactionError::Conflict);
            }
            // Check exhaustion before invoking a mutation with no chance of commit.
            let next_revision = record.revision.next()?;
            mutate(&mut record.metadata)?;
            if record.metadata.id != id {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "session identity changed",
                )
                .into());
            }
            self.commit_session_record_with_revision(id, &mut record, scope, next_revision)?;
            Ok(record)
        })
    }

    fn commit_session_record(
        &self,
        id: &str,
        record: &mut RevisionedSession,
        scope: WriteScope,
    ) -> io::Result<()> {
        let next_revision = record.revision.next()?;
        self.commit_session_record_with_revision(id, record, scope, next_revision)
    }

    fn commit_session_record_with_revision(
        &self,
        id: &str,
        record: &mut RevisionedSession,
        scope: WriteScope,
        next_revision: MetadataRevision,
    ) -> io::Result<()> {
        self.commit_session_record_with_revision_before_replace(
            id,
            record,
            scope,
            next_revision,
            |_| Ok(()),
        )
    }

    fn commit_session_record_with_revision_before_replace(
        &self,
        id: &str,
        record: &mut RevisionedSession,
        scope: WriteScope,
        next_revision: MetadataRevision,
        before_replace: impl FnOnce(&SessionMetadata) -> io::Result<()>,
    ) -> io::Result<()> {
        if record.metadata.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "session identity changed",
            ));
        }
        let now = crate::workspace_runtime::iso_now();
        if scope.attention {
            record.metadata.provenance.attention_updated_at = Some(now.clone());
        }
        if scope.work {
            record.metadata.provenance.work_metadata_updated_at = Some(now);
        }
        record.revision = next_revision;
        let json = serde_json::to_string_pretty(record)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let path = self.sessions_dir().join(format!("{id}.json"));
        let staged = super::atomic_write::stage(&path, json.as_bytes())?;
        before_replace(&record.metadata)?;
        super::atomic_write::publish(staged, &path, || {
            if scope.attention {
                let _ = self.accept_session_write(id);
            }
            if scope.summary {
                self.accept_summary_write(id);
            }
        })?;
        Ok(())
    }

    // Called only while the session's write lock is held, including native
    // ownership checks. Never derive a revision from the caller's snapshot.
    pub(super) fn prepare_session_replacement(&self, meta: &SessionMetadata) -> io::Result<String> {
        let current = self.try_read_revisioned_session(&meta.id)?;
        let mut replacement = meta.clone();
        if let Some(record) = &current {
            replacement.worktree_binding = record.metadata.worktree_binding.clone();
        }
        let revision = current
            .map(|record| record.revision)
            .unwrap_or_default()
            .next()?;
        serde_json::to_string_pretty(&RevisionedSession {
            metadata: replacement,
            revision,
        })
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_only_update_preserves_attention_ownership_and_time() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "scope",
            "Session",
            "/workspace",
            "running",
            "now",
            "now",
        );
        meta.provenance.attention_source = Some("agent".into());
        meta.provenance.attention_updated_at = Some("2020-01-01T00:00:00Z".into());
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        store
            .mutate_session("scope", WriteScope::WORK, |record| {
                record.task = "new task".into();
                Ok(())
            })
            .unwrap();
        let current = store.try_read_revisioned_session("scope").unwrap().unwrap();
        assert_eq!(
            current.metadata.provenance.attention_updated_at.as_deref(),
            Some("2020-01-01T00:00:00Z")
        );
        assert!(store.session_writes.lock().unwrap()["scope"].owns(&owner.write));
        assert!(current
            .metadata
            .provenance
            .work_metadata_updated_at
            .is_some());
    }

    #[test]
    fn legacy_codex_hook_read_hydrates_unknown_origin_without_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "legacy",
            "Session",
            "/workspace",
            "running",
            "now",
            "now",
        );
        meta.metadata_source = "codex_hook".into();
        meta.provenance = Default::default();
        store.try_write_session(&meta).unwrap();
        let path = store.sessions_dir().join("legacy.json");
        let before = fs::read(&path).unwrap();
        let read = store
            .try_read_revisioned_session("legacy")
            .unwrap()
            .unwrap();
        assert_eq!(
            read.metadata.provenance.attention_source.as_deref(),
            Some("agent")
        );
        assert_eq!(
            read.metadata.provenance.attention_origin.as_deref(),
            Some("legacy_unknown")
        );
        assert!(read.metadata.provenance.attention_updated_at.is_some());
        assert!(read.metadata.provenance.work_metadata_updated_at.is_some());
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn ignored_scoped_mutation_is_byte_and_owner_preserving() {
        let dir = tempfile::tempdir().unwrap();
        let store = MetadataStore::new(dir.path());
        let meta = crate::test_support::test_session_metadata(
            "ignored",
            "Session",
            "/workspace",
            "running",
            "now",
            "now",
        );
        let owner = store.try_write_session_owned(&meta).unwrap().unwrap();
        let path = store.sessions_dir().join("ignored.json");
        let before = fs::read(&path).unwrap();
        let result = store
            .mutate_session_optional("ignored", WriteScope::ATTENTION, |record| {
                record.observed_status = Some("ignored".into());
                Ok(false)
            })
            .unwrap();
        assert!(result.is_none());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(store.session_writes.lock().unwrap()["ignored"].owns(&owner.write));
    }
}
