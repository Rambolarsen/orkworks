use super::handover::{
    validate_id, ContinuationHandoverV1, ContinuationMode, ContinuationPolicy, HandoverAuthor,
    HandoverSourceKind,
};
use super::{
    ContinuationError, HARD_MAX_CONTINUATIONS, MAX_HANDOVER_ENVELOPE_BYTES, MAX_LIVE_CHILD_CEILING,
    MIN_LIVE_CHILD_CEILING,
};
use crate::taskmaster::coordinator::sha256_hex;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BlockReason {
    PlanRevokedOrCancelled,
    CapacityExhausted,
    ContinuationCapExhausted,
    PolicyOrOwnershipViolation,
    InterruptedLaunchRecovery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContinuationSlotState {
    Active,
    HandoverCommitted,
    Quiescing,
    SuccessorReserved,
    SuccessorActive,
    Blocked(BlockReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ContinuationOperation {
    RequestContinuation,
    ReserveSuccessor,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct IdempotencySlotKey {
    pub reservation_id: String,
    pub continuation_index: u8,
    pub operation: ContinuationOperation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IdempotentReceipt {
    pub operation: ContinuationOperation,
    pub reservation_id: String,
    pub continuation_index: u8,
    pub handover_id: String,
    pub handover_digest: String,
    pub continuation_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StoredIdempotencyEntry {
    request_fingerprint: String,
    receipt: IdempotentReceipt,
}

/// Invariant identity of one logical orchestrated task attempt across all continuations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LogicalAttemptIdentity {
    pub workspace_id: String,
    pub run_id: String,
    pub plan_id: String,
    pub plan_revision: u32,
    pub task_id: String,
    pub reservation_id: String,
    pub assignment_task_version: u64,
    pub configuration_digest: String,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
}

/// Per-continuation runtime session record (each rotation gets a distinct `continuation_id`
/// and `child_session_id`; exact resume mints a new `launch_generation` on the same slot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotRuntimeSession {
    pub continuation_index: u8,
    pub continuation_id: String,
    pub child_session_id: String,
    pub native_session_id: Option<String>,
    pub launch_generation: u64,
    pub sidecar_generation: u64,
    pub capabilities_active: bool,
    pub terminal_exit_observed: bool,
    pub resume_forbidden: bool,
}

/// Durable reservation persisted in `SuccessorReserved` state before any child spawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SuccessorReservation {
    pub reservation_id: String,
    pub continuation_index: u8,
    pub continuation_id: String,
    pub handover_id: String,
    pub handover_digest: String,
    pub configuration_digest: String,
    pub attached_child_session_id: Option<String>,
}

/// Verified durable attachment proof used during sidecar restart recovery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VerifiedChildAttachment {
    pub reservation_id: String,
    pub continuation_index: u8,
    pub continuation_id: String,
    pub configuration_digest: String,
    pub child_session_id: String,
    pub native_session_id: Option<String>,
    pub launch_generation: u64,
}

/// Serialized run/plan/task/capacity context checked at every state transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunContext {
    pub workspace_id: String,
    pub repository_binding_digest: String,
    pub source_worktree_binding_digest: String,
    pub plan_grant_active: bool,
    pub run_cancelled: bool,
    pub task_failed_or_blocked: bool,
    pub current_task_version: u64,
    pub live_child_ceiling: usize,
    pub other_live_children_and_reservations: usize,
    pub adapter_qualified_for_auto: bool,
    pub sidecar_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContinuationCaller {
    Child {
        child_session_id: String,
        launch_generation: u64,
        expected_task_version: u64,
    },
    UserUi {
        expected_task_version: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReserveTrigger {
    ManualQuiescenceAck,
    AutoOnTerminalCheckpoint,
}

/// Serialized continuation state machine for a single logical orchestrated task reservation.
#[derive(Clone, Debug)]
pub(crate) struct ContinuationMachine {
    identity: LogicalAttemptIdentity,
    policy: ContinuationPolicy,
    effective_max_continuations: u8,
    state: ContinuationSlotState,
    current_index: u8,
    sessions: Vec<SlotRuntimeSession>,
    /// Append-only audit history of all immutable handovers ever committed (including
    /// any later cancelled, superseded on exact resume, or retained after plan revocation);
    /// `pending_handover` holds the sole handover eligible for the next reservation.
    committed_handovers: Vec<ContinuationHandoverV1>,
    pending_handover: Option<ContinuationHandoverV1>,
    pending_reservation: Option<SuccessorReservation>,
    retained_blocked_reservations: Vec<SuccessorReservation>,
    idempotency_store: BTreeMap<IdempotencySlotKey, StoredIdempotencyEntry>,
    pending_result_candidates: BTreeMap<String, u8>,
    superseded_result_candidates: BTreeSet<String>,
    accepted_reports: Vec<(u8, String, u64, String)>,
    dependency_advanced: bool,
}

impl ContinuationMachine {
    pub(crate) fn new(
        identity: LogicalAttemptIdentity,
        policy: ContinuationPolicy,
        role_cap: Option<u8>,
        adapter_cap: Option<u8>,
        initial_continuation_id: String,
        initial_child_session_id: String,
        sidecar_generation: u64,
    ) -> Result<Self, ContinuationError> {
        policy.validate()?;
        let effective_max_continuations = policy.effective_max_continuations(role_cap, adapter_cap);
        let initial_session = SlotRuntimeSession {
            continuation_index: 0,
            continuation_id: initial_continuation_id,
            child_session_id: initial_child_session_id,
            native_session_id: None,
            launch_generation: 1,
            sidecar_generation,
            capabilities_active: true,
            terminal_exit_observed: false,
            resume_forbidden: false,
        };
        Ok(Self {
            identity,
            policy,
            effective_max_continuations,
            state: ContinuationSlotState::Active,
            current_index: 0,
            sessions: vec![initial_session],
            committed_handovers: Vec::new(),
            pending_handover: None,
            pending_reservation: None,
            retained_blocked_reservations: Vec::new(),
            idempotency_store: BTreeMap::new(),
            pending_result_candidates: BTreeMap::new(),
            superseded_result_candidates: BTreeSet::new(),
            accepted_reports: Vec::new(),
            dependency_advanced: false,
        })
    }

    pub(crate) fn identity(&self) -> &LogicalAttemptIdentity {
        &self.identity
    }

    pub(crate) fn state(&self) -> ContinuationSlotState {
        self.state
    }

    pub(crate) fn current_index(&self) -> u8 {
        self.current_index
    }

    pub(crate) fn active_session(&self) -> &SlotRuntimeSession {
        &self.sessions[usize::from(self.current_index)]
    }

    pub(crate) fn session_at(&self, index: u8) -> Option<&SlotRuntimeSession> {
        self.sessions.get(usize::from(index))
    }

    pub(crate) fn pending_reservation(&self) -> Option<&SuccessorReservation> {
        self.pending_reservation.as_ref()
    }

    pub(crate) fn committed_handovers(&self) -> &[ContinuationHandoverV1] {
        &self.committed_handovers
    }

    pub(crate) fn dependency_advanced(&self) -> bool {
        self.dependency_advanced
    }

    /// Number of live children + unattached reservations currently held by this logical attempt.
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
        let retained_blocked = self.retained_blocked_reservations.len();
        live_sessions + unattached_pending + retained_blocked
    }

    /// Registers an unfinalized `#744` path-backed result candidate for the active continuation.
    pub(crate) fn register_pending_candidate(
        &mut self,
        candidate_id: &str,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), ContinuationError> {
        let slot_index = self.validate_producer_submission(child_session_id, launch_generation)?;
        self.pending_result_candidates
            .insert(candidate_id.to_owned(), slot_index);
        Ok(())
    }

    pub(crate) fn is_candidate_superseded(&self, candidate_id: &str) -> bool {
        self.superseded_result_candidates.contains(candidate_id)
    }

    /// Records a `#742` research report only if the caller holds the active unfenced capability.
    pub(crate) fn submit_research_report(
        &mut self,
        child_session_id: &str,
        launch_generation: u64,
        report_digest: &str,
    ) -> Result<(), ContinuationError> {
        let slot_index = self.validate_producer_submission(child_session_id, launch_generation)?;
        self.accepted_reports.push((
            slot_index,
            child_session_id.to_owned(),
            launch_generation,
            report_digest.to_owned(),
        ));
        Ok(())
    }

    pub(crate) fn accepted_reports(&self) -> &[(u8, String, u64, String)] {
        &self.accepted_reports
    }

    /// Validates that a `#742` report or `#744` candidate comes from the currently active,
    /// unfenced session with its current `launch_generation`.
    pub(crate) fn validate_producer_submission(
        &self,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<u8, ContinuationError> {
        if matches!(self.state, ContinuationSlotState::Blocked(_)) {
            return Err(ContinuationError::Unauthorized(
                "continuation slot is blocked; producer capabilities inactive",
            ));
        }
        let active = self.active_session();
        if active.child_session_id != child_session_id {
            return Err(ContinuationError::Unauthorized(
                "fenced or non-active predecessor cannot submit reports or candidates",
            ));
        }
        if active.resume_forbidden || !active.capabilities_active {
            return Err(ContinuationError::Unauthorized(
                "predecessor capabilities revoked",
            ));
        }
        if active.launch_generation != launch_generation {
            return Err(ContinuationError::Unauthorized(
                "superseded launchGeneration",
            ));
        }
        Ok(active.continuation_index)
    }

    /// Step 1 (`Active` / `SuccessorActive` -> `HandoverCommitted`):
    /// Authenticates caller, checks idempotency before CAS, validates bounds/policy/ownership,
    /// and durably commits the canonical `ContinuationHandoverV1`.
    pub(crate) fn request_continuation(
        &mut self,
        caller: &ContinuationCaller,
        envelope_bytes: &[u8],
        ctx: &RunContext,
    ) -> Result<IdempotentReceipt, ContinuationError> {
        // Authenticate caller and sidecar-derive author before touching state.
        let (derived_author, expected_task_version) = match caller {
            ContinuationCaller::Child {
                child_session_id,
                launch_generation,
                expected_task_version,
            } => {
                self.validate_producer_submission(child_session_id, *launch_generation)?;
                if self.active_session().sidecar_generation != ctx.sidecar_generation {
                    return Err(ContinuationError::Unauthorized(
                        "superseded sidecarGeneration",
                    ));
                }
                (HandoverAuthor::Child, *expected_task_version)
            }
            ContinuationCaller::UserUi {
                expected_task_version,
            } => (HandoverAuthor::User, *expected_task_version),
        };

        // Enforce the bounded envelope size ceiling before allocating/hashing the request
        // fingerprint or consulting the idempotency store.
        if envelope_bytes.len() > MAX_HANDOVER_ENVELOPE_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "handover submission envelope exceeds 16 KiB",
            ));
        }

        // Bind UserUi idempotency lookup to the envelope's original predecessorContinuationIndex
        // so exact UI retries still return their stored durable receipt after current_index
        // advances (while Child callers remain bound to the active unfenced slot).
        let lookup_continuation_index = match derived_author {
            HandoverAuthor::User => envelope_predecessor_continuation_index(envelope_bytes)
                .unwrap_or(self.current_index),
            HandoverAuthor::Child => self.current_index,
        };
        // Check idempotency before CAS (exact retry returns stored receipt; differing payload fails 409).
        let idem_key = IdempotencySlotKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: lookup_continuation_index,
            operation: ContinuationOperation::RequestContinuation,
        };
        let fingerprint = request_fingerprint_for_handover(derived_author, envelope_bytes);
        if let Some(existing) = self.idempotency_store.get(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(existing.receipt.clone());
            }
            return Err(ContinuationError::Conflict(
                "conflicting payload for continuation request idempotency key",
            ));
        }

        // CAS version check.
        if expected_task_version != ctx.current_task_version {
            return Err(ContinuationError::Conflict("stale expectedTaskVersion"));
        }

        // State check: only live Active or SuccessorActive slot may initiate continuation.
        if !matches!(
            self.state,
            ContinuationSlotState::Active | ContinuationSlotState::SuccessorActive
        ) {
            return Err(ContinuationError::Conflict(
                "continuation request not permitted in current slot state",
            ));
        }

        self.validate_run_and_ownership(ctx)?;

        if !self.policy.enabled
            || self.current_index >= self.effective_max_continuations
            || self.current_index >= HARD_MAX_CONTINUATIONS
        {
            return Err(ContinuationError::ContinuationCapExhausted);
        }

        // Seal & validate canonical ContinuationHandoverV1 with sidecar-derived author.
        let handover = ContinuationHandoverV1::seal_from_envelope(envelope_bytes, derived_author)?;
        if handover.source_kind != HandoverSourceKind::OrchestratedChild {
            return Err(ContinuationError::Conflict(
                "orchestrated continuation requires orchestrated_child sourceKind",
            ));
        }
        self.verify_handover_binding(&handover)?;

        let receipt = IdempotentReceipt {
            operation: ContinuationOperation::RequestContinuation,
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: self.current_index,
            handover_id: handover.handover_id.clone(),
            handover_digest: handover.content_digest.clone(),
            continuation_id: None,
        };

        let already_quiesced = self.active_session().terminal_exit_observed
            && !self.active_session().capabilities_active;
        self.committed_handovers.push(handover.clone());
        self.pending_handover = Some(handover);
        self.state = if already_quiesced {
            ContinuationSlotState::Quiescing
        } else {
            ContinuationSlotState::HandoverCommitted
        };
        self.idempotency_store.insert(
            idem_key,
            StoredIdempotencyEntry {
                request_fingerprint: fingerprint,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Allows the user to cancel a pending `manual_only` continuation before predecessor exit
    /// or successor reservation (`HandoverCommitted` -> `Active`).
    pub(crate) fn cancel_pending_manual_continuation(&mut self) -> Result<(), ContinuationError> {
        if self.state != ContinuationSlotState::HandoverCommitted {
            return Err(ContinuationError::Conflict(
                "can only cancel a pending continuation in handover_committed state",
            ));
        }
        if self.policy.mode != ContinuationMode::ManualOnly {
            return Err(ContinuationError::Conflict(
                "cancel_pending_manual_continuation is only valid in manual_only mode",
            ));
        }
        if self.active_session().terminal_exit_observed {
            return Err(ContinuationError::Conflict(
                "cannot cancel after predecessor terminal exit",
            ));
        }
        self.pending_handover = None;
        self.state = if self.current_index == 0 {
            ContinuationSlotState::Active
        } else {
            ContinuationSlotState::SuccessorActive
        };
        self.idempotency_store.remove(&IdempotencySlotKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: self.current_index,
            operation: ContinuationOperation::RequestContinuation,
        });
        Ok(())
    }

    /// Step 2 (`HandoverCommitted` -> `Quiescing`, or normal exit without handover):
    /// Observes terminal process/PTY exit of the active child launch generation and
    /// atomically revokes all of its capabilities. Rejects stale exit observations from
    /// prior launch generations (which share the same `child_session_id` across exact
    /// resume). Never advances task dependencies.
    pub(crate) fn observe_predecessor_exit(
        &mut self,
        child_session_id: &str,
        launch_generation: u64,
    ) -> Result<(), ContinuationError> {
        let active = &mut self.sessions[usize::from(self.current_index)];
        if active.child_session_id != child_session_id {
            return Err(ContinuationError::Conflict(
                "observed exit does not match active childSessionId",
            ));
        }
        if active.launch_generation != launch_generation {
            return Err(ContinuationError::Conflict(
                "observed exit does not match active launchGeneration",
            ));
        }
        active.terminal_exit_observed = true;
        active.capabilities_active = false;
        if self.state == ContinuationSlotState::HandoverCommitted {
            self.state = ContinuationSlotState::Quiescing;
        }
        Ok(())
    }

    /// Step 3 (`Quiescing` -> `SuccessorReserved`):
    /// Revalidates gate, grant, ownership, cap, and live-child capacity, then atomically
    /// commits the durable successor reservation BEFORE spawn and permanently fences all
    /// predecessors (`index <= current_index`).
    pub(crate) fn reserve_successor(
        &mut self,
        target_continuation_index: u8,
        trigger: ReserveTrigger,
        successor_continuation_id: &str,
        ctx: &RunContext,
    ) -> Result<IdempotentReceipt, ContinuationError> {
        validate_id(successor_continuation_id, "successorContinuationId")?;

        let idem_key = IdempotencySlotKey {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: target_continuation_index,
            operation: ContinuationOperation::ReserveSuccessor,
        };
        let fingerprint = request_fingerprint_for_reserve(trigger, successor_continuation_id);
        if let Some(existing) = self.idempotency_store.get(&idem_key) {
            if existing.request_fingerprint == fingerprint {
                return Ok(existing.receipt.clone());
            }
            return Err(ContinuationError::Conflict(
                "conflicting payload for successor reservation idempotency key",
            ));
        }

        let next_index = self
            .current_index
            .checked_add(1)
            .ok_or(ContinuationError::ContinuationCapExhausted)?;
        if target_continuation_index != next_index {
            return Err(ContinuationError::Conflict(
                "target continuationIndex does not match next continuation slot",
            ));
        }

        // Predecessor must be observed terminal and capabilities revoked.
        let active = self.active_session();
        if !active.terminal_exit_observed || active.capabilities_active {
            return Err(ContinuationError::Conflict(
                "predecessor child is still live; quiescence required before reservation",
            ));
        }

        if self.state != ContinuationSlotState::Quiescing {
            return Err(ContinuationError::Conflict(
                "reserve_successor requires quiescing state",
            ));
        }

        // Plan revocation or run cancellation transitions to Blocked and retains handover as history only.
        if !ctx.plan_grant_active || ctx.run_cancelled {
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled);
            return Err(ContinuationError::PlanRevokedOrCancelled);
        }
        if ctx.task_failed_or_blocked {
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PolicyOrOwnershipViolation);
            return Err(ContinuationError::Conflict(
                "failed or blocked task cannot rotate",
            ));
        }

        // Revalidate workspace & worktree ownership bindings.
        // Intentionally returns a retryable Conflict without transitioning to Blocked:
        // predecessor fencing has not occurred yet, so a misrouted/stale caller context
        // cannot permanently poison the slot before reservation commits. (By contrast,
        // `attach_successor_child` transitions to Blocked(PolicyOrOwnershipViolation)
        // because the predecessor is already permanently fenced once reserved.)
        if ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            return Err(ContinuationError::Conflict(
                "workspace or worktree ownership binding mismatch",
            ));
        }

        // Revalidate continuation policy and mode gate.
        if !self.policy.enabled
            || self.current_index >= self.effective_max_continuations
            || next_index > HARD_MAX_CONTINUATIONS
        {
            self.state = ContinuationSlotState::Blocked(BlockReason::ContinuationCapExhausted);
            return Err(ContinuationError::ContinuationCapExhausted);
        }

        if trigger == ReserveTrigger::AutoOnTerminalCheckpoint {
            if self.policy.mode != ContinuationMode::AutoOnTerminalCheckpoint {
                return Err(ContinuationError::Conflict(
                    "auto_on_terminal_checkpoint not enabled in approved plan policy",
                ));
            }
            if !ctx.adapter_qualified_for_auto {
                return Err(ContinuationError::AdapterNotQualifiedForAuto);
            }
        }

        // Revalidate live-child ceiling (1..=16), accounting for other live children & unattached reservations.
        if !(MIN_LIVE_CHILD_CEILING..=MAX_LIVE_CHILD_CEILING).contains(&ctx.live_child_ceiling) {
            return Err(ContinuationError::Invalid(
                "live_child_ceiling out of bounds (1..=16)",
            ));
        }
        let projected_slots = ctx
            .other_live_children_and_reservations
            .saturating_add(self.occupied_capacity_slots())
            .saturating_add(1);
        if projected_slots > ctx.live_child_ceiling {
            self.state = ContinuationSlotState::Blocked(BlockReason::CapacityExhausted);
            return Err(ContinuationError::CapacityExhausted);
        }

        let handover = self
            .pending_handover
            .as_ref()
            .ok_or(ContinuationError::Conflict("no committed handover pending"))?;
        handover.verify()?;

        if self
            .sessions
            .iter()
            .any(|s| s.continuation_id == successor_continuation_id)
        {
            return Err(ContinuationError::Conflict(
                "successor continuationId must be unique",
            ));
        }

        let reservation = SuccessorReservation {
            reservation_id: self.identity.reservation_id.clone(),
            continuation_index: next_index,
            continuation_id: successor_continuation_id.to_owned(),
            handover_id: handover.handover_id.clone(),
            handover_digest: handover.content_digest.clone(),
            configuration_digest: self.identity.configuration_digest.clone(),
            attached_child_session_id: None,
        };

        // Permanently fence every predecessor (index <= current_index).
        for session in &mut self.sessions {
            session.capabilities_active = false;
            session.resume_forbidden = true;
        }
        // Supersede any pending unfinalized #744 result candidates from predecessors.
        self.supersede_pending_candidates_through(self.current_index);

        let receipt = IdempotentReceipt {
            operation: ContinuationOperation::ReserveSuccessor,
            reservation_id: reservation.reservation_id.clone(),
            continuation_index: reservation.continuation_index,
            handover_id: reservation.handover_id.clone(),
            handover_digest: reservation.handover_digest.clone(),
            continuation_id: Some(reservation.continuation_id.clone()),
        };

        self.pending_reservation = Some(reservation);
        self.state = ContinuationSlotState::SuccessorReserved;
        self.idempotency_store.insert(
            idem_key,
            StoredIdempotencyEntry {
                request_fingerprint: fingerprint,
                receipt: receipt.clone(),
            },
        );
        Ok(receipt)
    }

    /// Step 4 (`SuccessorReserved` -> `SuccessorActive`):
    /// Revalidates current run/plan/ownership authority and delivered handover bytes against
    /// the pinned `handover_digest`, then attaches the unique successor child session.
    pub(crate) fn attach_successor_child(
        &mut self,
        child_session_id: &str,
        native_session_id: Option<String>,
        delivered_handover_bytes: &[u8],
        ctx: &RunContext,
    ) -> Result<&SlotRuntimeSession, ContinuationError> {
        validate_id(child_session_id, "childSessionId")?;
        if self.state != ContinuationSlotState::SuccessorReserved {
            return Err(ContinuationError::Conflict(
                "attach_successor_child requires successor_reserved state",
            ));
        }
        // Revalidate authority before activating the successor; retain blocked reservation if revoked.
        if !ctx.plan_grant_active || ctx.run_cancelled {
            if let Some(reservation) = self.pending_reservation.take() {
                self.retained_blocked_reservations.push(reservation);
            }
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled);
            return Err(ContinuationError::PlanRevokedOrCancelled);
        }
        if ctx.task_failed_or_blocked
            || ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            if let Some(reservation) = self.pending_reservation.take() {
                self.retained_blocked_reservations.push(reservation);
            }
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PolicyOrOwnershipViolation);
            return Err(ContinuationError::Conflict(
                "task state or ownership invalid at successor activation",
            ));
        }

        let reservation = self
            .pending_reservation
            .as_ref()
            .ok_or(ContinuationError::Conflict("missing pending reservation"))?;
        if self
            .sessions
            .iter()
            .any(|s| s.child_session_id == child_session_id)
        {
            return Err(ContinuationError::Conflict(
                "successor childSessionId must be unique",
            ));
        }

        // Revalidate that delivered handover bytes are bounded and match the pinned digest.
        if delivered_handover_bytes.len() > MAX_HANDOVER_ENVELOPE_BYTES {
            return Err(ContinuationError::PayloadTooLarge(
                "delivered handover exceeds 16 KiB",
            ));
        }
        let delivered: ContinuationHandoverV1 = serde_json::from_slice(delivered_handover_bytes)
            .map_err(|_| ContinuationError::Invalid("malformed delivered handover"))?;
        delivered.verify()?;
        if delivered.handover_id != reservation.handover_id
            || delivered.content_digest != reservation.handover_digest
        {
            return Err(ContinuationError::Conflict(
                "delivered handover does not match pinned reservation digest",
            ));
        }

        let next_index = reservation.continuation_index;
        let continuation_id = reservation.continuation_id.clone();

        self.sessions.push(SlotRuntimeSession {
            continuation_index: next_index,
            continuation_id,
            child_session_id: child_session_id.to_owned(),
            native_session_id,
            launch_generation: 1,
            sidecar_generation: ctx.sidecar_generation,
            capabilities_active: true,
            terminal_exit_observed: false,
            resume_forbidden: false,
        });
        self.current_index = next_index;
        self.pending_handover = None;
        self.pending_reservation = None;
        self.state = ContinuationSlotState::SuccessorActive;

        Ok(self.active_session())
    }

    /// Crash / interrupted-launch recovery on sidecar restart.
    /// Revalidates current run/plan/task/ownership authority before restoring capabilities,
    /// then attaches an existing child ONLY when durable proof matches exact
    /// `(reservationId, continuationIndex, continuationId, configurationDigest)`.
    /// Otherwise transitions to `Blocked(...)` and retains the reservation slot
    /// (continuing to consume capacity) without auto-spawning.
    pub(crate) fn recover_after_restart(
        &mut self,
        ctx: &RunContext,
        verified_attachment: Option<&VerifiedChildAttachment>,
    ) -> ContinuationSlotState {
        if self.state != ContinuationSlotState::SuccessorReserved {
            return self.state;
        }
        let Some(reservation) = self.pending_reservation.take() else {
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::InterruptedLaunchRecovery);
            return self.state;
        };

        // Revalidate current authority before restoring capabilities or activating a recovered child.
        if !ctx.plan_grant_active || ctx.run_cancelled {
            self.retained_blocked_reservations.push(reservation);
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PlanRevokedOrCancelled);
            return self.state;
        }
        if ctx.task_failed_or_blocked
            || ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            self.retained_blocked_reservations.push(reservation);
            self.pending_handover = None;
            self.state = ContinuationSlotState::Blocked(BlockReason::PolicyOrOwnershipViolation);
            return self.state;
        }

        if let Some(proof) = verified_attachment {
            let exact_match = validate_id(&proof.child_session_id, "childSessionId").is_ok()
                && proof.launch_generation >= 1
                && proof.reservation_id == reservation.reservation_id
                && proof.continuation_index == reservation.continuation_index
                && proof.continuation_id == reservation.continuation_id
                && proof.configuration_digest == reservation.configuration_digest
                && !self
                    .sessions
                    .iter()
                    .any(|s| s.child_session_id == proof.child_session_id);
            if exact_match {
                self.sessions.push(SlotRuntimeSession {
                    continuation_index: reservation.continuation_index,
                    continuation_id: reservation.continuation_id,
                    child_session_id: proof.child_session_id.clone(),
                    native_session_id: proof.native_session_id.clone(),
                    launch_generation: proof.launch_generation,
                    sidecar_generation: ctx.sidecar_generation,
                    capabilities_active: true,
                    terminal_exit_observed: false,
                    resume_forbidden: false,
                });
                self.current_index = reservation.continuation_index;
                self.pending_handover = None;
                self.state = ContinuationSlotState::SuccessorActive;
                return self.state;
            }
        }

        // Ambiguous or missing attachment: transition to Blocked and retain reservation slot.
        self.retained_blocked_reservations.push(reservation);
        self.pending_handover = None;
        self.state = ContinuationSlotState::Blocked(BlockReason::InterruptedLaunchRecovery);
        self.state
    }

    /// Exact native resume gate:
    /// - Permanently denied for any fenced predecessor (`resume_forbidden == true`),
    ///   even after the successor ends.
    /// - Revalidates current run/plan/task/ownership authority before restoring capabilities.
    /// - Permitted for the current unfenced session, minting a new `launch_generation`
    ///   on the same `continuation_index` and `child_session_id`.
    pub(crate) fn authorize_exact_resume(
        &mut self,
        child_session_id: &str,
        ctx: &RunContext,
    ) -> Result<&SlotRuntimeSession, ContinuationError> {
        if let ContinuationSlotState::Blocked(reason) = self.state {
            return match reason {
                BlockReason::PlanRevokedOrCancelled => {
                    Err(ContinuationError::PlanRevokedOrCancelled)
                }
                _ => Err(ContinuationError::Conflict(
                    "cannot resume while continuation slot is blocked",
                )),
            };
        }
        let Some(pos) = self
            .sessions
            .iter()
            .position(|s| s.child_session_id == child_session_id)
        else {
            return Err(ContinuationError::Conflict("unknown childSessionId"));
        };
        if self.sessions[pos].resume_forbidden {
            return Err(ContinuationError::PredecessorResumeForbidden);
        }
        if pos != usize::from(self.current_index) {
            return Err(ContinuationError::PredecessorResumeForbidden);
        }
        self.validate_run_and_ownership(ctx)?;
        if !(MIN_LIVE_CHILD_CEILING..=MAX_LIVE_CHILD_CEILING).contains(&ctx.live_child_ceiling) {
            return Err(ContinuationError::Invalid(
                "live_child_ceiling out of bounds (1..=16)",
            ));
        }
        let additional_slot = usize::from(self.sessions[pos].terminal_exit_observed);
        let projected_slots = ctx
            .other_live_children_and_reservations
            .saturating_add(self.occupied_capacity_slots())
            .saturating_add(additional_slot);
        if projected_slots > ctx.live_child_ceiling {
            return Err(ContinuationError::CapacityExhausted);
        }
        let next_launch_generation = self.sessions[pos]
            .launch_generation
            .checked_add(1)
            .ok_or(ContinuationError::Conflict("launchGeneration overflow"))?;
        let session = &mut self.sessions[pos];
        session.launch_generation = next_launch_generation;
        session.sidecar_generation = ctx.sidecar_generation;
        session.terminal_exit_observed = false;
        session.capabilities_active = true;
        // Supersede any pending unfinalized #744 result candidates from the prior launch
        // generation so stale path-backed evidence cannot remain eligible after exact resume.
        self.supersede_pending_candidates_through(self.current_index);
        // Reconcile any pre-reservation pending handover so the resumed launch
        // cannot be stranded in Quiescing or consume an outdated handover.
        if matches!(
            self.state,
            ContinuationSlotState::HandoverCommitted | ContinuationSlotState::Quiescing
        ) {
            self.pending_handover = None;
            self.idempotency_store.remove(&IdempotencySlotKey {
                reservation_id: self.identity.reservation_id.clone(),
                continuation_index: self.current_index,
                operation: ContinuationOperation::RequestContinuation,
            });
            self.state = if self.current_index == 0 {
                ContinuationSlotState::Active
            } else {
                ContinuationSlotState::SuccessorActive
            };
        }
        Ok(&self.sessions[pos])
    }

    fn supersede_pending_candidates_through(&mut self, max_index: u8) {
        let stale_candidates: Vec<String> = self
            .pending_result_candidates
            .iter()
            .filter_map(|(id, idx)| (*idx <= max_index).then_some(id.clone()))
            .collect();
        for cid in stale_candidates {
            self.pending_result_candidates.remove(&cid);
            self.superseded_result_candidates.insert(cid);
        }
    }

    fn validate_run_and_ownership(&self, ctx: &RunContext) -> Result<(), ContinuationError> {
        if !ctx.plan_grant_active || ctx.run_cancelled {
            return Err(ContinuationError::PlanRevokedOrCancelled);
        }
        if ctx.task_failed_or_blocked {
            return Err(ContinuationError::Conflict(
                "failed or blocked task cannot rotate",
            ));
        }
        if ctx.workspace_id != self.identity.workspace_id
            || ctx.repository_binding_digest != self.identity.repository_binding_digest
            || ctx.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            return Err(ContinuationError::Conflict(
                "workspace or worktree ownership binding mismatch",
            ));
        }
        Ok(())
    }

    fn verify_handover_binding(
        &self,
        handover: &ContinuationHandoverV1,
    ) -> Result<(), ContinuationError> {
        let active = self.active_session();
        let b = &handover.source_binding;
        if b.workspace_id != self.identity.workspace_id
            || b.predecessor_session_id != active.child_session_id
            || b.predecessor_continuation_index != active.continuation_index
            || b.predecessor_launch_generation != active.launch_generation
            || b.repository_binding_digest != self.identity.repository_binding_digest
            || b.source_worktree_binding_digest != self.identity.source_worktree_binding_digest
        {
            return Err(ContinuationError::Conflict(
                "handover sourceBinding does not match active slot identity",
            ));
        }
        let orch = b.orchestrated.as_ref().ok_or(ContinuationError::Conflict(
            "missing orchestrated binding on handover",
        ))?;
        if orch.run_id != self.identity.run_id
            || orch.plan_id != self.identity.plan_id
            || orch.plan_revision != self.identity.plan_revision
            || orch.task_id != self.identity.task_id
            || orch.reservation_id != self.identity.reservation_id
            || orch.configuration_digest != self.identity.configuration_digest
        {
            return Err(ContinuationError::Conflict(
                "handover orchestrated binding does not match logical attempt",
            ));
        }
        Ok(())
    }
}

