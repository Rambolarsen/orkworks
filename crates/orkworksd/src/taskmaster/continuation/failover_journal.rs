//! Atomic workspace-scoped durable failover journal for ADR 0160 / #3881.
//!
//! Persists the complete `FailoverStateMachine` (including durable transitions,
//! idempotency entries, grant revocation/consumption records, and audit log)
//! via fsynced temp-file write + atomic rename + parent directory fsync before
//! external side effects. Fails closed on missing, oversized, or corrupted files.
#![allow(dead_code)]

use super::failover::FailoverStateMachine;
use crate::durable_file::{open_metadata_file, replace as publish_staged_file, sync_directory};
use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const FAILOVER_JOURNAL_SCHEMA_VERSION: u8 = 1;
const FAILOVER_JOURNAL_DIGEST_DOMAIN: &str = "orkworks.failover-journal.v1";
const MAX_FAILOVER_JOURNAL_BYTES: usize = 512 * 1024;

#[derive(Debug)]
pub(crate) enum FailoverJournalError {
    Io(std::io::Error),
    Corrupt(&'static str),
    Oversize { actual: usize, limit: usize },
}

impl std::fmt::Display for FailoverJournalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "failover journal I/O error: {err}"),
            Self::Corrupt(detail) => write!(f, "corrupt failover journal: {detail}"),
            Self::Oversize { actual, limit } => {
                write!(f, "failover journal exceeds bound: {actual} > {limit}")
            }
        }
    }
}

impl std::error::Error for FailoverJournalError {}

impl From<std::io::Error> for FailoverJournalError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JournalUnsignedBody<'a> {
    schema_version: u8,
    machine: &'a FailoverStateMachine,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FailoverJournalEnvelope {
    schema_version: u8,
    machine: FailoverStateMachine,
    envelope_digest: String,
}

/// Workspace-scoped atomic persistence store for one logical reservation's failover journal.
pub(crate) struct FailoverJournalStore {
    path: PathBuf,
}

impl FailoverJournalStore {
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Constructs a workspace- and reservation-scoped journal path under `base_dir`,
    /// rejecting empty segments, `.`, `..`, path separators, or non-ASCII-safe characters.
    pub(crate) fn for_workspace_reservation(
        base_dir: impl AsRef<Path>,
        workspace_id: &str,
        reservation_id: &str,
    ) -> Result<Self, FailoverJournalError> {
        validate_safe_path_segment(workspace_id)?;
        validate_safe_path_segment(reservation_id)?;
        Ok(Self {
            path: base_dir
                .as_ref()
                .join(workspace_id)
                .join(format!("{reservation_id}.failover-journal.json")),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Atomically persists the complete failover state machine via temp-file fsync + replace.
    pub(crate) fn save(&self, machine: &FailoverStateMachine) -> Result<(), FailoverJournalError> {
        machine
            .validate_structural_invariants()
            .map_err(FailoverJournalError::Corrupt)?;
        let digest = compute_envelope_digest(FAILOVER_JOURNAL_SCHEMA_VERSION, machine)?;
        let envelope = FailoverJournalEnvelope {
            schema_version: FAILOVER_JOURNAL_SCHEMA_VERSION,
            machine: machine.clone(),
            envelope_digest: digest,
        };
        let bytes = canonical_json_bytes(&envelope)
            .map_err(|_| FailoverJournalError::Corrupt("failed to serialize journal envelope"))?;
        if bytes.len() > MAX_FAILOVER_JOURNAL_BYTES {
            return Err(FailoverJournalError::Oversize {
                actual: bytes.len(),
                limit: MAX_FAILOVER_JOURNAL_BYTES,
            });
        }
        let parent = match self.path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        fs::create_dir_all(parent)?;
        let tmp_name = format!(
            ".{}.{}.tmp",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("failover-journal"),
            uuid::Uuid::new_v4()
        );
        let tmp_path = parent.join(tmp_name);
        {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        if let Err(err) = publish_staged_file(&tmp_path, &self.path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(FailoverJournalError::Io(err));
        }
        sync_directory(parent)?;
        Ok(())
    }

    /// Loads and integrity-verifies the persisted failover state machine; fails closed on tamper.
    pub(crate) fn load(&self) -> Result<FailoverStateMachine, FailoverJournalError> {
        let file = open_metadata_file(&self.path)?;
        let mut bytes = Vec::new();
        file.take((MAX_FAILOVER_JOURNAL_BYTES as u64) + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_FAILOVER_JOURNAL_BYTES {
            return Err(FailoverJournalError::Oversize {
                actual: bytes.len(),
                limit: MAX_FAILOVER_JOURNAL_BYTES,
            });
        }
        let envelope: FailoverJournalEnvelope = serde_json::from_slice(&bytes)
            .map_err(|_| FailoverJournalError::Corrupt("malformed failover journal JSON"))?;
        if envelope.schema_version != FAILOVER_JOURNAL_SCHEMA_VERSION {
            return Err(FailoverJournalError::Corrupt(
                "unsupported failover journal schemaVersion",
            ));
        }
        let expected = compute_envelope_digest(envelope.schema_version, &envelope.machine)?;
        if envelope.envelope_digest != expected {
            return Err(FailoverJournalError::Corrupt(
                "failover journal envelopeDigest mismatch",
            ));
        }
        envelope
            .machine
            .validate_structural_invariants()
            .map_err(FailoverJournalError::Corrupt)?;
        Ok(envelope.machine)
    }

    /// Loads the durable failover state after simulated crash/restart, executes strict
    /// no-auto-attach recovery (`recover_after_restart`), and persists the recovered state.
    pub(crate) fn load_and_recover_after_restart(
        &self,
        new_sidecar_generation: u64,
    ) -> Result<FailoverStateMachine, FailoverJournalError> {
        let mut machine = self.load()?;
        machine.recover_after_restart(new_sidecar_generation);
        self.save(&machine)?;
        Ok(machine)
    }
}

fn compute_envelope_digest(
    schema_version: u8,
    machine: &FailoverStateMachine,
) -> Result<String, FailoverJournalError> {
    let body = JournalUnsignedBody {
        schema_version,
        machine,
    };
    let canonical = canonical_json_bytes(&body)
        .map_err(|_| FailoverJournalError::Corrupt("failed to canonicalize journal body"))?;
    let mut preimage =
        Vec::with_capacity(FAILOVER_JOURNAL_DIGEST_DOMAIN.len() + 1 + canonical.len());
    preimage.extend_from_slice(FAILOVER_JOURNAL_DIGEST_DOMAIN.as_bytes());
    preimage.push(b'\n');
    preimage.extend_from_slice(&canonical);
    Ok(sha256_hex(&preimage))
}

fn validate_safe_path_segment(segment: &str) -> Result<(), FailoverJournalError> {
    if segment.is_empty()
        || segment.len() > 128
        || segment == "."
        || segment == ".."
        || segment.contains("..")
        || !segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(FailoverJournalError::Corrupt(
            "invalid workspaceId or reservationId path segment",
        ));
    }
    Ok(())
}
