//! Offline/private gated cross-tool orchestrator failover engine (ADR 0160 / #3881).
//!
//! Extends ADR 0146's bounded continuation contract with direct-cap dispatch
//! pausing, canonical digest-bound `FailoverGrantV1` admission, `#3533`-qualified
//! `DestinationReceiptV1` verification, acyclic tool-switch loop prevention,
//! pre-reservation idempotency reset, and stricter no-auto-attach restart
//! recovery. Exposes no live HTTP routes and grants no automatic dispatch
//! authority.
#![allow(dead_code)]

use super::handover::{validate_id, ContinuationHandoverV1, HandoverAuthor, HandoverSourceKind};
use super::state_machine::LogicalAttemptIdentity;
use super::{
    ContinuationError, DEFAULT_CAP_FRESHNESS_SECONDS, FAILOVER_GRANT_DIGEST_DOMAIN,
    FAILOVER_GRANT_SCHEMA_VERSION, HARD_MAX_CONTINUATIONS, HARD_MAX_FAILOVER_TRANSFERS,
    MAX_FAILOVER_GRANT_CANONICAL_BYTES, MAX_GRANT_TTL_SECONDS, MAX_HANDOVER_ENVELOPE_BYTES,
    MAX_LIVE_CHILD_CEILING, MIN_LIVE_CHILD_CEILING,
};
use crate::capacity_state::CapacityState;
use crate::providers::ProviderEffectiveState;
use crate::session_types::UsageLimitEvidenceSource;
use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

