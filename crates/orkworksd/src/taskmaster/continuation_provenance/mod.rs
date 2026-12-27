//! Dormant offline v2 continuation provenance contracts for `#742` report streams,
//! `#744` assignment result candidates/finalized manifests, and `#745` descriptive
//! learning metadata (Follow-up 3 of 5 from `#3509` / ADR 0146, tracked in `#3532`).
//!
//! This module is intentionally offline and non-activated: it exposes no HTTP routes,
//! grants no runtime launch authority, and does not alter `#744` evaluation criteria
//! or retention custody rules.
#![allow(dead_code)]

pub(crate) mod evaluation;
pub(crate) mod report_stream;

#[cfg(test)]
mod tests;

use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;

/// Hard server ceiling on continuations per logical task reservation (ADR 0146).
pub(crate) const MAX_CONTINUATIONS: u32 = 4;

/// Maximum report versions per logical `#742` report stream (shared across continuations).
pub(crate) const MAX_REPORT_VERSIONS: u32 = 8;

/// Maximum canonical JSON bytes for a `#742` research report descriptor.
pub(crate) const MAX_REPORT_BYTES: usize = 32_768;

/// Maximum accepted `#744` candidate submissions per logical assignment (shared across continuations).
pub(crate) const MAX_CANDIDATE_SUBMISSIONS: u32 = 32;

/// Maximum finalized `#744` result revisions per logical assignment (shared across continuations).
pub(crate) const MAX_RESULT_REVISIONS: u32 = 32;

/// Maximum declared outputs per `#744` assignment.
pub(crate) const MAX_DECLARED_OUTPUTS: usize = 32;

/// Maximum byte length of a `#741` ASCII identifier (`[A-Za-z0-9._-]`).
pub(crate) const MAX_ID_LEN: usize = 128;

/// Closed error taxonomy for v2 continuation provenance validation and state transitions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProvenanceError {
    InvalidInput(String),
    Oversize { actual: usize, limit: usize },
    FencedPredecessor(String),
    Conflict(String),
    LimitExhausted(String),
}

impl fmt::Display for ProvenanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Oversize { actual, limit } => {
                write!(
                    f,
                    "payload oversize: {actual} bytes exceeds {limit} byte limit"
                )
            }
            Self::FencedPredecessor(msg) => write!(f, "fenced predecessor: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::LimitExhausted(msg) => write!(f, "limit exhausted: {msg}"),
        }
    }
}

impl std::error::Error for ProvenanceError {}

/// Immutable sidecar-derived producer provenance for one continuation slot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ContinuationProducerProvenance {
    pub continuation_index: u32,
    pub child_session_id: String,
    pub launch_generation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub producer_configuration_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_grant_id: Option<String>,
}

impl ContinuationProducerProvenance {
    pub(crate) fn validate(&self) -> Result<(), ProvenanceError> {
        if self.continuation_index > MAX_CONTINUATIONS {
            return Err(ProvenanceError::InvalidInput(format!(
                "continuationIndex {} exceeds hard ceiling {MAX_CONTINUATIONS}",
                self.continuation_index
            )));
        }
        validate_id(&self.child_session_id, "childSessionId")?;
        validate_digest(&self.launch_generation, "launchGeneration")?;
        match (
            self.producer_configuration_digest.as_deref(),
            self.failover_grant_id.as_deref(),
        ) {
            (None, None) => {}
            (Some(digest), Some(grant_id)) => {
                if self.continuation_index == 0 {
                    return Err(ProvenanceError::InvalidInput(
                        "continuationIndex 0 cannot carry cross-tool failover provenance".into(),
                    ));
                }
                validate_digest(digest, "producerConfigurationDigest")?;
                validate_id(grant_id, "failoverGrantId")?;
            }
            _ => {
                return Err(ProvenanceError::InvalidInput(
                    "producerConfigurationDigest and failoverGrantId must be present together"
                        .into(),
                ));
            }
        }
        Ok(())
    }
}

/// Active continuation slot and permanent predecessor fence for one logical reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ContinuationFence {
    pub active_provenance: ContinuationProducerProvenance,
    pub sidecar_generation: String,
    pub fenced_session_ids: BTreeSet<String>,
    pub fenced_launch_generations: BTreeSet<String>,
}

