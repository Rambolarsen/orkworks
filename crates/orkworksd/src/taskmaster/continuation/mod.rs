//! Offline/logical bounded fresh-session continuation contract (ADR 0146 / #3531).
//!
//! Pure data validation, closed continuation slot state machine, permanent
//! predecessor fencing, and deterministic model-free verification oracles.
//! Grants no runtime launch authority and waives no `#610`/`#740` capability gates.
#![allow(dead_code)]

pub(crate) mod failover;
pub(crate) mod failover_journal;
pub(crate) mod handover;
pub(crate) mod state_machine;

#[cfg(test)]
mod failover_oracles_tests;
#[cfg(test)]
mod oracles_tests;

use std::fmt;

pub(crate) const HANDOVER_SCHEMA_VERSION: u8 = 1;
pub(crate) const HANDOVER_DIGEST_DOMAIN: &str = "orkworks.continuation-handover.v1";
pub(crate) const MAX_HANDOVER_CANONICAL_BYTES: usize = 8 * 1024;
pub(crate) const MAX_HANDOVER_ENVELOPE_BYTES: usize = 16 * 1024;
pub(crate) const MAX_ARTIFACT_REFERENCES: usize = 32;
pub(crate) const HARD_MAX_CONTINUATIONS: u8 = 4;
pub(crate) const DEFAULT_MAX_CONTINUATIONS: u8 = 0;
pub(crate) const MIN_LIVE_CHILD_CEILING: usize = 1;
pub(crate) const MAX_LIVE_CHILD_CEILING: usize = 16;

pub(crate) const FAILOVER_GRANT_SCHEMA_VERSION: u8 = 1;
pub(crate) const FAILOVER_GRANT_DIGEST_DOMAIN: &str = "orkworks.failover-grant.v1";
pub(crate) const MAX_FAILOVER_GRANT_CANONICAL_BYTES: usize = 4 * 1024;
pub(crate) const DEFAULT_MAX_FAILOVER_TRANSFERS: u8 = 1;
pub(crate) const HARD_MAX_FAILOVER_TRANSFERS: u8 = 2;
pub(crate) const DEFAULT_GRANT_TTL_SECONDS: u64 = 15 * 60;
pub(crate) const MAX_GRANT_TTL_SECONDS: u64 = 60 * 60;
pub(crate) const DEFAULT_CAP_FRESHNESS_SECONDS: u64 = 30 * 60;
pub(crate) const DEFAULT_RECEIPT_TIMEOUT_SECONDS: u64 = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContinuationError {
    /// HTTP 413 equivalent: envelope exceeds 16 KiB or canonical handover exceeds 8 KiB.
    PayloadTooLarge(&'static str),
    /// HTTP 400 equivalent: schema, field bound, digest, or canonicalization error.
    Invalid(&'static str),
    /// HTTP 401 equivalent: stale launch generation, revoked capability, or fenced predecessor.
    Unauthorized(&'static str),
    /// HTTP 409 equivalent: stale task version, idempotency conflict, illegal state transition,
    /// ownership mismatch, or active predecessor still running.
    Conflict(&'static str),
    /// Continuation cap (`maxContinuations`, hard cap 4) exhausted; counter never wraps.
    ContinuationCapExhausted,
    /// Run live-child ceiling (`1..=16`) reached by live children or unattached reservations.
    CapacityExhausted,
    /// Plan execution grant paused/revoked or run cancelled.
    PlanRevokedOrCancelled,
    /// Target adapter is not qualified under `#740` for `auto_on_terminal_checkpoint`.
    AdapterNotQualifiedForAuto,
    /// Predecessor resume is permanently forbidden once `successor_reserved` commits.
    PredecessorResumeForbidden,
}

impl ContinuationError {
    pub(crate) fn status_code(&self) -> u16 {
        match self {
            Self::PayloadTooLarge(_) => 413,
            Self::Invalid(_) => 400,
            Self::Unauthorized(_) => 401,
            Self::Conflict(_)
            | Self::ContinuationCapExhausted
            | Self::CapacityExhausted
            | Self::PlanRevokedOrCancelled
            | Self::AdapterNotQualifiedForAuto
            | Self::PredecessorResumeForbidden => 409,
        }
    }
}

impl fmt::Display for ContinuationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge(detail) => write!(f, "payload too large: {detail}"),
            Self::Invalid(detail) => write!(f, "invalid continuation input: {detail}"),
            Self::Unauthorized(detail) => write!(f, "unauthorized continuation caller: {detail}"),
            Self::Conflict(detail) => write!(f, "continuation conflict: {detail}"),
            Self::ContinuationCapExhausted => write!(f, "continuation cap exhausted"),
            Self::CapacityExhausted => write!(f, "live-child capacity exhausted"),
            Self::PlanRevokedOrCancelled => write!(f, "plan grant revoked or run cancelled"),
            Self::AdapterNotQualifiedForAuto => {
                write!(f, "adapter not qualified for auto_on_terminal_checkpoint")
            }
            Self::PredecessorResumeForbidden => {
                write!(f, "predecessor resume permanently forbidden")
            }
        }
    }
}

impl std::error::Error for ContinuationError {}