const CAP_EVIDENCE_DIGEST_DOMAIN: &str = "orkworks.failover-cap-evidence.v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailoverError {
    PayloadTooLarge(&'static str),
    Invalid(&'static str),
    Unauthorized(&'static str),
    Conflict(&'static str),
    GrantRevokedOrDigestMismatch(&'static str),
    DestinationUnavailableOrCapped(&'static str),
    LoopOrBudgetExhausted(&'static str),
    OwnershipConflict(&'static str),
    PlanRevokedOrCancelled,
    CapacityExhausted,
    AdapterNotQualified,
    PredecessorResumeForbidden,
    ReceiptTimeout,
    LateReceiptRejected,
}

impl FailoverError {
    pub(crate) fn status_code(&self) -> u16 {
        match self {
            Self::PayloadTooLarge(_) => 413,
            Self::Invalid(_) => 400,
            Self::Unauthorized(_) => 401,
            Self::Conflict(_)
            | Self::GrantRevokedOrDigestMismatch(_)
            | Self::DestinationUnavailableOrCapped(_)
            | Self::LoopOrBudgetExhausted(_)
            | Self::OwnershipConflict(_)
            | Self::PlanRevokedOrCancelled
            | Self::CapacityExhausted
            | Self::AdapterNotQualified
            | Self::PredecessorResumeForbidden
            | Self::ReceiptTimeout
            | Self::LateReceiptRejected => 409,
        }
    }
}

impl fmt::Display for FailoverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge(detail) => write!(f, "payload too large: {detail}"),
            Self::Invalid(detail) => write!(f, "invalid failover input: {detail}"),
            Self::Unauthorized(detail) => write!(f, "unauthorized failover caller: {detail}"),
            Self::Conflict(detail) => write!(f, "failover conflict: {detail}"),
            Self::GrantRevokedOrDigestMismatch(detail) => {
                write!(f, "failover grant revoked or digest mismatch: {detail}")
            }
            Self::DestinationUnavailableOrCapped(detail) => {
                write!(f, "destination unavailable or capped: {detail}")
            }
            Self::LoopOrBudgetExhausted(detail) => {
                write!(f, "failover loop or budget exhausted: {detail}")
            }
            Self::OwnershipConflict(detail) => write!(f, "ownership conflict: {detail}"),
            Self::PlanRevokedOrCancelled => write!(f, "plan grant revoked or run cancelled"),
            Self::CapacityExhausted => write!(f, "live-child capacity exhausted"),
            Self::AdapterNotQualified => {
                write!(f, "destination adapter not qualified under #740/#3533")
            }
            Self::PredecessorResumeForbidden => {
                write!(f, "predecessor resume permanently forbidden")
            }
            Self::ReceiptTimeout => write!(f, "destination handover receipt timed out"),
            Self::LateReceiptRejected => {
                write!(f, "late destination receipt rejected for blocked slot")
            }
        }
    }
}

impl std::error::Error for FailoverError {}

impl From<ContinuationError> for FailoverError {
    fn from(value: ContinuationError) -> Self {
        match value {
            ContinuationError::PayloadTooLarge(msg) => Self::PayloadTooLarge(msg),
            ContinuationError::Invalid(msg) => Self::Invalid(msg),
            ContinuationError::Unauthorized(msg) => Self::Unauthorized(msg),
            ContinuationError::Conflict(msg) => Self::Conflict(msg),
            ContinuationError::ContinuationCapExhausted => {
                Self::LoopOrBudgetExhausted("continuation cap exhausted")
            }
            ContinuationError::CapacityExhausted => Self::CapacityExhausted,
            ContinuationError::PlanRevokedOrCancelled => Self::PlanRevokedOrCancelled,
            ContinuationError::AdapterNotQualifiedForAuto => Self::AdapterNotQualified,
            ContinuationError::PredecessorResumeForbidden => Self::PredecessorResumeForbidden,
        }
    }
}

/// Eagerly captured own-session cap provenance recorded on PTY scan or terminal exit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EagerCapProvenance {
    pub child_session_id: String,
    pub latched_at_unix_secs: u64,
    pub launch_generation: u64,
    pub source: UsageLimitEvidenceSource,
    pub matched_pattern: String,
    pub session_only_latch: bool,
}

/// Direct `CapacityState` + provenance input evaluated by the cap classifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CapObservationInput {
    pub capacity_state: CapacityState,
    pub usage_limit_inherited: bool,
    pub provenance: Option<EagerCapProvenance>,
    pub active_child_session_id: String,
    pub active_launch_generation: u64,
    pub now_unix_secs: u64,
    pub freshness_window_secs: u64,
}

impl CapObservationInput {
    pub(crate) fn with_default_freshness(
        capacity_state: CapacityState,
        usage_limit_inherited: bool,
        provenance: Option<EagerCapProvenance>,
        active_child_session_id: impl Into<String>,
        active_launch_generation: u64,
        now_unix_secs: u64,
    ) -> Self {
        Self {
            capacity_state,
            usage_limit_inherited,
            provenance,
            active_child_session_id: active_child_session_id.into(),
            active_launch_generation,
            now_unix_secs,
            freshness_window_secs: DEFAULT_CAP_FRESHNESS_SECONDS,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CapClassification {
    None,
    IgnoredInheritedOrAdvisory,
    IgnoredPendingOrStale,
    SessionOnlyManualReview { cap_evidence_digest: String },
    DirectBroadCap { cap_evidence_digest: String },
}

/// Classifies direct own-session cap evidence strictly from `CapacityState` and eager provenance.
pub(crate) fn classify_cap_evidence(input: &CapObservationInput) -> CapClassification {
    if input.usage_limit_inherited {
        return CapClassification::IgnoredInheritedOrAdvisory;
    }
    if input.capacity_state.capacity_check_pending
        || input.capacity_state.resume_scan_origin.is_some()
    {
        return CapClassification::IgnoredPendingOrStale;
    }
    if !input.capacity_state.at_usage_limit_latched {
        return CapClassification::None;
    }
    let Some(provenance) = input.provenance.as_ref() else {
        return CapClassification::IgnoredPendingOrStale;
    };
    if provenance.child_session_id.trim().is_empty()
        || provenance.child_session_id != input.active_child_session_id
        || provenance.launch_generation != input.active_launch_generation
        || provenance.matched_pattern.trim().is_empty()
        || provenance.latched_at_unix_secs > input.now_unix_secs
        || input
            .now_unix_secs
            .saturating_sub(provenance.latched_at_unix_secs)
            > input.freshness_window_secs
    {
        return CapClassification::IgnoredPendingOrStale;
    }

    let digest = match canonical_json_bytes(provenance) {
        Ok(canonical) => {
            let mut preimage =
                Vec::with_capacity(CAP_EVIDENCE_DIGEST_DOMAIN.len() + 1 + canonical.len());
            preimage.extend_from_slice(CAP_EVIDENCE_DIGEST_DOMAIN.as_bytes());
            preimage.push(b'\n');
            preimage.extend_from_slice(&canonical);
            sha256_hex(&preimage)
        }
        Err(_) => return CapClassification::IgnoredPendingOrStale,
    };

    if input.capacity_state.session_only_latch || provenance.session_only_latch {
        CapClassification::SessionOnlyManualReview {
            cap_evidence_digest: digest,
        }
    } else {
        CapClassification::DirectBroadCap {
            cap_evidence_digest: digest,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverGrantUnsigned {
    pub schema_version: u8,
    pub grant_id: String,
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u32,
    pub task_id: String,
    pub reservation_id: String,
    pub assignment_task_version: u64,
    pub sidecar_generation: u64,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
    pub source_continuation_index: u8,
    pub source_child_session_id: String,
    pub source_launch_generation: u64,
    pub source_harness_id: String,
    pub source_configuration_digest: String,
    pub destination_harness_id: String,
    pub destination_configuration_digest: String,
    pub reviewed_handover_id: String,
    pub reviewed_handover_digest: String,
    pub allow_session_only_failover: bool,
    pub remaining_continuation_budget: u8,
    pub remaining_retry_limit: u8,
    pub plan_max_failover_transfers: u8,
    pub issued_at_unix_secs: u64,
    pub expires_at_unix_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverGrantV1 {
    pub schema_version: u8,
    pub grant_id: String,
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u32,
    pub task_id: String,
    pub reservation_id: String,
    pub assignment_task_version: u64,
    pub sidecar_generation: u64,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
    pub source_continuation_index: u8,
    pub source_child_session_id: String,
    pub source_launch_generation: u64,
    pub source_harness_id: String,
    pub source_configuration_digest: String,
    pub destination_harness_id: String,
    pub destination_configuration_digest: String,
    pub reviewed_handover_id: String,
    pub reviewed_handover_digest: String,
    pub allow_session_only_failover: bool,
    pub remaining_continuation_budget: u8,
    pub remaining_retry_limit: u8,
    pub plan_max_failover_transfers: u8,
    pub issued_at_unix_secs: u64,
    pub expires_at_unix_secs: u64,
    pub grant_digest: String,
}

impl FailoverGrantV1 {
    pub(crate) fn seal(unsigned: FailoverGrantUnsigned) -> Result<Self, FailoverError> {
        validate_unsigned_grant(&unsigned)?;
        let digest = compute_grant_digest(&unsigned)?;
        let sealed = Self {
            schema_version: unsigned.schema_version,
            grant_id: unsigned.grant_id,
            workspace_id: unsigned.workspace_id,
            run_id: unsigned.run_id,
            plan_id: unsigned.plan_id,
            plan_revision: unsigned.plan_revision,
            task_id: unsigned.task_id,
            reservation_id: unsigned.reservation_id,
            assignment_task_version: unsigned.assignment_task_version,
            sidecar_generation: unsigned.sidecar_generation,
            repository_binding_digest: unsigned.repository_binding_digest,
            source_worktree_binding_digest: unsigned.source_worktree_binding_digest,
            source_continuation_index: unsigned.source_continuation_index,
            source_child_session_id: unsigned.source_child_session_id,
            source_launch_generation: unsigned.source_launch_generation,
            source_harness_id: unsigned.source_harness_id,
            source_configuration_digest: unsigned.source_configuration_digest,
            destination_harness_id: unsigned.destination_harness_id,
            destination_configuration_digest: unsigned.destination_configuration_digest,
            reviewed_handover_id: unsigned.reviewed_handover_id,
            reviewed_handover_digest: unsigned.reviewed_handover_digest,
            allow_session_only_failover: unsigned.allow_session_only_failover,
            remaining_continuation_budget: unsigned.remaining_continuation_budget,
            remaining_retry_limit: unsigned.remaining_retry_limit,
            plan_max_failover_transfers: unsigned.plan_max_failover_transfers,
            issued_at_unix_secs: unsigned.issued_at_unix_secs,
            expires_at_unix_secs: unsigned.expires_at_unix_secs,
            grant_digest: digest,
        };
        sealed.verify_canonical_bounds()?;
        Ok(sealed)
    }

    pub(crate) fn unsigned(&self) -> FailoverGrantUnsigned {
        FailoverGrantUnsigned {
            schema_version: self.schema_version,
            grant_id: self.grant_id.clone(),
            workspace_id: self.workspace_id.clone(),
            run_id: self.run_id.clone(),
            plan_id: self.plan_id.clone(),
            plan_revision: self.plan_revision,
            task_id: self.task_id.clone(),
            reservation_id: self.reservation_id.clone(),
            assignment_task_version: self.assignment_task_version,
            sidecar_generation: self.sidecar_generation,
            repository_binding_digest: self.repository_binding_digest.clone(),
            source_worktree_binding_digest: self.source_worktree_binding_digest.clone(),
            source_continuation_index: self.source_continuation_index,
            source_child_session_id: self.source_child_session_id.clone(),
            source_launch_generation: self.source_launch_generation,
            source_harness_id: self.source_harness_id.clone(),
            source_configuration_digest: self.source_configuration_digest.clone(),
            destination_harness_id: self.destination_harness_id.clone(),
            destination_configuration_digest: self.destination_configuration_digest.clone(),
            reviewed_handover_id: self.reviewed_handover_id.clone(),
            reviewed_handover_digest: self.reviewed_handover_digest.clone(),
            allow_session_only_failover: self.allow_session_only_failover,
            remaining_continuation_budget: self.remaining_continuation_budget,
            remaining_retry_limit: self.remaining_retry_limit,
            plan_max_failover_transfers: self.plan_max_failover_transfers,
            issued_at_unix_secs: self.issued_at_unix_secs,
            expires_at_unix_secs: self.expires_at_unix_secs,
        }
    }

    pub(crate) fn verify_digest(&self) -> Result<(), FailoverError> {
        let unsigned = self.unsigned();
        validate_unsigned_grant(&unsigned)?;
        validate_hex_digest(&self.grant_digest)?;
        self.verify_canonical_bounds()?;
        let expected = compute_grant_digest(&unsigned)?;
        if self.grant_digest != expected {
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "grantDigest mismatch",
            ));
        }
        Ok(())
    }

    fn verify_canonical_bounds(&self) -> Result<(), FailoverError> {
        let bytes = canonical_json_bytes(self)
            .map_err(|_| FailoverError::Invalid("failed to canonicalize FailoverGrantV1"))?;
        if bytes.len() > MAX_FAILOVER_GRANT_CANONICAL_BYTES {
            return Err(FailoverError::PayloadTooLarge(
                "FailoverGrantV1 canonical JSON exceeds 4 KiB",
            ));
        }
        Ok(())
    }
}

fn compute_grant_digest(unsigned: &FailoverGrantUnsigned) -> Result<String, FailoverError> {
    let canonical = canonical_json_bytes(unsigned)
        .map_err(|_| FailoverError::Invalid("failed to canonicalize unsigned FailoverGrantV1"))?;
    let mut preimage = Vec::with_capacity(FAILOVER_GRANT_DIGEST_DOMAIN.len() + 1 + canonical.len());
    preimage.extend_from_slice(FAILOVER_GRANT_DIGEST_DOMAIN.as_bytes());
    preimage.push(b'\n');
    preimage.extend_from_slice(&canonical);
    Ok(sha256_hex(&preimage))
}

fn validate_hex_digest(value: &str) -> Result<(), FailoverError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(FailoverError::Invalid(
            "expected 64 lowercase hex digest characters",
        ));
    }
    Ok(())
}

fn validate_unsigned_grant(g: &FailoverGrantUnsigned) -> Result<(), FailoverError> {
    if g.schema_version != FAILOVER_GRANT_SCHEMA_VERSION {
        return Err(FailoverError::Invalid(
            "FailoverGrantV1 requires schemaVersion 1",
        ));
    }
    validate_id(&g.grant_id, "grantId")?;
    validate_id(&g.workspace_id, "workspaceId")?;
    validate_id(&g.run_id, "runId")?;
    validate_id(&g.plan_id, "planId")?;
    validate_id(&g.task_id, "taskId")?;
    validate_id(&g.reservation_id, "reservationId")?;
    validate_id(&g.source_child_session_id, "sourceChildSessionId")?;
    validate_id(&g.source_harness_id, "sourceHarnessId")?;
    validate_id(&g.destination_harness_id, "destinationHarnessId")?;
    validate_id(&g.reviewed_handover_id, "reviewedHandoverId")?;
    validate_hex_digest(&g.repository_binding_digest)?;
    validate_hex_digest(&g.source_worktree_binding_digest)?;
    validate_hex_digest(&g.source_configuration_digest)?;
    validate_hex_digest(&g.destination_configuration_digest)?;
    validate_hex_digest(&g.reviewed_handover_digest)?;

    if g.source_harness_id == g.destination_harness_id {
        return Err(FailoverError::Invalid(
            "cross-tool failover requires distinct source and destination harnesses",
        ));
    }
    if g.source_continuation_index >= HARD_MAX_CONTINUATIONS {
        return Err(FailoverError::LoopOrBudgetExhausted(
            "sourceContinuationIndex reaches hard continuation ceiling",
        ));
    }
    if g.remaining_continuation_budget == 0
        || g.remaining_continuation_budget > HARD_MAX_CONTINUATIONS
    {
        return Err(FailoverError::Invalid(
            "remainingContinuationBudget must be in 1..=4",
        ));
    }
    if g.remaining_retry_limit != 0 {
        return Err(FailoverError::Invalid(
            "implicit retries are forbidden; remainingRetryLimit must be 0",
        ));
    }
    if g.plan_max_failover_transfers == 0
        || g.plan_max_failover_transfers > HARD_MAX_FAILOVER_TRANSFERS
    {
        return Err(FailoverError::Invalid(
            "planMaxFailoverTransfers must be in 1..=2",
        ));
    }
    if g.expires_at_unix_secs <= g.issued_at_unix_secs
        || g.expires_at_unix_secs - g.issued_at_unix_secs > MAX_GRANT_TTL_SECONDS
    {
        return Err(FailoverError::Invalid(
            "grant TTL must be positive and at most 60 minutes",
        ));
    }
    Ok(())
}

/// Immutable record of an authorized cross-tool configuration transition on a successor slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConfigurationTransition {
    pub from_harness_id: String,
    pub to_harness_id: String,
    pub from_configuration_digest: String,
    pub to_configuration_digest: String,
    pub failover_grant_id: String,
    pub grant_digest: String,
    pub cap_evidence_digest: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FailoverBlockReason {
    PlanRevokedOrCancelled,
    GrantRevokedOrDigestMismatch,
    DestinationUnavailableOrCapped,
    LoopOrBudgetExhausted,
    OwnershipConflict,
    FailoverReceiptTimeout,
    DestinationDeliveryFailed,
    InterruptedFailoverRecovery,
    CapacityExhausted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum FailoverSlotState {
    Active,
    PausedOnCap {
        session_only: bool,
        cap_evidence_digest: String,
    },
    HandoverCommitted,
    Quiescing,
    FailoverReserved,
    AwaitingDestinationReceipt {
        receipt_deadline_unix_secs: u64,
    },
    SuccessorActive,
    Blocked {
        reason: FailoverBlockReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FailoverOperation {
    PauseOnCap,
    CommitFailoverHandover,
    ReserveFailover,
    ConfirmDestinationReceipt,
}

/// Strictly keyed on `(reservationId, continuationIndex, FailoverOperation)`.
/// `request_fingerprint` lives in the stored value so differing payloads fail with 409.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverIdempotencyKey {
    pub reservation_id: String,
    pub continuation_index: u8,
    pub operation: FailoverOperation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverReceipt {
    pub operation: FailoverOperation,
    pub reservation_id: String,
    pub continuation_index: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap_evidence_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handover_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handover_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continuation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_harness_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredFailoverIdempotency {
    request_fingerprint: String,
    receipt: FailoverReceipt,
}

/// Per-slot session state tracking per-slot harness/configuration provenance and fencing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverSlotSession {
    pub continuation_index: u8,
    pub continuation_id: String,
    pub child_session_id: String,
    pub launch_generation: u64,
    pub sidecar_generation: u64,
    pub harness_id: String,
    pub configuration_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_failover_grant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition: Option<ConfigurationTransition>,
    pub capabilities_active: bool,
    pub terminal_exit_observed: bool,
    pub resume_forbidden: bool,
}

/// Durable reservation committed before destination PTY spawn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PendingFailoverReservation {
    pub reservation_id: String,
    pub source_continuation_index: u8,
    pub target_continuation_index: u8,
    pub continuation_id: String,
    pub handover_id: String,
    pub handover_digest: String,
    pub grant_id: String,
    pub grant_digest: String,
    pub transition: ConfigurationTransition,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached_child_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached_launch_generation: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeliveryChannelKind {
    QualifiedAdapterReceipt,
    PtyPasteUnverified,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DestinationReceiptV1 {
    pub reservation_id: String,
    pub continuation_index: u8,
    pub continuation_id: String,
    pub child_session_id: String,
    pub launch_generation: u64,
    pub handover_id: String,
    pub handover_digest: String,
    pub destination_harness_id: String,
    pub destination_configuration_digest: String,
    pub channel_kind: DeliveryChannelKind,
    pub received_at_unix_secs: u64,
}

/// Serialized context rechecked atomically before reserving failover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FailoverRecheckContext {
    pub workspace_id: String,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
    pub plan_grant_active: bool,
    pub run_cancelled: bool,
    pub task_failed_or_blocked: bool,
    pub current_task_version: u64,
    pub sidecar_generation: u64,
    pub live_child_ceiling: usize,
    pub other_live_children_and_reservations: usize,
    pub now_unix_secs: u64,
    pub destination_enabled_and_detected: bool,
    pub destination_provider_state: ProviderEffectiveState,
    pub destination_capacity_check_pending: bool,
    pub destination_adapter_qualified_3533: bool,
    pub destination_permissions: BTreeSet<String>,
    pub approved_role_permissions: BTreeSet<String>,
    pub forwarded_source_credentials: Vec<String>,
    pub competing_live_session_or_cleanup: bool,
    pub expected_branch_and_head_match: bool,
}

/// Serializable invariant attempt identity mirroring `LogicalAttemptIdentity`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverAttemptIdentity {
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u32,
    pub task_id: String,
    pub reservation_id: String,
    pub assignment_task_version: u64,
    pub initial_configuration_digest: String,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
}

impl From<LogicalAttemptIdentity> for FailoverAttemptIdentity {
    fn from(value: LogicalAttemptIdentity) -> Self {
        Self {
            workspace_id: value.workspace_id,
            run_id: value.run_id,
            plan_id: value.plan_id,
            plan_revision: value.plan_revision,
            task_id: value.task_id,
            reservation_id: value.reservation_id,
            assignment_task_version: value.assignment_task_version,
            initial_configuration_digest: value.configuration_digest,
            repository_binding_digest: value.repository_binding_digest,
            source_worktree_binding_digest: value.source_worktree_binding_digest,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverAuditEntry {
    pub sequence: u64,
    pub continuation_index: u8,
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Complete durable state machine for gated cross-tool orchestrator failover (ADR 0160).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FailoverStateMachine {
    identity: FailoverAttemptIdentity,
    plan_max_failover_transfers: u8,
    voluntary_continuation_enabled: bool,
    remaining_continuation_budget: u8,
    remaining_retry_limit: u8,
    failover_count: u8,
    mixed_tool_failover: bool,
    state: FailoverSlotState,
    current_index: u8,
    sessions: Vec<FailoverSlotSession>,
    visited_harnesses: BTreeSet<String>,
    active_cap_evidence_digest: Option<String>,
    active_cap_session_only: bool,
    committed_handovers: Vec<ContinuationHandoverV1>,
    pending_handover: Option<ContinuationHandoverV1>,
    pending_reservation: Option<PendingFailoverReservation>,
    retained_blocked_reservations: Vec<PendingFailoverReservation>,
    unverified_destination_termination_required: bool,
    revoked_grant_ids: BTreeSet<String>,
    consumed_grant_ids: BTreeSet<String>,
    registered_unconsumed_grant_ids: BTreeSet<String>,
    pending_path_backed_candidates: BTreeMap<String, u8>,
    superseded_path_backed_candidates: BTreeSet<String>,
    artifact_only_candidates: BTreeSet<String>,
    idempotency_entries: Vec<(FailoverIdempotencyKey, StoredFailoverIdempotency)>,
    audit_log: Vec<FailoverAuditEntry>,
    dependency_advanced: bool,
}

impl FailoverStateMachine {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        identity: FailoverAttemptIdentity,
        initial_harness_id: String,
        initial_continuation_id: String,
        initial_child_session_id: String,
        sidecar_generation: u64,
        plan_max_failover_transfers: u8,
        configured_continuation_budget: u8,
    ) -> Result<Self, FailoverError> {
        validate_id(&identity.workspace_id, "workspaceId")?;
        validate_id(&identity.run_id, "runId")?;
        validate_id(&identity.plan_id, "planId")?;
        validate_id(&identity.task_id, "taskId")?;
        validate_id(&identity.reservation_id, "reservationId")?;
        validate_hex_digest(&identity.initial_configuration_digest)?;
        validate_hex_digest(&identity.repository_binding_digest)?;
        validate_hex_digest(&identity.source_worktree_binding_digest)?;
        validate_id(&initial_harness_id, "initialHarnessId")?;
        validate_id(&initial_continuation_id, "initialContinuationId")?;
        validate_id(&initial_child_session_id, "initialChildSessionId")?;
        if plan_max_failover_transfers == 0
            || plan_max_failover_transfers > HARD_MAX_FAILOVER_TRANSFERS
        {
            return Err(FailoverError::Invalid(
                "planMaxFailoverTransfers must be in 1..=2",
            ));
        }
        if configured_continuation_budget > HARD_MAX_CONTINUATIONS {
            return Err(FailoverError::Invalid(
                "configured continuation budget exceeds hard cap of 4",
            ));
        }
        // ADR 0160 maxContinuations=0 compatibility: tasks with voluntary continuation
        // disabled still receive an explicit failover slot ceiling bounded by HARD_MAX_CONTINUATIONS,
        // without enabling voluntary same-tool continuations.
        let voluntary_continuation_enabled = configured_continuation_budget > 0;
        let remaining_continuation_budget = if voluntary_continuation_enabled {
            configured_continuation_budget.min(HARD_MAX_CONTINUATIONS)
        } else {
            plan_max_failover_transfers.min(HARD_MAX_CONTINUATIONS)
        };
        let initial_session = FailoverSlotSession {
            continuation_index: 0,
            continuation_id: initial_continuation_id,
            child_session_id: initial_child_session_id,
            launch_generation: 1,
            sidecar_generation,
            harness_id: initial_harness_id.clone(),
            configuration_digest: identity.initial_configuration_digest.clone(),
            effective_failover_grant_id: None,
            transition: None,
            capabilities_active: true,
            terminal_exit_observed: false,
            resume_forbidden: false,
        };
        let mut visited_harnesses = BTreeSet::new();
        visited_harnesses.insert(initial_harness_id);
        Ok(Self {
            identity,
            plan_max_failover_transfers,
            voluntary_continuation_enabled,
            remaining_continuation_budget,
            remaining_retry_limit: 0,
            failover_count: 0,
            mixed_tool_failover: false,
            state: FailoverSlotState::Active,
            current_index: 0,
            sessions: vec![initial_session],
            visited_harnesses,
            active_cap_evidence_digest: None,
            active_cap_session_only: false,
            committed_handovers: Vec::new(),
            pending_handover: None,
            pending_reservation: None,
            retained_blocked_reservations: Vec::new(),
            unverified_destination_termination_required: false,
            revoked_grant_ids: BTreeSet::new(),
            consumed_grant_ids: BTreeSet::new(),
            registered_unconsumed_grant_ids: BTreeSet::new(),
            pending_path_backed_candidates: BTreeMap::new(),
            superseded_path_backed_candidates: BTreeSet::new(),
            artifact_only_candidates: BTreeSet::new(),
            idempotency_entries: Vec::new(),
            audit_log: Vec::new(),
            dependency_advanced: false,
        })
    }

    pub(crate) fn identity(&self) -> &FailoverAttemptIdentity {
        &self.identity
    }

    /// Validates post-deserialization structural invariants before allowing state-machine
    /// access on a loaded journal snapshot.
    pub(crate) fn validate_structural_invariants(&self) -> Result<(), &'static str> {
        if self.sessions.is_empty() {
            return Err("failover journal has no sessions");
        }
        if usize::from(self.current_index) >= self.sessions.len() {
            return Err("failover journal currentIndex out of bounds");
        }
        if self.plan_max_failover_transfers == 0
            || self.plan_max_failover_transfers > HARD_MAX_FAILOVER_TRANSFERS
        {
            return Err("failover journal planMaxFailoverTransfers out of bounds");
        }
        if self.sessions.len() > usize::from(HARD_MAX_CONTINUATIONS) + 1 {
            return Err("failover journal session count exceeds hard cap");
        }
        if self.current_index > HARD_MAX_CONTINUATIONS {
            return Err("failover journal currentIndex exceeds hard cap");
        }
        Ok(())
    }

    pub(crate) fn state(&self) -> &FailoverSlotState {
        &self.state
    }

    pub(crate) fn current_index(&self) -> u8 {
        self.current_index
    }

    pub(crate) fn remaining_continuation_budget(&self) -> u8 {
        self.remaining_continuation_budget
    }

    pub(crate) fn remaining_retry_limit(&self) -> u8 {
        self.remaining_retry_limit
    }

    pub(crate) fn failover_count(&self) -> u8 {
        self.failover_count
    }

    pub(crate) fn mixed_tool_failover(&self) -> bool {
        self.mixed_tool_failover
    }

    pub(crate) fn visited_harnesses(&self) -> &BTreeSet<String> {
        &self.visited_harnesses
    }

    pub(crate) fn active_session(&self) -> &FailoverSlotSession {
        &self.sessions[usize::from(self.current_index)]
    }

    pub(crate) fn session_at(&self, index: u8) -> Option<&FailoverSlotSession> {
        self.sessions.get(usize::from(index))
    }

    pub(crate) fn pending_reservation(&self) -> Option<&PendingFailoverReservation> {
        self.pending_reservation.as_ref()
    }

    pub(crate) fn unverified_destination_termination_required(&self) -> bool {
        self.unverified_destination_termination_required
    }

    pub(crate) fn audit_log(&self) -> &[FailoverAuditEntry] {
        &self.audit_log
    }

    pub(crate) fn dependency_advanced(&self) -> bool {
        self.dependency_advanced
    }

    /// Number of live children + unattached reservations currently occupying run capacity.
    pub(crate) fn occupied_capacity_slots(&self) -> usize {
        let live_sessions = self
            .sessions
            .iter()
            .filter(|s| !s.terminal_exit_observed)
            .count();
        let unattached_pending = usize::from(
            self.pending_reservation
                .as_ref()
                .is_some_and(|r| r.attached_child_session_id.is_none()),
        );
        let retained_blocked = self
            .retained_blocked_reservations
            .iter()
            .filter(|r| r.attached_child_session_id.is_none())
            .count();
        live_sessions + unattached_pending + retained_blocked
    }

    pub(crate) fn register_path_backed_candidate(
        &mut self,
        candidate_id: &str,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), FailoverError> {
        let slot = self.validate_active_producer(child_session_id, launch_generation)?;
        self.pending_path_backed_candidates
            .insert(candidate_id.to_owned(), slot);
        Ok(())
    }

    pub(crate) fn register_artifact_only_candidate(
        &mut self,
        candidate_id: &str,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), FailoverError> {
        self.validate_active_producer(child_session_id, launch_generation)?;
        self.artifact_only_candidates
            .insert(candidate_id.to_owned());
        Ok(())
    }

    pub(crate) fn is_path_backed_candidate_superseded(&self, candidate_id: &str) -> bool {
        self.superseded_path_backed_candidates
            .contains(candidate_id)
    }

    pub(crate) fn is_artifact_only_candidate_preserved(&self, candidate_id: &str) -> bool {
        self.artifact_only_candidates.contains(candidate_id)
            && !self
                .superseded_path_backed_candidates
                .contains(candidate_id)
    }

    /// Rejects producer submissions while in `AwaitingDestinationReceipt`, `Blocked`,
    /// or from any fenced predecessor or superseded `launchGeneration`.
    pub(crate) fn validate_active_producer(
        &self,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<u8, FailoverError> {
        if matches!(
            self.state,
            FailoverSlotState::Blocked { .. }
                | FailoverSlotState::AwaitingDestinationReceipt { .. }
                | FailoverSlotState::FailoverReserved
        ) {
            return Err(FailoverError::Unauthorized(
                "producer capabilities are inactive during failover reservation, receipt wait, or blocked recovery",
            ));
        }
        let active = self.active_session();
        if active.child_session_id != child_session_id
            || active.resume_forbidden
            || !active.capabilities_active
            || active.launch_generation != launch_generation
        {
            return Err(FailoverError::Unauthorized(
                "fenced, inactive, or superseded producer cannot submit reports or candidates",
            ));
        }
        Ok(active.continuation_index)
    }

    pub(crate) fn register_unconsumed_grant(&mut self, grant: &FailoverGrantV1) {
        if !self.revoked_grant_ids.contains(&grant.grant_id)
            && !self.consumed_grant_ids.contains(&grant.grant_id)
        {
            self.registered_unconsumed_grant_ids
                .insert(grant.grant_id.clone());
        }
    }

    pub(crate) fn revoke_grant(&mut self, grant_id: &str) {
        self.registered_unconsumed_grant_ids.remove(grant_id);
        self.revoked_grant_ids.insert(grant_id.to_owned());
        self.push_audit("grant_revoked", Some(grant_id.to_owned()));
    }

    pub(crate) fn revoke_all_unconsumed_grants(&mut self, reason: &str) {
        let pending: Vec<String> = self
            .registered_unconsumed_grant_ids
            .iter()
            .cloned()
            .collect();
        self.registered_unconsumed_grant_ids.clear();
        for id in pending {
            self.revoked_grant_ids.insert(id);
        }
        self.push_audit("unconsumed_grants_revoked", Some(reason.to_owned()));
    }

    /// Evaluates direct cap evidence and pauses dispatch (`PausedOnCap`) when direct own-session
    /// evidence is present. Ignores inherited peer hints, pending rechecks, and stale latches.
    pub(crate) fn observe_cap(
        &mut self,
        input: &CapObservationInput,
        plan_grant_active: bool,
        run_cancelled: bool,
    ) -> Result<Option<FailoverReceipt>, FailoverError> {
        // Ignore stale or cross-session cap observations from prior children or superseded generations.
        if input.active_child_session_id != self.active_session().child_session_id
            || input.active_launch_generation != self.active_session().launch_generation
        {
            return Ok(None);
        }
        let classification = classify_cap_evidence(input);
        let (session_only, cap_digest) = match classification {
            CapClassification::None
            | CapClassification::IgnoredInheritedOrAdvisory
            | CapClassification::IgnoredPendingOrStale => return Ok(None),
            CapClassification::SessionOnlyManualReview {
                cap_evidence_digest,
            } => (true, cap_evidence_digest),
            CapClassification::DirectBroadCap {
                cap_evidence_digest,
            } => (false, cap_evidence_digest),
        };

        let idem_key = FailoverIdempotencyKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: self.current_index,
            operation: FailoverOperation::PauseOnCap,
        };
        let fingerprint = sha256_hex(
            format!(
                "pause\n{}\n{}\n{}",
                self.current_index, session_only, cap_digest
            )
            .as_bytes(),
        );
        if let Some(existing) = self.find_idempotency(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(Some(existing.receipt.clone()));
            }
            return Err(FailoverError::Conflict(
                "conflicting PauseOnCap payload for same continuation index",
            ));
        }

        if !matches!(
            self.state,
            FailoverSlotState::Active
                | FailoverSlotState::SuccessorActive
                | FailoverSlotState::HandoverCommitted
                | FailoverSlotState::Quiescing
        ) {
            return Err(FailoverError::Conflict(
                "PauseOnCap not permitted in current failover slot state",
            ));
        }

        if !plan_grant_active || run_cancelled {
            self.block(
                FailoverBlockReason::PlanRevokedOrCancelled,
                "plan_revoked_or_cancelled",
            );
            return Err(FailoverError::PlanRevokedOrCancelled);
        }

        match self.state {
            FailoverSlotState::Active | FailoverSlotState::SuccessorActive => {
                self.active_cap_evidence_digest = Some(cap_digest.clone());
                self.active_cap_session_only = session_only;
                self.state = FailoverSlotState::PausedOnCap {
                    session_only,
                    cap_evidence_digest: cap_digest.clone(),
                };
            }
            FailoverSlotState::HandoverCommitted | FailoverSlotState::Quiescing => {
                // Record direct cap provenance without discarding an already-committed handover.
                self.active_cap_evidence_digest = Some(cap_digest.clone());
                self.active_cap_session_only = session_only;
            }
            _ => unreachable!("checked eligible states above"),
        }

        let receipt = FailoverReceipt {
            operation: FailoverOperation::PauseOnCap,
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: self.current_index,
            cap_evidence_digest: Some(cap_digest.clone()),
            handover_id: None,
            handover_digest: None,
            grant_id: None,
            continuation_id: None,
            destination_harness_id: None,
        };
        self.insert_idempotency(idem_key, fingerprint, receipt.clone());
        self.push_audit(
            if session_only {
                "paused_on_session_only_cap"
            } else {
                "paused_on_direct_cap"
            },
            Some(cap_digest),
        );
        Ok(Some(receipt))
    }

    /// Records observed predecessor terminal exit and atomic capability revocation for the
    /// exact active `(child_session_id, launch_generation)`.
    /// Safe in `Active`, `SuccessorActive`, `PausedOnCap`, `HandoverCommitted`, or `Blocked`
    /// (allowing a still-running source child to release live-child capacity occupancy after
    /// `PlanRevokedOrCancelled` without unblocking the attempt or restoring capabilities).
    pub(crate) fn record_predecessor_exit_and_revoke(
        &mut self,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), FailoverError> {
        if !matches!(
            self.state,
            FailoverSlotState::Active
                | FailoverSlotState::SuccessorActive
                | FailoverSlotState::PausedOnCap { .. }
                | FailoverSlotState::HandoverCommitted
                | FailoverSlotState::Blocked { .. }
        ) {
            return Err(FailoverError::Conflict(
                "predecessor exit observation not permitted in current failover slot state",
            ));
        }
        let idx = usize::from(self.current_index);
        if self.sessions[idx].child_session_id != child_session_id
            || self.sessions[idx].launch_generation != launch_generation
        {
            return Err(FailoverError::Conflict(
                "stale or mismatched childSessionId/launchGeneration in predecessor exit",
            ));
        }
        self.sessions[idx].terminal_exit_observed = true;
        self.sessions[idx].capabilities_active = false;
        if self.state == FailoverSlotState::HandoverCommitted {
            self.state = FailoverSlotState::Quiescing;
        }
        self.push_audit(
            "predecessor_exit_and_revoked",
            Some(child_session_id.to_owned()),
        );
        Ok(())
    }

    /// Records observed terminal exit for an exact retained destination session while the attempt
    /// is `Blocked` (for example after `FailoverReceiptTimeout` or `InterruptedFailoverRecovery`).
    /// Releases live-child capacity occupancy once observed without unblocking the attempt,
    /// lifting predecessor fencing, or accepting late destination receipts.
    pub(crate) fn record_blocked_destination_exit(
        &mut self,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), FailoverError> {
        if !matches!(self.state, FailoverSlotState::Blocked { .. }) {
            return Err(FailoverError::Conflict(
                "blocked destination exit accounting requires blocked failover state",
            ));
        }
        let matches_retained = self.retained_blocked_reservations.iter().any(|r| {
            r.attached_child_session_id.as_deref() == Some(child_session_id)
                && r.attached_launch_generation == Some(launch_generation)
        });
        if !matches_retained {
            return Err(FailoverError::Conflict(
                "childSessionId/launchGeneration does not match any retained blocked destination",
            ));
        }
        let Some(session) = self.sessions.iter_mut().find(|s| {
            s.child_session_id == child_session_id && s.launch_generation == launch_generation
        }) else {
            return Err(FailoverError::Conflict(
                "retained blocked destination session not found",
            ));
        };
        session.terminal_exit_observed = true;
        session.capabilities_active = false;
        let any_unexited_retained = self.retained_blocked_reservations.iter().any(|r| {
            r.attached_child_session_id
                .as_deref()
                .zip(r.attached_launch_generation)
                .is_some_and(|(cid, gen)| {
                    self.sessions.iter().any(|s| {
                        s.child_session_id == cid
                            && s.launch_generation == gen
                            && !s.terminal_exit_observed
                    })
                })
        });
        if !any_unexited_retained {
            self.unverified_destination_termination_required = false;
        }
        self.push_audit(
            "blocked_destination_exit_observed",
            Some(child_session_id.to_owned()),
        );
        Ok(())
    }

    /// Commits a bounded, canonical `ContinuationHandoverV1` bound to the active slot's
    /// current `configuration_digest`. Transitions directly to `Quiescing` if the capped
    /// predecessor already exited (preventing deadlock on immediate quota exit).
    pub(crate) fn commit_failover_handover(
        &mut self,
        author: HandoverAuthor,
        envelope_bytes: &[u8],
        expected_task_version: u64,
        current_task_version: u64,
    ) -> Result<FailoverReceipt, FailoverError> {
        if envelope_bytes.len() > MAX_HANDOVER_ENVELOPE_BYTES {
            return Err(FailoverError::PayloadTooLarge(
                "handover submission envelope exceeds 16 KiB",
            ));
        }
        // Bind UserUi idempotency lookup to the envelope's original predecessorContinuationIndex
        // so exact UI retries still return their stored durable receipt after current_index
        // advances (while Child callers remain bound to the active unfenced slot).
        let lookup_continuation_index = match author {
            HandoverAuthor::User => envelope_predecessor_continuation_index(envelope_bytes)
                .unwrap_or(self.current_index),
            HandoverAuthor::Child => self.current_index,
        };
        let idem_key = FailoverIdempotencyKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: lookup_continuation_index,
            operation: FailoverOperation::CommitFailoverHandover,
        };
        let author_tag = match author {
            HandoverAuthor::Child => b"child\n" as &[u8],
            HandoverAuthor::User => b"user\n" as &[u8],
        };
        let mut preimage = Vec::with_capacity(author_tag.len() + envelope_bytes.len());
        preimage.extend_from_slice(author_tag);
        preimage.extend_from_slice(envelope_bytes);
        let fingerprint = sha256_hex(&preimage);
        if let Some(existing) = self.find_idempotency(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(existing.receipt.clone());
            }
            return Err(FailoverError::Conflict(
                "conflicting CommitFailoverHandover payload for same continuation index",
            ));
        }

        if expected_task_version != current_task_version {
            return Err(FailoverError::Conflict("stale expectedTaskVersion"));
        }
        if !matches!(self.state, FailoverSlotState::PausedOnCap { .. }) {
            return Err(FailoverError::Conflict(
                "CommitFailoverHandover requires paused_on_cap state",
            ));
        }
        if author == HandoverAuthor::Child
            && (!self.active_session().capabilities_active
                || self.active_session().terminal_exit_observed)
        {
            return Err(FailoverError::Unauthorized(
                "exited or revoked child cannot commit failover handover; UserUi required",
            ));
        }

        let handover = ContinuationHandoverV1::seal_from_envelope(envelope_bytes, author)?;
        if handover.source_kind != HandoverSourceKind::OrchestratedChild {
            return Err(FailoverError::Conflict(
                "orchestrated failover requires orchestrated_child sourceKind",
            ));
        }
        self.verify_handover_binding(&handover)?;

        let receipt = FailoverReceipt {
            operation: FailoverOperation::CommitFailoverHandover,
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: self.current_index,
            cap_evidence_digest: self.active_cap_evidence_digest.clone(),
            handover_id: Some(handover.handover_id.clone()),
            handover_digest: Some(handover.content_digest.clone()),
            grant_id: None,
            continuation_id: None,
            destination_harness_id: None,
        };
        let already_quiesced = self.active_session().terminal_exit_observed
            && !self.active_session().capabilities_active;
        self.committed_handovers.push(handover.clone());
        self.pending_handover = Some(handover);
        self.state = if already_quiesced {
            FailoverSlotState::Quiescing
        } else {
            FailoverSlotState::HandoverCommitted
        };
        self.insert_idempotency(idem_key, fingerprint, receipt.clone());
        self.push_audit(
            "failover_handover_committed",
            receipt.handover_digest.clone(),
        );
        Ok(receipt)
    }

    /// Cancels failover before permanent fencing (`FailoverReserved`) while the active child
    /// is still live, returning slot `k` to `Active` / `SuccessorActive` and atomically clearing
    /// unconsumed pre-reservation `PauseOnCap` and `CommitFailoverHandover` idempotency entries
    /// while keeping audit history. Already-exited/quiesced children must use `authorize_exact_resume`.
    pub(crate) fn cancel_pre_reservation_failover(&mut self) -> Result<(), FailoverError> {
        if !matches!(
            self.state,
            FailoverSlotState::PausedOnCap { .. } | FailoverSlotState::HandoverCommitted
        ) {
            return Err(FailoverError::Conflict(
                "can only cancel failover from paused_on_cap or handover_committed while child is live",
            ));
        }
        if self.active_session().terminal_exit_observed
            || !self.active_session().capabilities_active
        {
            return Err(FailoverError::Conflict(
                "exited or revoked child cannot cancel back to active; exact native resume required",
            ));
        }
        self.clear_pre_reservation_state("operator_cancelled_pre_reservation");
        Ok(())
    }

    /// Permits exact native resume ONLY before `FailoverReserved` (never for fenced predecessors),
    /// rechecking run/plan/task/ownership authority and live-child capacity (including the +1 slot
    /// when resuming an exited child), minting a new `launch_generation` on the same slot `k`,
    /// and clearing unconsumed pre-reservation idempotency entries so a later cap and handover
    /// succeed cleanly.
    pub(crate) fn authorize_exact_resume(
        &mut self,
        child_session_id: &str,
        ctx: &FailoverRecheckContext,
    ) -> Result<&FailoverSlotSession, FailoverError> {
        if matches!(self.state, FailoverSlotState::Blocked { .. }) {
            return Err(FailoverError::Conflict(
                "cannot exact-resume while failover slot is blocked",
            ));
        }
        let Some(pos) = self
            .sessions
            .iter()
            .position(|s| s.child_session_id == child_session_id)
        else {
            return Err(FailoverError::Conflict("unknown childSessionId"));
        };
        if self.sessions[pos].resume_forbidden || pos != usize::from(self.current_index) {
            return Err(FailoverError::PredecessorResumeForbidden);
        }
        if matches!(
            self.state,
            FailoverSlotState::FailoverReserved
                | FailoverSlotState::AwaitingDestinationReceipt { .. }
        ) {
            return Err(FailoverError::PredecessorResumeForbidden);
        }
        self.validate_run_and_ownership(ctx)?;
        if !(MIN_LIVE_CHILD_CEILING..=MAX_LIVE_CHILD_CEILING).contains(&ctx.live_child_ceiling) {
            return Err(FailoverError::Invalid(
                "live_child_ceiling out of bounds (1..=16)",
            ));
        }
        let added_slot = usize::from(self.sessions[pos].terminal_exit_observed);
        let projected_slots = ctx
            .other_live_children_and_reservations
            .saturating_add(self.occupied_capacity_slots())
            .saturating_add(added_slot);
        if projected_slots > ctx.live_child_ceiling {
            return Err(FailoverError::CapacityExhausted);
        }
        let next_gen = self.sessions[pos]
            .launch_generation
            .checked_add(1)
            .ok_or(FailoverError::Conflict("launchGeneration overflow"))?;
        self.sessions[pos].launch_generation = next_gen;
        self.sessions[pos].sidecar_generation = ctx.sidecar_generation;
        self.sessions[pos].terminal_exit_observed = false;
        self.sessions[pos].capabilities_active = true;
        self.supersede_path_backed_candidates_through(self.current_index);
        self.clear_pre_reservation_state("exact_resume_pre_reservation");
        Ok(&self.sessions[pos])
    }

    /// Atomically rechecks grant validity, reviewed digest, capacity, loop/budget bounds,
    /// permissions, credential boundaries, and ownership, then commits `FailoverReserved`
    /// and permanently fences the predecessor before any destination PTY spawn.
    pub(crate) fn reserve_failover(
        &mut self,
        grant: &FailoverGrantV1,
        successor_continuation_id: &str,
        ctx: &FailoverRecheckContext,
    ) -> Result<FailoverReceipt, FailoverError> {
        validate_id(successor_continuation_id, "successorContinuationId")?;
        let source_index = grant.source_continuation_index;
        let idem_key = FailoverIdempotencyKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: source_index,
            operation: FailoverOperation::ReserveFailover,
        };
        let grant_canonical = canonical_json_bytes(grant)
            .map_err(|_| FailoverError::Invalid("failed to canonicalize FailoverGrantV1"))?;
        let mut fp_preimage = Vec::with_capacity(
            "reserve\n".len() + grant_canonical.len() + 1 + successor_continuation_id.len(),
        );
        fp_preimage.extend_from_slice(b"reserve\n");
        fp_preimage.extend_from_slice(&grant_canonical);
        fp_preimage.push(b'\n');
        fp_preimage.extend_from_slice(successor_continuation_id.as_bytes());
        let fingerprint = sha256_hex(&fp_preimage);
        if let Some(existing) = self.find_idempotency(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(existing.receipt.clone());
            }
            return Err(FailoverError::Conflict(
                "conflicting ReserveFailover payload for same continuation index",
            ));
        }

        if self.state != FailoverSlotState::Quiescing {
            return Err(FailoverError::Conflict(
                "ReserveFailover requires quiescing state with terminal revoked predecessor",
            ));
        }
        if !ctx.plan_grant_active || ctx.run_cancelled {
            self.block(
                FailoverBlockReason::PlanRevokedOrCancelled,
                "plan_revoked_or_cancelled",
            );
            return Err(FailoverError::PlanRevokedOrCancelled);
        }
        if ctx.task_failed_or_blocked {
            return Err(FailoverError::Conflict(
                "failed or blocked task cannot fail over",
            ));
        }
        if ctx.current_task_version != self.identity.assignment_task_version {
            return Err(FailoverError::Conflict(
                "task version drifted from assignmentTaskVersion",
            ));
        }
        if !ctx.forwarded_source_credentials.is_empty() {
            return Err(FailoverError::Invalid(
                "source credential forwarding is forbidden",
            ));
        }
        if !ctx
            .destination_permissions
            .is_subset(&ctx.approved_role_permissions)
        {
            return Err(FailoverError::Invalid(
                "destination permissions may not expand approved task role permissions",
            ));
        }
        if !ctx.destination_adapter_qualified_3533 {
            return Err(FailoverError::AdapterNotQualified);
        }

        // Verify grant integrity, revocation, expiry, sidecar generation, and exact scope bindings.
        if let Err(err) = grant.verify_digest() {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "invalid_grant_digest",
            );
            return Err(err);
        }
        if self.revoked_grant_ids.contains(&grant.grant_id)
            || self.consumed_grant_ids.contains(&grant.grant_id)
        {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "grant_revoked_or_already_consumed",
            );
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "grant is revoked or already consumed",
            ));
        }
        if ctx.now_unix_secs < grant.issued_at_unix_secs
            || ctx.now_unix_secs > grant.expires_at_unix_secs
            || grant.sidecar_generation != ctx.sidecar_generation
        {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "grant_expired_not_yet_valid_or_sidecar_restarted",
            );
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "grant expired, not yet valid, or superseded by sidecar restart",
            ));
        }

        let active = self.active_session().clone();
        if !active.terminal_exit_observed || active.capabilities_active {
            self.block(
                FailoverBlockReason::OwnershipConflict,
                "predecessor_still_live",
            );
            return Err(FailoverError::OwnershipConflict(
                "predecessor is still live or capabilities not revoked",
            ));
        }
        if ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
            || ctx.competing_live_session_or_cleanup
            || !ctx.expected_branch_and_head_match
        {
            self.block(
                FailoverBlockReason::OwnershipConflict,
                "ownership_or_worktree_drift",
            );
            return Err(FailoverError::OwnershipConflict(
                "workspace, repository, worktree binding, or exclusive custody check failed",
            ));
        }

        let Some(handover) = self.pending_handover.clone() else {
            return Err(FailoverError::Conflict("no committed handover pending"));
        };
        let Some(cap_digest) = self.active_cap_evidence_digest.clone() else {
            return Err(FailoverError::Conflict(
                "direct cap evidence required before failover reservation",
            ));
        };
        if self.active_cap_session_only && !grant.allow_session_only_failover {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "session_only_cap_not_disclosed_in_grant",
            );
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "session-only cap requires explicit allowSessionOnlyFailover disclosure",
            ));
        }

        // Exact grant binding check (task, workspace, bindings, source slot, reviewed digest).
        if grant.workspace_id != self.identity.workspace_id
            || grant.run_id != self.identity.run_id
            || grant.plan_id != self.identity.plan_id
            || grant.plan_revision != self.identity.plan_revision
            || grant.task_id != self.identity.task_id
            || grant.reservation_id != self.identity.reservation_id
            || grant.assignment_task_version != self.identity.assignment_task_version
            || grant.repository_binding_digest != self.identity.repository_binding_digest
            || grant.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
            || grant.source_continuation_index != self.current_index
            || grant.source_child_session_id != active.child_session_id
            || grant.source_launch_generation != active.launch_generation
            || grant.source_harness_id != active.harness_id
            || grant.source_configuration_digest != active.configuration_digest
            || grant.reviewed_handover_id != handover.handover_id
            || grant.reviewed_handover_digest != handover.content_digest
            || grant.remaining_retry_limit != self.remaining_retry_limit
            || grant.plan_max_failover_transfers != self.plan_max_failover_transfers
        {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "grant_scope_or_digest_mismatch",
            );
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "grant scope, budget, or reviewedHandoverDigest does not match current state",
            ));
        }

        // Loop & budget guards: strictly acyclic visitedHarnesses and immutable plan failover ceiling.
        // Evaluated before grant.remaining_continuation_budget equality so exhausted tasks fail closed
        // with LoopOrBudgetExhausted rather than GrantRevokedOrDigestMismatch.
        if self
            .visited_harnesses
            .contains(&grant.destination_harness_id)
            || self.failover_count >= self.plan_max_failover_transfers
            || self.remaining_continuation_budget == 0
            || self.current_index >= HARD_MAX_CONTINUATIONS
        {
            self.block(
                FailoverBlockReason::LoopOrBudgetExhausted,
                "visited_harness_or_budget_exhausted",
            );
            return Err(FailoverError::LoopOrBudgetExhausted(
                "destination harness already visited or failover/continuation budget exhausted",
            ));
        }

        if grant.remaining_continuation_budget != self.remaining_continuation_budget {
            self.block(
                FailoverBlockReason::GrantRevokedOrDigestMismatch,
                "grant_remaining_continuation_budget_mismatch",
            );
            return Err(FailoverError::GrantRevokedOrDigestMismatch(
                "grant remainingContinuationBudget does not match current state",
            ));
        }

        // Strict ProviderEffectiveState::Healthy-only destination check.
        if !ctx.destination_enabled_and_detected
            || ctx.destination_capacity_check_pending
            || ctx.destination_provider_state != ProviderEffectiveState::Healthy
        {
            self.block(
                FailoverBlockReason::DestinationUnavailableOrCapped,
                "destination_not_healthy",
            );
            return Err(FailoverError::DestinationUnavailableOrCapped(
                "destination tool is capped, disabled, checking capacity, degraded, or unknown",
            ));
        }

        // Live-child capacity ceiling (1..=16).
        if !(MIN_LIVE_CHILD_CEILING..=MAX_LIVE_CHILD_CEILING).contains(&ctx.live_child_ceiling) {
            return Err(FailoverError::Invalid(
                "live_child_ceiling out of bounds (1..=16)",
            ));
        }
        let projected_slots = ctx
            .other_live_children_and_reservations
            .saturating_add(self.occupied_capacity_slots())
            .saturating_add(1);
        if projected_slots > ctx.live_child_ceiling {
            self.block(FailoverBlockReason::CapacityExhausted, "capacity_exhausted");
            return Err(FailoverError::CapacityExhausted);
        }

        let target_index =
            self.current_index
                .checked_add(1)
                .ok_or(FailoverError::LoopOrBudgetExhausted(
                    "continuationIndex overflow",
                ))?;
        let transition = ConfigurationTransition {
            from_harness_id: active.harness_id,
            to_harness_id: grant.destination_harness_id.clone(),
            from_configuration_digest: active.configuration_digest,
            to_configuration_digest: grant.destination_configuration_digest.clone(),
            failover_grant_id: grant.grant_id.clone(),
            grant_digest: grant.grant_digest.clone(),
            cap_evidence_digest: cap_digest,
        };

        // Atomic commit: permanently fence predecessor(s), consume grant, reserve successor slot.
        for s in &mut self.sessions {
            s.resume_forbidden = true;
            s.capabilities_active = false;
        }
        self.supersede_path_backed_candidates_through(self.current_index);
        self.registered_unconsumed_grant_ids.remove(&grant.grant_id);
        self.consumed_grant_ids.insert(grant.grant_id.clone());
        self.remaining_continuation_budget -= 1;
        self.failover_count += 1;
        self.visited_harnesses
            .insert(grant.destination_harness_id.clone());
        self.pending_reservation = Some(PendingFailoverReservation {
            reservation_id: self.identity.reservation_id.clone(),
            source_continuation_index: self.current_index,
            target_continuation_index: target_index,
            continuation_id: successor_continuation_id.to_owned(),
            handover_id: handover.handover_id.clone(),
            handover_digest: handover.content_digest.clone(),
            grant_id: grant.grant_id.clone(),
            grant_digest: grant.grant_digest.clone(),
            transition,
            attached_child_session_id: None,
            attached_launch_generation: None,
        });
        self.state = FailoverSlotState::FailoverReserved;

        let receipt = FailoverReceipt {
            operation: FailoverOperation::ReserveFailover,
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: source_index,
            cap_evidence_digest: self.active_cap_evidence_digest.clone(),
            handover_id: Some(handover.handover_id),
            handover_digest: Some(handover.content_digest),
            grant_id: Some(grant.grant_id.clone()),
            continuation_id: Some(successor_continuation_id.to_owned()),
            destination_harness_id: Some(grant.destination_harness_id.clone()),
        };
        self.insert_idempotency(idem_key, fingerprint, receipt.clone());
        self.push_audit("failover_reserved", Some(grant.grant_id.clone()));
        Ok(receipt)
    }

    /// Transitions `FailoverReserved` -> `AwaitingDestinationReceipt` after spawning the
    /// destination PTY and sending the framed handover. Producer capabilities stay INACTIVE
    /// until `confirm_destination_receipt` verifies `DestinationReceiptV1`.
    pub(crate) fn record_destination_spawn_and_delivery(
        &mut self,
        child_session_id: &str,
        launch_generation: u64,
        sidecar_generation: u64,
        now_unix_secs: u64,
        receipt_timeout_secs: u64,
    ) -> Result<u64, FailoverError> {
        validate_id(child_session_id, "childSessionId")?;
        if launch_generation == 0 {
            return Err(FailoverError::Invalid("launchGeneration must be >= 1"));
        }
        if receipt_timeout_secs == 0 {
            return Err(FailoverError::Invalid(
                "receipt_timeout_secs must be positive",
            ));
        }
        if self.state != FailoverSlotState::FailoverReserved {
            return Err(FailoverError::Conflict(
                "destination spawn requires failover_reserved state",
            ));
        }
        if self
            .sessions
            .iter()
            .any(|s| s.child_session_id == child_session_id)
        {
            return Err(FailoverError::Conflict(
                "destination childSessionId must be distinct from all prior sessions",
            ));
        }
        let Some(reservation) = self.pending_reservation.as_mut() else {
            return Err(FailoverError::Conflict(
                "missing pending failover reservation",
            ));
        };
        reservation.attached_child_session_id = Some(child_session_id.to_owned());
        reservation.attached_launch_generation = Some(launch_generation);
        let session = FailoverSlotSession {
            continuation_index: reservation.target_continuation_index,
            continuation_id: reservation.continuation_id.clone(),
            child_session_id: child_session_id.to_owned(),
            launch_generation,
            sidecar_generation,
            harness_id: reservation.transition.to_harness_id.clone(),
            configuration_digest: reservation.transition.to_configuration_digest.clone(),
            effective_failover_grant_id: Some(reservation.grant_id.clone()),
            transition: Some(reservation.transition.clone()),
            // Zero active #742/#744 producer capabilities until verified destination receipt.
            capabilities_active: false,
            terminal_exit_observed: false,
            resume_forbidden: false,
        };
        self.sessions.push(session);
        let deadline = now_unix_secs.saturating_add(receipt_timeout_secs);
        self.state = FailoverSlotState::AwaitingDestinationReceipt {
            receipt_deadline_unix_secs: deadline,
        };
        self.push_audit(
            "awaiting_destination_receipt",
            Some(child_session_id.to_owned()),
        );
        Ok(deadline)
    }

    /// Confirms an explicit `#3533`-qualified `DestinationReceiptV1` before deadline,
    /// activating successor capabilities and transitioning to `SuccessorActive`.
    pub(crate) fn confirm_destination_receipt(
        &mut self,
        receipt: &DestinationReceiptV1,
        now_unix_secs: u64,
    ) -> Result<FailoverReceipt, FailoverError> {
        if receipt.channel_kind == DeliveryChannelKind::PtyPasteUnverified {
            return Err(FailoverError::Invalid(
                "pty_paste_unverified cannot certify destination receipt under #3533",
            ));
        }
        let idem_key = FailoverIdempotencyKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: receipt.continuation_index,
            operation: FailoverOperation::ConfirmDestinationReceipt,
        };
        let fingerprint = canonical_json_bytes(receipt)
            .map(|b| sha256_hex(&b))
            .map_err(|_| FailoverError::Invalid("failed to canonicalize DestinationReceiptV1"))?;
        if let Some(existing) = self.find_idempotency(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(existing.receipt.clone());
            }
            return Err(FailoverError::Conflict(
                "conflicting ConfirmDestinationReceipt payload for same continuation index",
            ));
        }

        if matches!(self.state, FailoverSlotState::Blocked { .. }) {
            return Err(FailoverError::LateReceiptRejected);
        }
        let FailoverSlotState::AwaitingDestinationReceipt {
            receipt_deadline_unix_secs,
        } = self.state
        else {
            return Err(FailoverError::Conflict(
                "ConfirmDestinationReceipt requires awaiting_destination_receipt state",
            ));
        };

        if now_unix_secs > receipt_deadline_unix_secs
            || receipt.received_at_unix_secs > receipt_deadline_unix_secs
        {
            self.trigger_receipt_timeout();
            return Err(FailoverError::ReceiptTimeout);
        }

        let Some(reservation) = self.pending_reservation.clone() else {
            return Err(FailoverError::Conflict(
                "missing pending failover reservation",
            ));
        };
        if receipt.reservation_id != self.identity.reservation_id
            || receipt.continuation_index != reservation.target_continuation_index
            || receipt.continuation_id != reservation.continuation_id
            || reservation.attached_child_session_id.as_deref()
                != Some(receipt.child_session_id.as_str())
            || reservation.attached_launch_generation != Some(receipt.launch_generation)
            || receipt.handover_id != reservation.handover_id
            || receipt.handover_digest != reservation.handover_digest
            || receipt.destination_harness_id != reservation.transition.to_harness_id
            || receipt.destination_configuration_digest
                != reservation.transition.to_configuration_digest
        {
            return Err(FailoverError::Conflict(
                "DestinationReceiptV1 does not match pending failover reservation",
            ));
        }

        // Activate successor slot and mark takeover successful.
        self.current_index = reservation.target_continuation_index;
        let idx = usize::from(self.current_index);
        self.sessions[idx].capabilities_active = true;
        self.pending_reservation = None;
        self.pending_handover = None;
        self.active_cap_evidence_digest = None;
        self.active_cap_session_only = false;
        self.mixed_tool_failover = true;
        self.state = FailoverSlotState::SuccessorActive;

        let durable_receipt = FailoverReceipt {
            operation: FailoverOperation::ConfirmDestinationReceipt,
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: reservation.target_continuation_index,
            cap_evidence_digest: Some(reservation.transition.cap_evidence_digest),
            handover_id: Some(reservation.handover_id),
            handover_digest: Some(reservation.handover_digest),
            grant_id: Some(reservation.grant_id),
            continuation_id: Some(reservation.continuation_id),
            destination_harness_id: Some(reservation.transition.to_harness_id),
        };
        self.insert_idempotency(idem_key, fingerprint, durable_receipt.clone());
        self.push_audit(
            "destination_receipt_confirmed",
            Some(receipt.child_session_id.clone()),
        );
        Ok(durable_receipt)
    }

    /// Checks and enforces `receiptDeadline` expiry while awaiting destination receipt.
    pub(crate) fn handle_receipt_timeout(&mut self, now_unix_secs: u64) -> bool {
        if let FailoverSlotState::AwaitingDestinationReceipt {
            receipt_deadline_unix_secs,
        } = self.state
        {
            if now_unix_secs > receipt_deadline_unix_secs {
                self.trigger_receipt_timeout();
                return true;
            }
        }
        false
    }

    /// Records mid-paste or startup delivery failure before verified destination receipt.
    /// Retains live-child occupancy and requests destination termination when a destination
    /// process was already spawned; `record_blocked_destination_exit` releases occupancy once
    /// that destination's actual exit is observed.
    pub(crate) fn record_destination_delivery_failure(&mut self) -> Result<(), FailoverError> {
        if !matches!(
            self.state,
            FailoverSlotState::FailoverReserved
                | FailoverSlotState::AwaitingDestinationReceipt { .. }
        ) {
            return Err(FailoverError::Conflict(
                "delivery failure only applies during failover_reserved or awaiting_destination_receipt",
            ));
        }
        if let Some(reservation) = self.pending_reservation.take() {
            if let Some(child_id) = reservation.attached_child_session_id.as_deref() {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|s| s.child_session_id == child_id)
                {
                    session.capabilities_active = false;
                }
                self.unverified_destination_termination_required = true;
            }
            self.retained_blocked_reservations.push(reservation);
        }
        self.block(
            FailoverBlockReason::DestinationDeliveryFailed,
            "destination_delivery_failed_before_receipt",
        );
        Ok(())
    }

    /// Advances a post-failover same-tool continuation (`m > k`), rechecking run/plan/task/ownership
    /// authority and live-child capacity, requiring observed predecessor exit, inheriting the active
    /// slot's effective `(harness_id, configuration_digest, effective_failover_grant_id)`, and
    /// fencing slot `k`.
    pub(crate) fn record_same_tool_continuation_after_failover(
        &mut self,
        next_continuation_id: &str,
        next_child_session_id: &str,
        next_launch_generation: u64,
        ctx: &FailoverRecheckContext,
    ) -> Result<&FailoverSlotSession, FailoverError> {
        validate_id(next_continuation_id, "nextContinuationId")?;
        validate_id(next_child_session_id, "nextChildSessionId")?;
        if next_launch_generation == 0 {
            return Err(FailoverError::Invalid("launchGeneration must be >= 1"));
        }
        if self.state != FailoverSlotState::SuccessorActive {
            return Err(FailoverError::Conflict(
                "same-tool post-failover continuation requires successor_active state",
            ));
        }
        self.validate_run_and_ownership(ctx)?;
        if !self.active_session().terminal_exit_observed
            || self.active_session().capabilities_active
        {
            return Err(FailoverError::Conflict(
                "predecessor terminal exit and capability revocation required before same-tool continuation",
            ));
        }
        if !self.voluntary_continuation_enabled {
            return Err(FailoverError::LoopOrBudgetExhausted(
                "voluntary same-tool continuation disabled (maxContinuations=0)",
            ));
        }
        if self.remaining_continuation_budget == 0 || self.current_index >= HARD_MAX_CONTINUATIONS {
            return Err(FailoverError::LoopOrBudgetExhausted(
                "continuation budget exhausted",
            ));
        }
        if !(MIN_LIVE_CHILD_CEILING..=MAX_LIVE_CHILD_CEILING).contains(&ctx.live_child_ceiling) {
            return Err(FailoverError::Invalid(
                "live_child_ceiling out of bounds (1..=16)",
            ));
        }
        let projected_slots = ctx
            .other_live_children_and_reservations
            .saturating_add(self.occupied_capacity_slots())
            .saturating_add(1);
        if projected_slots > ctx.live_child_ceiling {
            return Err(FailoverError::CapacityExhausted);
        }
        if self
            .sessions
            .iter()
            .any(|s| s.child_session_id == next_child_session_id)
        {
            return Err(FailoverError::Conflict(
                "successor childSessionId must be distinct",
            ));
        }
        let active = self.active_session().clone();
        let next_index = self.current_index + 1;
        for s in &mut self.sessions {
            s.resume_forbidden = true;
            s.capabilities_active = false;
        }
        self.supersede_path_backed_candidates_through(self.current_index);
        self.remaining_continuation_budget -= 1;
        self.sessions.push(FailoverSlotSession {
            continuation_index: next_index,
            continuation_id: next_continuation_id.to_owned(),
            child_session_id: next_child_session_id.to_owned(),
            launch_generation: next_launch_generation,
            sidecar_generation: ctx.sidecar_generation,
            harness_id: active.harness_id,
            configuration_digest: active.configuration_digest,
            effective_failover_grant_id: active.effective_failover_grant_id,
            transition: None,
            capabilities_active: true,
            terminal_exit_observed: false,
            resume_forbidden: false,
        });
        self.current_index = next_index;
        self.push_audit(
            "same_tool_continuation_after_failover",
            Some(next_child_session_id.to_owned()),
        );
        Ok(self.active_session())
    }

    /// Stricter crash/restart recovery than ADR 0146:
    /// - Revokes all unconsumed grants (bound to old `sidecarGeneration`).
    /// - If in `FailoverReserved` or `AwaitingDestinationReceipt`, ALWAYS settles to
    ///   `Blocked(InterruptedFailoverRecovery)` without auto-attaching any surviving child,
    ///   retaining capacity slot occupancy and permanent predecessor fencing.
    pub(crate) fn recover_after_restart(&mut self, new_sidecar_generation: u64) {
        self.revoke_all_unconsumed_grants("sidecar_restart");
        if matches!(
            self.state,
            FailoverSlotState::FailoverReserved
                | FailoverSlotState::AwaitingDestinationReceipt { .. }
        ) {
            if let Some(reservation) = self.pending_reservation.take() {
                if let Some(child_id) = reservation.attached_child_session_id.as_deref() {
                    if let Some(session) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.child_session_id == child_id)
                    {
                        session.capabilities_active = false;
                    }
                }
                self.retained_blocked_reservations.push(reservation);
            }
            self.unverified_destination_termination_required = true;
            self.state = FailoverSlotState::Blocked {
                reason: FailoverBlockReason::InterruptedFailoverRecovery,
            };
            self.push_audit(
                "interrupted_failover_recovered_blocked",
                Some(format!("sidecarGeneration={new_sidecar_generation}")),
            );
        }
    }

    fn trigger_receipt_timeout(&mut self) {
        if let Some(reservation) = self.pending_reservation.take() {
            self.retained_blocked_reservations.push(reservation);
        }
        self.unverified_destination_termination_required = true;
        self.block(
            FailoverBlockReason::FailoverReceiptTimeout,
            "destination_receipt_deadline_expired",
        );
    }

    fn block(&mut self, reason: FailoverBlockReason, detail: &str) {
        self.revoke_all_unconsumed_grants(detail);
        self.state = FailoverSlotState::Blocked { reason };
        self.push_audit("blocked", Some(detail.to_owned()));
    }

    fn clear_pre_reservation_state(&mut self, reason: &str) {
        self.revoke_all_unconsumed_grants(reason);
        self.pending_handover = None;
        self.active_cap_evidence_digest = None;
        self.active_cap_session_only = false;
        let current = self.current_index;
        let reservation_id = self.identity.reservation_id.clone();
        // Clear ONLY unconsumed pre-reservation PauseOnCap / CommitFailoverHandover entries
        // for slot `k`; committed ReserveFailover / ConfirmDestinationReceipt entries stay permanent.
        self.idempotency_entries.retain(|(key, _)| {
            !(key.reservation_id == reservation_id
                && key.continuation_index == current
                && matches!(
                    key.operation,
                    FailoverOperation::PauseOnCap | FailoverOperation::CommitFailoverHandover
                ))
        });
        self.state = if self.current_index == 0 {
            FailoverSlotState::Active
        } else {
            FailoverSlotState::SuccessorActive
        };
        self.push_audit("pre_reservation_reset", Some(reason.to_owned()));
    }

    fn supersede_path_backed_candidates_through(&mut self, max_index: u8) {
        let stale: Vec<String> = self
            .pending_path_backed_candidates
            .iter()
            .filter_map(|(id, idx)| (*idx <= max_index).then_some(id.clone()))
            .collect();
        for id in stale {
            self.pending_path_backed_candidates.remove(&id);
            self.superseded_path_backed_candidates.insert(id);
        }
    }

    fn validate_run_and_ownership(
        &self,
        ctx: &FailoverRecheckContext,
    ) -> Result<(), FailoverError> {
        if !ctx.plan_grant_active || ctx.run_cancelled {
            return Err(FailoverError::PlanRevokedOrCancelled);
        }
        if ctx.task_failed_or_blocked {
            return Err(FailoverError::Conflict(
                "failed or blocked task cannot resume or rotate",
            ));
        }
        if ctx.current_task_version != self.identity.assignment_task_version {
            return Err(FailoverError::Conflict(
                "task version drifted from assignmentTaskVersion",
            ));
        }
        if ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
            || ctx.competing_live_session_or_cleanup
            || !ctx.expected_branch_and_head_match
        {
            return Err(FailoverError::OwnershipConflict(
                "workspace, repository, worktree binding, or exclusive custody check failed",
            ));
        }
        Ok(())
    }

    fn verify_handover_binding(
        &self,
        handover: &ContinuationHandoverV1,
    ) -> Result<(), FailoverError> {
        let active = self.active_session();
        let b = &handover.source_binding;
        if b.workspace_id != self.identity.workspace_id
            || b.predecessor_session_id != active.child_session_id
            || b.predecessor_continuation_index != active.continuation_index
            || b.predecessor_launch_generation != active.launch_generation
            || b.repository_binding_digest != self.identity.repository_binding_digest
            || b.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            return Err(FailoverError::Conflict(
                "handover sourceBinding does not match active slot identity",
            ));
        }
        let orch = b.orchestrated.as_ref().ok_or(FailoverError::Conflict(
            "missing orchestrated binding on handover",
        ))?;
        if orch.run_id != self.identity.run_id
            || orch.plan_id != self.identity.plan_id
            || orch.plan_revision != self.identity.plan_revision
            || orch.task_id != self.identity.task_id
            || orch.reservation_id != self.identity.reservation_id
            || orch.configuration_digest != active.configuration_digest
        {
            return Err(FailoverError::Conflict(
                "handover orchestrated binding does not match active slot configuration",
            ));
        }
        Ok(())
    }

    fn find_idempotency(&self, key: &FailoverIdempotencyKey) -> Option<&StoredFailoverIdempotency> {
        self.idempotency_entries
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn insert_idempotency(
        &mut self,
        key: FailoverIdempotencyKey,
        request_fingerprint: String,
        receipt: FailoverReceipt,
    ) {
        self.idempotency_entries.push((
            key,
            StoredFailoverIdempotency {
                request_fingerprint,
                receipt,
            },
        ));
    }

    fn push_audit(&mut self, event: &str, detail: Option<String>) {
        let sequence = (self.audit_log.len() as u64).saturating_add(1);
        self.audit_log.push(FailoverAuditEntry {
            sequence,
            continuation_index: self.current_index,
            event: event.to_owned(),
            detail,
        });
    }
}

#[derive(Deserialize)]
struct EnvelopeSlotHint {
    #[serde(rename = "sourceBinding")]
    source_binding: SourceBindingSlotHint,
}

#[derive(Deserialize)]
struct SourceBindingSlotHint {
    #[serde(rename = "predecessorContinuationIndex")]
    predecessor_continuation_index: u8,
}

fn envelope_predecessor_continuation_index(envelope_bytes: &[u8]) -> Option<u8> {
    serde_json::from_slice::<EnvelopeSlotHint>(envelope_bytes)
        .ok()
        .map(|hint| hint.source_binding.predecessor_continuation_index)
}