impl ContinuationFence {
    pub(crate) fn new(
        initial_child_session_id: impl Into<String>,
        initial_launch_generation: impl Into<String>,
        sidecar_generation: impl Into<String>,
    ) -> Result<Self, ProvenanceError> {
        let active_provenance = ContinuationProducerProvenance {
            continuation_index: 0,
            child_session_id: initial_child_session_id.into(),
            launch_generation: initial_launch_generation.into(),
            producer_configuration_digest: None,
            failover_grant_id: None,
        };
        active_provenance.validate()?;
        let sidecar_generation = sidecar_generation.into();
        validate_digest(&sidecar_generation, "sidecarGeneration")?;
        Ok(Self {
            active_provenance,
            sidecar_generation,
            fenced_session_ids: BTreeSet::new(),
            fenced_launch_generations: BTreeSet::new(),
        })
    }

    pub(crate) fn continuation_count(&self) -> u32 {
        self.active_provenance.continuation_index
    }

    pub(crate) fn rotate(
        &mut self,
        next_child_session_id: impl Into<String>,
        next_launch_generation: impl Into<String>,
    ) -> Result<ContinuationProducerProvenance, ProvenanceError> {
        let next_index = self
            .active_provenance
            .continuation_index
            .checked_add(1)
            .filter(|idx| *idx <= MAX_CONTINUATIONS)
            .ok_or_else(|| {
                ProvenanceError::LimitExhausted(format!(
                    "continuation hard cap {MAX_CONTINUATIONS} exhausted"
                ))
            })?;

        let next_session = next_child_session_id.into();
        let next_generation = next_launch_generation.into();
        let candidate = ContinuationProducerProvenance {
            continuation_index: next_index,
            child_session_id: next_session,
            launch_generation: next_generation,
            // Same-tool continuations after cross-tool failover inherit effective configuration.
            producer_configuration_digest: self
                .active_provenance
                .producer_configuration_digest
                .clone(),
            failover_grant_id: self.active_provenance.failover_grant_id.clone(),
        };
        candidate.validate()?;

        if candidate.child_session_id == self.active_provenance.child_session_id
            || self
                .fenced_session_ids
                .contains(&candidate.child_session_id)
        {
            return Err(ProvenanceError::Conflict(
                "rotation must allocate a fresh distinct childSessionId".into(),
            ));
        }
        if candidate.launch_generation == self.active_provenance.launch_generation
            || self
                .fenced_launch_generations
                .contains(&candidate.launch_generation)
        {
            return Err(ProvenanceError::Conflict(
                "rotation must allocate a fresh distinct launchGeneration".into(),
            ));
        }

        let previous = std::mem::replace(&mut self.active_provenance, candidate);
        self.fenced_session_ids.insert(previous.child_session_id);
        self.fenced_launch_generations
            .insert(previous.launch_generation);
        Ok(self.active_provenance.clone())
    }

    /// Rotates to a cross-tool failover slot under ADR 0160, recording the destination
    /// `producerConfigurationDigest` and authorizing `failoverGrantId` while fencing predecessor.
    pub(crate) fn rotate_failover(
        &mut self,
        next_child_session_id: impl Into<String>,
        next_launch_generation: impl Into<String>,
        to_configuration_digest: impl Into<String>,
        failover_grant_id: impl Into<String>,
    ) -> Result<ContinuationProducerProvenance, ProvenanceError> {
        let next_index = self
            .active_provenance
            .continuation_index
            .checked_add(1)
            .filter(|idx| *idx <= MAX_CONTINUATIONS)
            .ok_or_else(|| {
                ProvenanceError::LimitExhausted(format!(
                    "continuation hard cap {MAX_CONTINUATIONS} exhausted"
                ))
            })?;

        let candidate = ContinuationProducerProvenance {
            continuation_index: next_index,
            child_session_id: next_child_session_id.into(),
            launch_generation: next_launch_generation.into(),
            producer_configuration_digest: Some(to_configuration_digest.into()),
            failover_grant_id: Some(failover_grant_id.into()),
        };
        candidate.validate()?;

        if candidate.child_session_id == self.active_provenance.child_session_id
            || self
                .fenced_session_ids
                .contains(&candidate.child_session_id)
        {
            return Err(ProvenanceError::Conflict(
                "failover rotation must allocate a fresh distinct childSessionId".into(),
            ));
        }
        if candidate.launch_generation == self.active_provenance.launch_generation
            || self
                .fenced_launch_generations
                .contains(&candidate.launch_generation)
        {
            return Err(ProvenanceError::Conflict(
                "failover rotation must allocate a fresh distinct launchGeneration".into(),
            ));
        }

        let previous = std::mem::replace(&mut self.active_provenance, candidate);
        self.fenced_session_ids.insert(previous.child_session_id);
        self.fenced_launch_generations
            .insert(previous.launch_generation);
        Ok(self.active_provenance.clone())
    }