#[derive(serde::Deserialize)]
struct EnvelopeSlotHint {
    #[serde(rename = "sourceBinding")]
    source_binding: SourceBindingSlotHint,
}

#[derive(serde::Deserialize)]
struct SourceBindingSlotHint {
    #[serde(rename = "predecessorContinuationIndex")]
    predecessor_continuation_index: u8,
}

fn envelope_predecessor_continuation_index(envelope_bytes: &[u8]) -> Option<u8> {
    serde_json::from_slice::<EnvelopeSlotHint>(envelope_bytes)
        .ok()
        .map(|hint| hint.source_binding.predecessor_continuation_index)
}

fn request_fingerprint_for_handover(author: HandoverAuthor, envelope_bytes: &[u8]) -> String {
    let tag = match author {
        HandoverAuthor::Child => b"child\n" as &[u8],
        HandoverAuthor::User => b"user\n" as &[u8],
    };
    let mut preimage = Vec::with_capacity(tag.len() + envelope_bytes.len());
    preimage.extend_from_slice(tag);
    preimage.extend_from_slice(envelope_bytes);
    sha256_hex(&preimage)
}

fn request_fingerprint_for_reserve(
    trigger: ReserveTrigger,
    successor_continuation_id: &str,
) -> String {
    let tag = match trigger {
        ReserveTrigger::ManualQuiescenceAck => b"manual\n" as &[u8],
        ReserveTrigger::AutoOnTerminalCheckpoint => b"auto\n" as &[u8],
    };
    let mut preimage = Vec::with_capacity(tag.len() + successor_continuation_id.len());
    preimage.extend_from_slice(tag);
    preimage.extend_from_slice(successor_continuation_id.as_bytes());
    sha256_hex(&preimage)
}