    pub(crate) fn resume_active_slot(
        &mut self,
        new_launch_generation: impl Into<String>,
    ) -> Result<ContinuationProducerProvenance, ProvenanceError> {
        let next_generation = new_launch_generation.into();
        validate_digest(&next_generation, "launchGeneration")?;
        if next_generation == self.active_provenance.launch_generation
            || self.fenced_launch_generations.contains(&next_generation)
        {
            return Err(ProvenanceError::Conflict(
                "exact resume must allocate a fresh distinct launchGeneration".into(),
            ));
        }
        let prior_generation = std::mem::replace(
            &mut self.active_provenance.launch_generation,
            next_generation,
        );
        self.fenced_launch_generations.insert(prior_generation);
        Ok(self.active_provenance.clone())
    }

    pub(crate) fn verify_active_producer(
        &self,
        producer: &ContinuationProducerProvenance,
        sidecar_generation: &str,
    ) -> Result<(), ProvenanceError> {
        producer.validate()?;
        validate_digest(sidecar_generation, "sidecarGeneration")?;
        if sidecar_generation != self.sidecar_generation {
            return Err(ProvenanceError::FencedPredecessor(
                "sidecarGeneration does not match active runtime".into(),
            ));
        }
        if producer.continuation_index < self.active_provenance.continuation_index
            || self.fenced_session_ids.contains(&producer.child_session_id)
            || self
                .fenced_launch_generations
                .contains(&producer.launch_generation)
        {
            return Err(ProvenanceError::FencedPredecessor(format!(
                "predecessor continuation {} / session {} is permanently fenced",
                producer.continuation_index, producer.child_session_id
            )));
        }
        if producer != &self.active_provenance {
            return Err(ProvenanceError::FencedPredecessor(
                "caller provenance does not match active continuation slot".into(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn validate_id(value: &str, field: &str) -> Result<(), ProvenanceError> {
    if value.is_empty() || value.len() > MAX_ID_LEN {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} must be 1..={MAX_ID_LEN} ASCII bytes"
        )));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} contains disallowed characters"
        )));
    }
    Ok(())
}

pub(crate) fn validate_digest(value: &str, field: &str) -> Result<(), ProvenanceError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} must be 64 lowercase hex characters"
        )));
    }
    Ok(())
}

pub(crate) fn validate_text(
    value: &str,
    min: usize,
    max: usize,
    field: &str,
) -> Result<(), ProvenanceError> {
    if value.len() < min || value.len() > max {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} length {} outside {min}..={max}",
            value.len()
        )));
    }
    Ok(())
}

pub(crate) fn validate_root_relative_path(path: &str, field: &str) -> Result<(), ProvenanceError> {
    validate_text(path, 1, 2048, field)?;
    let has_drive = path.as_bytes().get(1) == Some(&b':')
        && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
    if path.contains(['\\', '\0'])
        || has_drive
        || !path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
    {
        return Err(ProvenanceError::InvalidInput(format!(
            "{field} must be a normalized root-relative path"
        )));
    }
    Ok(())
}

pub(crate) fn domain_digest<T: Serialize>(
    domain: &str,
    value: &T,
) -> Result<(String, usize), ProvenanceError> {
    let canonical = canonical_json_bytes(value)
        .map_err(|err| ProvenanceError::InvalidInput(format!("canonical JSON error: {err:?}")))?;
    let mut payload = Vec::with_capacity(domain.len() + 1 + canonical.len());
    payload.extend_from_slice(domain.as_bytes());
    payload.push(b'\n');
    payload.extend_from_slice(&canonical);
    Ok((sha256_hex(&payload), canonical.len()))
}
