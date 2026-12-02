//! Dormant process-local configuration capture owner and checked `u64` epoch
//! enrollment for Stage 2 of Codex capture qualification (#2317).
//!
//! Enforces two simultaneous zero-inversion invariants:
//! 1. `fence` is a strict leaf lock (out-degree 0): no closure, I/O, `await`,
//!    `Condvar`, or other lock is ever acquired while `fence` is held.
//! 2. Every enrolled writer acquires a nonblocking `MutationToken` at Level 0
//!    before entering any legacy lock lane, immediately releases `fence`, and
//!    resolves/drops the token only after all legacy guards are released.
//!
//! Ordinary/manual flows are never blocked or denied by this owner, even when
//! `uncertain` or `exhausted` is latched.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::codex_capture_producer::EvidenceOwnerToken;

#[cfg(not(target_os = "macos"))]
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartupEnvironmentIdentity {
    pub(crate) home_dir: Option<PathBuf>,
    pub(crate) scripts_source_dir: Option<PathBuf>,
    pub(crate) build_identity: [u8; 32],
}

impl StartupEnvironmentIdentity {
    pub(crate) fn current() -> Self {
        Self {
            home_dir: dirs::home_dir(),
            scripts_source_dir: crate::harness_integration_application::scripts_source_dir_opt(),
            build_identity: current_build_identity(),
        }
    }
}

fn current_build_identity() -> [u8; 32] {
    #[cfg(target_os = "macos")]
    {
        super::codex_capture_owner::build_identity()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut hash = Sha256::new();
        let profile: &[u8] = if cfg!(debug_assertions) {
            b"debug"
        } else {
            b"release"
        };
        let fields: [&[u8]; 10] = [
            b"orkworks:capture-owner-build:v1",
            env!("CARGO_PKG_NAME").as_bytes(),
            env!("CARGO_PKG_VERSION").as_bytes(),
            std::env::consts::OS.as_bytes(),
            std::env::consts::ARCH.as_bytes(),
            profile,
            include_bytes!("../../scripts/session-metadata.py"),
            include_bytes!("../../scripts/report-harness-event.sh"),
            include_bytes!("../../scripts/report-harness-event.ps1"),
            include_bytes!("../../scripts/codex-completion-report.py"),
        ];
        for field in fields {
            hash.update((field.len() as u64).to_be_bytes());
            hash.update(field);
        }
        hash.finalize().into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MutationKind {
    HarnessStore,
    WorkspaceActiveSelection,
    WorkspaceOpenOrReplace,
    WorkspaceSessionMemory,
    IntegrationMutation,
    HookObservation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UncertaintyReason {
    StartupInvalidHarnessDocument,
    HarnessStoreWriteFailure,
    WorkspaceAdoptionOrPartialFailure,
    ActiveSelectionPartialFailure,
    WorkspaceMemoryWriteFailure,
    IntegrationPartialFailure,
    HookObservationWriteFailure,
    DroppedBeforeCompletion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Consumed by Stage 2 fault tests and future Stage 3 producer.
pub(crate) enum CaptureUnavailable {
    WriterInFlight,
    Uncertain(UncertaintyReason),
    EpochExhausted,
    OwnerReplaced,
    EpochChanged,
    WorkspaceGenerationChanged,
    EnvironmentReplaced,
    IncompleteRecoveryProof,
    PublicationCapacityExceeded,
    NotPublished,
    NativeAttemptBusy,
    NativeAttemptChanged,
    NativeRegistrationChanged,
}

pub(crate) const MAX_PUBLISHED_CAPTURES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Consumed by Stage 2 fault tests and future Stage 3 producer.
pub(crate) struct CaptureFenceSnapshot {
    pub(crate) owner_id: uuid::Uuid,
    pub(crate) epoch: u64,
    pub(crate) workspace_generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Consumed by Stage 2 recovery tests and future Stage 3 recovery.
pub(crate) struct QualifiedRecoveryProof {
    pub(crate) catalog_verified: bool,
    pub(crate) workspace_verified: bool,
    pub(crate) hook_observation_verified: bool,
    pub(crate) probe_cache_verified: bool,
}

impl QualifiedRecoveryProof {
    #[allow(dead_code)]
    pub(crate) const fn is_complete(&self) -> bool {
        self.catalog_verified
            && self.workspace_verified
            && self.hook_observation_verified
            && self.probe_cache_verified
    }
}

// The fence retains identity tokens only. The qualification owner must dispose
// of its executable and confirm process cleanup outside this leaf lock.
#[derive(Clone, Debug)]
pub(super) struct NativeCustodyPair {
    pub(super) evidence: EvidenceOwnerToken,
    pub(super) executable: EvidenceOwnerToken,
}

impl NativeCustodyPair {
    fn matches(&self, other: &Self) -> bool {
        self.evidence.ptr_eq(&other.evidence) && self.executable.ptr_eq(&other.executable)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NativeCustodyAttempt {
    id: uuid::Uuid,
    pub(super) snapshot: CaptureFenceSnapshot,
}

#[derive(Clone, Debug)]
pub(super) struct NativeCustodyRegistration {
    pub(super) snapshot: CaptureFenceSnapshot,
    pub(super) pair: NativeCustodyPair,
}

impl NativeCustodyRegistration {
    fn matches(&self, snapshot: &CaptureFenceSnapshot, pair: &NativeCustodyPair) -> bool {
        &self.snapshot == snapshot && self.pair.matches(pair)
    }
}

#[derive(Debug)]
pub(super) struct NativeCustodyReservation {
    pub(super) attempt: NativeCustodyAttempt,
    pub(super) withdrawn: Option<NativeCustodyRegistration>,
}

#[allow(dead_code)] // The dormant qualification operation will own these transitions.
enum NativeCustodyFence {
    Idle,
    Reserved {
        attempt: NativeCustodyAttempt,
        pending_disposal: Option<NativeCustodyRegistration>,
    },
    Registered(NativeCustodyRegistration),
    Draining(NativeCustodyRegistration),
}

impl NativeCustodyFence {
    fn check_attempt(&self, expected: &NativeCustodyAttempt) -> Result<(), CaptureUnavailable> {
        match self {
            Self::Reserved {
                attempt,
                pending_disposal,
            } if attempt == expected => {
                if pending_disposal.is_some() {
                    Err(CaptureUnavailable::NativeAttemptBusy)
                } else {
                    Ok(())
                }
            }
            _ => Err(CaptureUnavailable::NativeAttemptChanged),
        }
    }

    fn check_registration(
        &self,
        expected: &CaptureFenceSnapshot,
        pair: &NativeCustodyPair,
    ) -> Result<(), CaptureUnavailable> {
        match self {
            Self::Registered(current) if current.matches(expected, pair) => Ok(()),
            _ => Err(CaptureUnavailable::NativeRegistrationChanged),
        }
    }
}

struct CaptureOwnerState {
    epoch: u64,
    workspace_generation: u64,
    in_flight_writers: usize,
    uncertain: Option<UncertaintyReason>,
    exhausted: bool,
    published_captures: HashMap<uuid::Uuid, CaptureFenceSnapshot>,
    native_custody: NativeCustodyFence,
}

impl CaptureOwnerState {
    fn bump_epoch(&mut self) {
        self.published_captures.clear();
        match self.epoch.checked_add(1) {
            Some(next) => self.epoch = next,
            None => self.exhausted = true,
        }
    }

    fn bump_workspace_generation(&mut self) {
        self.published_captures.clear();
        match self.workspace_generation.checked_add(1) {
            Some(next) => self.workspace_generation = next,
            None => self.exhausted = true,
        }
    }

    fn check_available(&self) -> Result<(), CaptureUnavailable> {
        if self.exhausted {
            return Err(CaptureUnavailable::EpochExhausted);
        }
        if self.in_flight_writers > 0 {
            return Err(CaptureUnavailable::WriterInFlight);
        }
        if let Some(reason) = self.uncertain {
            return Err(CaptureUnavailable::Uncertain(reason));
        }
        Ok(())
    }

    fn check_snapshot(&self, snapshot: &CaptureFenceSnapshot) -> Result<(), CaptureUnavailable> {
        self.check_available()?;
        if self.epoch != snapshot.epoch {
            return Err(CaptureUnavailable::EpochChanged);
        }
        if self.workspace_generation != snapshot.workspace_generation {
            return Err(CaptureUnavailable::WorkspaceGenerationChanged);
        }
        Ok(())
    }
}

pub(crate) struct ConfigurationCaptureOwner {
    owner_id: uuid::Uuid,
    startup_env: StartupEnvironmentIdentity,
    fence: Mutex<CaptureOwnerState>,
}

impl ConfigurationCaptureOwner {
    pub(crate) fn new_startup(
        startup_env: StartupEnvironmentIdentity,
        startup_harness_error: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            owner_id: uuid::Uuid::new_v4(),
            startup_env,
            fence: Mutex::new(CaptureOwnerState {
                epoch: 1,
                workspace_generation: 0,
                in_flight_writers: 0,
                uncertain: startup_harness_error
                    .then_some(UncertaintyReason::StartupInvalidHarnessDocument),
                exhausted: false,
                published_captures: HashMap::new(),
                native_custody: NativeCustodyFence::Idle,
            }),
        })
    }

    #[allow(dead_code)]
    pub(crate) fn new_replacement(startup_env: StartupEnvironmentIdentity) -> Arc<Self> {
        Self::new_startup(startup_env, false)
    }

    #[cfg(test)]
    pub(crate) fn new_for_tests() -> Arc<Self> {
        Self::new_startup(StartupEnvironmentIdentity::current(), false)
    }

    #[allow(dead_code)]
    pub(crate) fn owner_id(&self) -> uuid::Uuid {
        self.owner_id
    }

    #[allow(dead_code)]
    pub(crate) fn startup_env(&self) -> &StartupEnvironmentIdentity {
        &self.startup_env
    }

    /// Acquires a nonblocking Level-0 RAII mutation token BEFORE any legacy
    /// lock or I/O. Advances the checked `u64` epoch (latching `exhausted` on
    /// `u64::MAX`), increments `in_flight_writers`, and releases `fence`
    /// immediately. Never blocks or denies ordinary/manual writers.
    pub(crate) fn begin_mutation(self: &Arc<Self>, _kind: MutationKind) -> MutationToken {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.bump_epoch();
        match state.in_flight_writers.checked_add(1) {
            Some(next) => state.in_flight_writers = next,
            None => {
                state.exhausted = true;
                state.in_flight_writers = usize::MAX;
            }
        }
        drop(state);
        MutationToken {
            owner: Arc::clone(self),
            resolved: false,
        }
    }

    /// Invalidates cached/in-flight captures when external evidence (e.g.,
    /// `VersionProbeCache`) is bumped. Call ONLY from lock-free call sites
    /// (never while holding `projection_lock`, `workspace`, or store locks).
    pub(crate) fn invalidate_external_evidence(&self) {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.bump_epoch();
    }

    #[allow(dead_code)]
    pub(crate) fn snapshot_if_available(&self) -> Result<CaptureFenceSnapshot, CaptureUnavailable> {
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_available()?;
        Ok(CaptureFenceSnapshot {
            owner_id: self.owner_id,
            epoch: state.epoch,
            workspace_generation: state.workspace_generation,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn snapshot_if_available_matching_env(
        &self,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<CaptureFenceSnapshot, CaptureUnavailable> {
        if live_env != &self.startup_env {
            return Err(CaptureUnavailable::EnvironmentReplaced);
        }
        self.snapshot_if_available()
    }

    fn check_identity(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<(), CaptureUnavailable> {
        if snapshot.owner_id != self.owner_id {
            return Err(CaptureUnavailable::OwnerReplaced);
        }
        if live_env != &self.startup_env {
            return Err(CaptureUnavailable::EnvironmentReplaced);
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn verify_publication(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(snapshot, live_env)?;
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_snapshot(snapshot)
    }

    /// Reserve an explicit qualification against the current owner and workspace.
    /// If replacing a registration, return its identity and require confirmed
    /// disposal before the new attempt can proceed.
    #[allow(dead_code)]
    pub(super) fn reserve_native_attempt(
        &self,
        expected: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<NativeCustodyReservation, CaptureUnavailable> {
        self.check_identity(expected, live_env)?;
        let id = uuid::Uuid::new_v4();
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_snapshot(expected)?;
        if state.workspace_generation == 0 {
            return Err(CaptureUnavailable::WorkspaceGenerationChanged);
        }
        let withdrawn = match &state.native_custody {
            NativeCustodyFence::Idle => None,
            NativeCustodyFence::Registered(registration) => Some(registration.clone()),
            NativeCustodyFence::Reserved { .. } | NativeCustodyFence::Draining(_) => {
                return Err(CaptureUnavailable::NativeAttemptBusy);
            }
        };
        // Do not withdraw anything if no valid epoch remains for admission.
        if state.epoch == u64::MAX || (withdrawn.is_some() && state.epoch == u64::MAX - 1) {
            return Err(CaptureUnavailable::EpochExhausted);
        }
        if withdrawn.is_some() {
            state.bump_epoch();
        }
        let attempt = NativeCustodyAttempt {
            id,
            snapshot: CaptureFenceSnapshot {
                owner_id: self.owner_id,
                epoch: state.epoch,
                workspace_generation: state.workspace_generation,
            },
        };
        state.native_custody = NativeCustodyFence::Reserved {
            attempt,
            pending_disposal: withdrawn.clone(),
        };
        Ok(NativeCustodyReservation { attempt, withdrawn })
    }

    /// Confirm disposal of the exact withdrawn registration outside the fence.
    #[allow(dead_code)]
    pub(super) fn confirm_native_replacement(
        &self,
        expected: &NativeCustodyAttempt,
        withdrawn: &NativeCustodyRegistration,
    ) -> bool {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        let NativeCustodyFence::Reserved {
            attempt,
            pending_disposal,
        } = &mut state.native_custody
        else {
            return false;
        };
        if attempt != expected
            || !pending_disposal
                .as_ref()
                .is_some_and(|current| current.matches(&withdrawn.snapshot, &withdrawn.pair))
        {
            return false;
        }
        *pending_disposal = None;
        true
    }

    #[allow(dead_code)]
    pub(super) fn verify_native_attempt(
        &self,
        attempt: &NativeCustodyAttempt,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(&attempt.snapshot, live_env)?;
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.native_custody.check_attempt(attempt)?;
        state.check_snapshot(&attempt.snapshot)
    }

    /// Publish tokens only after the qualification owner has completed its
    /// probes, confirmed cleanup, and established live executable custody.
    #[allow(dead_code)]
    pub(super) fn register_native_attempt(
        &self,
        attempt: &NativeCustodyAttempt,
        live_env: &StartupEnvironmentIdentity,
        pair: &NativeCustodyPair,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(&attempt.snapshot, live_env)?;
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.native_custody.check_attempt(attempt)?;
        state.check_snapshot(&attempt.snapshot)?;
        state.native_custody = NativeCustodyFence::Registered(NativeCustodyRegistration {
            snapshot: attempt.snapshot,
            pair: pair.clone(),
        });
        Ok(())
    }

    /// The caller invokes this only after confirmed child/descriptor cleanup.
    /// A failed or cancelled attempt with uncertain cleanup remains reserved.
    #[allow(dead_code)]
    pub(super) fn settle_native_failure(&self, attempt: &NativeCustodyAttempt) -> bool {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        if state.native_custody.check_attempt(attempt).is_err() {
            return false;
        }
        state.native_custody = NativeCustodyFence::Idle;
        true
    }

    #[allow(dead_code)]
    pub(super) fn verify_native_registration(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        pair: &NativeCustodyPair,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(snapshot, live_env)?;
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_snapshot(snapshot)?;
        state.native_custody.check_registration(snapshot, pair)
    }

    /// Revoke an observed mismatch before disposing of the custody. Stale
    /// observations cannot withdraw a replacement or bump its epoch.
    #[allow(dead_code)]
    pub(super) fn withdraw_native_registration(
        &self,
        snapshot: &CaptureFenceSnapshot,
        pair: &NativeCustodyPair,
    ) -> bool {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        if snapshot.owner_id != self.owner_id
            || state
                .native_custody
                .check_registration(snapshot, pair)
                .is_err()
        {
            return false;
        }
        state.native_custody = NativeCustodyFence::Draining(NativeCustodyRegistration {
            snapshot: *snapshot,
            pair: pair.clone(),
        });
        // A controlled change already invalidated previews at an old epoch.
        if state.epoch == snapshot.epoch
            && state.workspace_generation == snapshot.workspace_generation
        {
            state.bump_epoch();
        }
        true
    }

    /// Keep other attempts out until the withdrawn descriptor is disposed.
    #[allow(dead_code)]
    pub(super) fn settle_native_withdrawal(
        &self,
        snapshot: &CaptureFenceSnapshot,
        pair: &NativeCustodyPair,
    ) -> bool {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(
            &state.native_custody,
            NativeCustodyFence::Draining(current) if current.matches(snapshot, pair)
        ) {
            return false;
        }
        state.native_custody = NativeCustodyFence::Idle;
        true
    }

    /// Atomically verifies the snapshot and registers a preview under the
    /// leaf fence. Stage 4A adds the registered native pair to this join.
    #[allow(dead_code)]
    pub(crate) fn publish_if_current(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        preview_id: uuid::Uuid,
    ) -> Result<(), CaptureUnavailable> {
        self.publish_current(snapshot, live_env, preview_id, None)
    }

    #[allow(dead_code)]
    pub(super) fn publish_native_if_current(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        preview_id: uuid::Uuid,
        pair: &NativeCustodyPair,
    ) -> Result<(), CaptureUnavailable> {
        self.publish_current(snapshot, live_env, preview_id, Some(pair))
    }

    fn publish_current(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        preview_id: uuid::Uuid,
        pair: Option<&NativeCustodyPair>,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(snapshot, live_env)?;
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_snapshot(snapshot)?;
        if let Some(pair) = pair {
            state.native_custody.check_registration(snapshot, pair)?;
        }
        if state.published_captures.contains_key(&preview_id)
            || state.published_captures.len() >= MAX_PUBLISHED_CAPTURES
        {
            return Err(CaptureUnavailable::PublicationCapacityExceeded);
        }
        state.published_captures.insert(preview_id, *snapshot);
        Ok(())
    }

    /// Verify that a preview remains published at its original snapshot.
    #[allow(dead_code)]
    pub(crate) fn verify_published(
        &self,
        preview_id: uuid::Uuid,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<(), CaptureUnavailable> {
        self.verify_current(preview_id, snapshot, live_env, None)
    }

    #[allow(dead_code)]
    pub(super) fn verify_native_published(
        &self,
        preview_id: uuid::Uuid,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        pair: &NativeCustodyPair,
    ) -> Result<(), CaptureUnavailable> {
        self.verify_current(preview_id, snapshot, live_env, Some(pair))
    }

    fn verify_current(
        &self,
        preview_id: uuid::Uuid,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        pair: Option<&NativeCustodyPair>,
    ) -> Result<(), CaptureUnavailable> {
        self.check_identity(snapshot, live_env)?;
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_snapshot(snapshot)?;
        if let Some(pair) = pair {
            state.native_custody.check_registration(snapshot, pair)?;
        }
        match state.published_captures.get(&preview_id) {
            Some(recorded) if recorded == snapshot => Ok(()),
            _ => Err(CaptureUnavailable::NotPublished),
        }
    }

    /// Removes `preview_id` from the in-memory publication registry under `fence`.
    #[allow(dead_code)]
    pub(crate) fn unpublish(&self, preview_id: uuid::Uuid) {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.published_captures.remove(&preview_id);
    }

    #[cfg(test)]
    pub(crate) fn published_capture_count(&self) -> usize {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .published_captures
            .len()
    }

    /// Clears `uncertain` ONLY when all writers have drained, the epoch is not
    /// exhausted, and the caller supplies a complete `QualifiedRecoveryProof`.
    /// Advances the checked `u64` epoch so pre-uncertainty captures never
    /// become valid again.
    #[allow(dead_code)]
    pub(crate) fn recover_qualified(
        &self,
        proof: QualifiedRecoveryProof,
    ) -> Result<u64, CaptureUnavailable> {
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        if state.exhausted {
            return Err(CaptureUnavailable::EpochExhausted);
        }
        if state.in_flight_writers > 0 {
            return Err(CaptureUnavailable::WriterInFlight);
        }
        if !proof.is_complete() {
            return Err(CaptureUnavailable::IncompleteRecoveryProof);
        }
        state.bump_epoch();
        if state.exhausted {
            return Err(CaptureUnavailable::EpochExhausted);
        }
        state.uncertain = None;
        Ok(state.epoch)
    }

    #[cfg(test)]
    pub(crate) fn current_epoch(&self) -> u64 {
        self.fence.lock().unwrap_or_else(|e| e.into_inner()).epoch
    }

    #[cfg(test)]
    pub(crate) fn workspace_generation(&self) -> u64 {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace_generation
    }

    #[cfg(test)]
    pub(crate) fn in_flight_writers(&self) -> usize {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight_writers
    }

    #[cfg(test)]
    pub(crate) fn uncertainty_reason(&self) -> Option<UncertaintyReason> {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .uncertain
    }

    #[cfg(test)]
    pub(crate) fn is_exhausted(&self) -> bool {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .exhausted
    }

    #[cfg(test)]
    pub(crate) fn set_epoch_for_test(&self, epoch: u64) {
        self.fence.lock().unwrap_or_else(|e| e.into_inner()).epoch = epoch;
    }

    #[cfg(test)]
    pub(crate) fn set_workspace_generation_for_test(&self, generation: u64) {
        self.fence
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .workspace_generation = generation;
    }
}

/// Fail-closed RAII token representing one enrolled controlled writer.
///
/// Dropping a `MutationToken` without explicitly calling `abort_before_effect`,
/// `commit_clean`, `commit_workspace_adopted`, `mark_uncertain`, or
/// `mark_uncertain_after_workspace_adopted` automatically latches
/// `UncertaintyReason::DroppedBeforeCompletion`.
pub(crate) struct MutationToken {
    owner: Arc<ConfigurationCaptureOwner>,
    resolved: bool,
}

impl MutationToken {
    /// Finishes a writer that failed BEFORE any disk or in-memory mutation.
    /// Keeps the bumped epoch (never rolls back) and clears the in-flight count
    /// without latching `uncertain`.
    pub(crate) fn abort_before_effect(mut self) {
        self.resolved = true;
        let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
    }

    /// Finishes a writer whose disk and in-memory publications all succeeded.
    pub(crate) fn commit_clean(mut self) {
        self.resolved = true;
        let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
    }

    /// Finishes an adopted workspace swap cleanly, advancing checked
    /// `workspace_generation`.
    pub(crate) fn commit_workspace_adopted(mut self) {
        self.resolved = true;
        let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
        state.bump_workspace_generation();
    }

    /// Finishes a writer that failed ambiguously after its first observable
    /// side effect, latching `uncertain` until explicit qualified recovery.
    pub(crate) fn mark_uncertain(mut self, reason: UncertaintyReason) {
        self.resolved = true;
        let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
        state.uncertain.get_or_insert(reason);
    }

    /// Finishes a workspace open that already executed `workspace.replace(...)`
    /// but failed during post-adoption recovery, bumping `workspace_generation`
    /// AND latching `uncertain`.
    pub(crate) fn mark_uncertain_after_workspace_adopted(mut self, reason: UncertaintyReason) {
        self.resolved = true;
        let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
        state.bump_workspace_generation();
        state.uncertain.get_or_insert(reason);
    }
}

impl Drop for MutationToken {
    fn drop(&mut self) {
        if !self.resolved {
            self.resolved = true;
            let mut state = self.owner.fence.lock().unwrap_or_else(|e| e.into_inner());
            state.in_flight_writers = state.in_flight_writers.saturating_sub(1);
            state
                .uncertain
                .get_or_insert(UncertaintyReason::DroppedBeforeCompletion);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env() -> StartupEnvironmentIdentity {
        StartupEnvironmentIdentity {
            home_dir: Some(PathBuf::from("/tmp/test-home")),
            scripts_source_dir: Some(PathBuf::from("/tmp/test-scripts")),
            build_identity: [0x5Au8; 32],
        }
    }

    fn complete_proof() -> QualifiedRecoveryProof {
        QualifiedRecoveryProof {
            catalog_verified: true,
            workspace_verified: true,
            hook_observation_verified: true,
            probe_cache_verified: true,
        }
    }

    #[test]
    fn writer_drain_and_commit_invalidate_prior_snapshot_nonblockingly() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        let snap = owner.snapshot_if_available_matching_env(&env).unwrap();
        assert_eq!(snap.epoch, 1);

        let token = owner.begin_mutation(MutationKind::HarnessStore);
        assert_eq!(owner.in_flight_writers(), 1);
        assert_eq!(owner.current_epoch(), 2);
        // Concurrent capture never waits; fails fast with WriterInFlight.
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::WriterInFlight)
        );
        assert_eq!(
            owner.verify_publication(&snap, &env),
            Err(CaptureUnavailable::WriterInFlight)
        );

        token.commit_clean();
        assert_eq!(owner.in_flight_writers(), 0);
        // Prior snapshot is permanently invalidated by the epoch bump.
        assert_eq!(
            owner.verify_publication(&snap, &env),
            Err(CaptureUnavailable::EpochChanged)
        );
        let snap2 = owner.snapshot_if_available_matching_env(&env).unwrap();
        assert_eq!(snap2.epoch, 2);
        assert_eq!(owner.verify_publication(&snap2, &env), Ok(()));
    }

    #[test]
    fn failure_before_vs_after_publication_and_panic_drop_uncertainty() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        let snap1 = owner.snapshot_if_available().unwrap();

        // Failure before publication keeps bumped epoch without latching uncertain.
        let tok_pre = owner.begin_mutation(MutationKind::HarnessStore);
        tok_pre.abort_before_effect();
        assert_eq!(
            owner.verify_publication(&snap1, &env),
            Err(CaptureUnavailable::EpochChanged)
        );
        let snap2 = owner.snapshot_if_available().unwrap();
        assert_eq!(snap2.epoch, 2);

        // Failure after publication latches uncertain; subsequent clean writes do NOT clear it.
        let tok_post = owner.begin_mutation(MutationKind::HarnessStore);
        tok_post.mark_uncertain(UncertaintyReason::HarnessStoreWriteFailure);
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::Uncertain(
                UncertaintyReason::HarnessStoreWriteFailure
            ))
        );
        let subsequent = owner.begin_mutation(MutationKind::WorkspaceActiveSelection);
        subsequent.commit_clean();
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::Uncertain(
                UncertaintyReason::HarnessStoreWriteFailure
            ))
        );

        // Incomplete recovery proof is denied; complete proof advances epoch and clears uncertain.
        let partial = QualifiedRecoveryProof {
            catalog_verified: true,
            workspace_verified: true,
            hook_observation_verified: false,
            probe_cache_verified: true,
        };
        assert_eq!(
            owner.recover_qualified(partial),
            Err(CaptureUnavailable::IncompleteRecoveryProof)
        );
        let recovered_epoch = owner.recover_qualified(complete_proof()).unwrap();
        assert!(recovered_epoch > snap2.epoch);
        assert_eq!(
            owner.verify_publication(&snap2, &env),
            Err(CaptureUnavailable::EpochChanged)
        );

        // Panic / early-return implicit Drop latches DroppedBeforeCompletion cleanly.
        let owner_for_panic = Arc::clone(&owner);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _token = owner_for_panic.begin_mutation(MutationKind::IntegrationMutation);
            panic!("simulated writer panic after partial disk write");
        }));
        assert!(panicked.is_err());
        assert_eq!(owner.in_flight_writers(), 0);
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::Uncertain(
                UncertaintyReason::DroppedBeforeCompletion
            ))
        );
    }

    #[test]
    fn repeated_identical_bytes_and_observed_aba_invalidate_original_snapshot() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        let snap_a1 = owner.snapshot_if_available().unwrap();

        // A -> B
        owner
            .begin_mutation(MutationKind::WorkspaceActiveSelection)
            .commit_clean();
        // B -> A (identical bytes/selection restored)
        owner
            .begin_mutation(MutationKind::WorkspaceActiveSelection)
            .commit_clean();

        assert_eq!(owner.current_epoch(), snap_a1.epoch + 2);
        assert_eq!(
            owner.verify_publication(&snap_a1, &env),
            Err(CaptureUnavailable::EpochChanged)
        );
    }

    #[test]
    fn owner_and_environment_replacement_invalidate_snapshots() {
        let env1 = test_env();
        let owner1 = ConfigurationCaptureOwner::new_startup(env1.clone(), false);
        let snap1 = owner1.snapshot_if_available_matching_env(&env1).unwrap();

        // New replacement owner has fresh UUIDv4; even with matching epoch == 1, snap1 fails.
        let owner2 = ConfigurationCaptureOwner::new_replacement(env1.clone());
        assert_ne!(owner1.owner_id(), owner2.owner_id());
        assert_eq!(owner2.current_epoch(), snap1.epoch);
        assert_eq!(
            owner2.verify_publication(&snap1, &env1),
            Err(CaptureUnavailable::OwnerReplaced)
        );

        // Drift in home_dir, scripts_source_dir, or build_identity denies capture/publication.
        let snap2 = owner2.snapshot_if_available_matching_env(&env1).unwrap();
        let mut drifted_home = env1.clone();
        drifted_home.home_dir = Some(PathBuf::from("/tmp/other-home"));
        assert_eq!(
            owner2.snapshot_if_available_matching_env(&drifted_home),
            Err(CaptureUnavailable::EnvironmentReplaced)
        );
        assert_eq!(
            owner2.verify_publication(&snap2, &drifted_home),
            Err(CaptureUnavailable::EnvironmentReplaced)
        );

        let mut drifted_scripts = env1.clone();
        drifted_scripts.scripts_source_dir = Some(PathBuf::from("/tmp/other-scripts"));
        assert_eq!(
            owner2.verify_publication(&snap2, &drifted_scripts),
            Err(CaptureUnavailable::EnvironmentReplaced)
        );

        let mut drifted_build = env1;
        drifted_build.build_identity[0] ^= 0xFF;
        assert_eq!(
            owner2.verify_publication(&snap2, &drifted_build),
            Err(CaptureUnavailable::EnvironmentReplaced)
        );
    }

    #[test]
    fn checked_epoch_and_workspace_generation_exhaustion_permanently_deny_without_blocking_writers()
    {
        let env = test_env();

        // 1. Checked u64 epoch exhaustion.
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        owner.set_epoch_for_test(u64::MAX);
        let snap = owner.snapshot_if_available().unwrap();
        // Manual writer still acquires token and commits cleanly, but epoch latches exhausted.
        let tok = owner.begin_mutation(MutationKind::HarnessStore);
        assert!(owner.is_exhausted());
        tok.commit_clean();
        assert_eq!(owner.in_flight_writers(), 0);
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::EpochExhausted)
        );
        assert_eq!(
            owner.verify_publication(&snap, &env),
            Err(CaptureUnavailable::EpochExhausted)
        );
        assert_eq!(
            owner.recover_qualified(complete_proof()),
            Err(CaptureUnavailable::EpochExhausted)
        );

        // 2. Checked u64 workspace_generation exhaustion.
        let owner_ws = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        owner_ws.set_workspace_generation_for_test(u64::MAX);
        let tok_ws = owner_ws.begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        tok_ws.commit_workspace_adopted();
        assert!(owner_ws.is_exhausted());
        assert_eq!(
            owner_ws.snapshot_if_available(),
            Err(CaptureUnavailable::EpochExhausted)
        );
        assert_eq!(
            owner_ws.recover_qualified(complete_proof()),
            Err(CaptureUnavailable::EpochExhausted)
        );

        // 3. Post-adoption failure bumps workspace_generation AND latches uncertain.
        let owner_post = ConfigurationCaptureOwner::new_startup(env, false);
        let tok_post = owner_post.begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        tok_post.mark_uncertain_after_workspace_adopted(
            UncertaintyReason::WorkspaceAdoptionOrPartialFailure,
        );
        assert_eq!(owner_post.workspace_generation(), 1);
        assert_eq!(
            owner_post.snapshot_if_available(),
            Err(CaptureUnavailable::Uncertain(
                UncertaintyReason::WorkspaceAdoptionOrPartialFailure
            ))
        );
    }

    #[test]
    fn startup_invalid_harness_document_initializes_uncertain_until_qualified_recovery() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env, true);
        assert_eq!(
            owner.snapshot_if_available(),
            Err(CaptureUnavailable::Uncertain(
                UncertaintyReason::StartupInvalidHarnessDocument
            ))
        );
        let recovered_epoch = owner.recover_qualified(complete_proof()).unwrap();
        assert_eq!(recovered_epoch, 2);
        assert_eq!(owner.snapshot_if_available().unwrap().epoch, 2);
    }

    #[test]
    fn recovery_refuses_while_writer_in_flight() {
        let owner = ConfigurationCaptureOwner::new_startup(test_env(), true);
        let token = owner.begin_mutation(MutationKind::HarnessStore);
        assert_eq!(
            owner.recover_qualified(complete_proof()),
            Err(CaptureUnavailable::WriterInFlight)
        );
        token.commit_clean();
        assert!(owner.recover_qualified(complete_proof()).is_ok());
    }

    fn native_pair() -> NativeCustodyPair {
        NativeCustodyPair {
            evidence: super::super::codex_capture_producer::EvidenceOwnerToken::new(),
            executable: super::super::codex_capture_producer::EvidenceOwnerToken::new(),
        }
    }

    fn adopted_owner(env: &StartupEnvironmentIdentity) -> Arc<ConfigurationCaptureOwner> {
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace)
            .commit_workspace_adopted();
        owner
    }

    #[test]
    fn native_attempt_replacement_and_stale_results_preserve_new_registration() {
        let env = test_env();
        let owner = adopted_owner(&env);
        let initial = owner.snapshot_if_available().unwrap();
        let first = owner.reserve_native_attempt(&initial, &env).unwrap();
        assert!(first.withdrawn.is_none());
        let attempt = first.attempt;
        assert_eq!(attempt.snapshot, initial);
        assert_eq!(owner.verify_native_attempt(&attempt, &env), Ok(()));
        assert_eq!(
            owner.reserve_native_attempt(&initial, &env).unwrap_err(),
            CaptureUnavailable::NativeAttemptBusy
        );

        let pair = native_pair();
        owner
            .register_native_attempt(&attempt, &env, &pair)
            .unwrap();
        let preview = uuid::Uuid::new_v4();
        owner
            .publish_native_if_current(&initial, &env, preview, &pair)
            .unwrap();
        assert_eq!(
            owner.verify_native_published(preview, &initial, &env, &pair),
            Ok(())
        );

        let replacement = owner.reserve_native_attempt(&initial, &env).unwrap();
        let next = replacement.attempt;
        let withdrawn = replacement.withdrawn.unwrap();
        assert!(withdrawn.matches(&initial, &pair));
        assert_eq!(next.snapshot.epoch, initial.epoch + 1);
        assert_eq!(
            owner.verify_native_attempt(&next, &env),
            Err(CaptureUnavailable::NativeAttemptBusy)
        );
        assert_eq!(
            owner.register_native_attempt(&next, &env, &native_pair()),
            Err(CaptureUnavailable::NativeAttemptBusy)
        );
        assert!(!owner.settle_native_failure(&next));
        assert!(!owner.confirm_native_replacement(&attempt, &withdrawn));
        assert!(owner.confirm_native_replacement(&next, &withdrawn));
        assert_eq!(owner.verify_native_attempt(&next, &env), Ok(()));
        assert_eq!(owner.published_capture_count(), 0);
        assert!(!owner.settle_native_failure(&attempt));
        assert_eq!(
            owner.register_native_attempt(&attempt, &env, &pair),
            Err(CaptureUnavailable::NativeAttemptChanged)
        );
        assert_eq!(
            owner.publish_native_if_current(&next.snapshot, &env, preview, &pair),
            Err(CaptureUnavailable::NativeRegistrationChanged)
        );

        let next_pair = native_pair();
        owner
            .register_native_attempt(&next, &env, &next_pair)
            .unwrap();
        owner
            .publish_native_if_current(&next.snapshot, &env, preview, &next_pair)
            .unwrap();
        assert!(!owner.withdraw_native_registration(&initial, &pair));
        assert!(!owner.settle_native_failure(&attempt));
        assert_eq!(
            owner.verify_native_published(preview, &next.snapshot, &env, &next_pair),
            Ok(())
        );
    }

    #[test]
    fn native_attempt_remains_busy_until_matching_confirmed_settlement() {
        let env = test_env();
        let owner = adopted_owner(&env);
        let start = owner.snapshot_if_available().unwrap();
        let attempt = owner.reserve_native_attempt(&start, &env).unwrap().attempt;
        owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace)
            .commit_workspace_adopted();
        let current = owner.snapshot_if_available().unwrap();
        assert_eq!(
            owner.verify_native_attempt(&attempt, &env),
            Err(CaptureUnavailable::EpochChanged)
        );
        assert_eq!(
            owner.register_native_attempt(&attempt, &env, &native_pair()),
            Err(CaptureUnavailable::EpochChanged)
        );
        assert_eq!(
            owner.reserve_native_attempt(&current, &env).unwrap_err(),
            CaptureUnavailable::NativeAttemptBusy
        );
        assert!(owner.settle_native_failure(&attempt));
        let next = owner
            .reserve_native_attempt(&current, &env)
            .unwrap()
            .attempt;
        assert!(!owner.settle_native_failure(&attempt));
        assert!(owner.settle_native_failure(&next));
    }

    #[test]
    fn native_registration_requires_both_live_tokens_and_withdrawal_invalidates_previews() {
        let env = test_env();
        let owner = adopted_owner(&env);
        let snapshot = owner.snapshot_if_available().unwrap();
        let preview = uuid::Uuid::new_v4();
        let pair = native_pair();
        assert_eq!(
            owner.publish_native_if_current(&snapshot, &env, preview, &pair),
            Err(CaptureUnavailable::NativeRegistrationChanged)
        );
        let attempt = owner
            .reserve_native_attempt(&snapshot, &env)
            .unwrap()
            .attempt;
        owner
            .register_native_attempt(&attempt, &env, &pair)
            .unwrap();
        let mixed_pair = NativeCustodyPair {
            evidence: pair.evidence.clone(),
            executable: native_pair().executable,
        };
        assert_eq!(
            owner.publish_native_if_current(&snapshot, &env, preview, &mixed_pair),
            Err(CaptureUnavailable::NativeRegistrationChanged)
        );
        owner
            .publish_native_if_current(&snapshot, &env, preview, &pair)
            .unwrap();
        assert_eq!(
            owner.verify_native_published(preview, &snapshot, &env, &mixed_pair),
            Err(CaptureUnavailable::NativeRegistrationChanged)
        );
        assert!(!owner.withdraw_native_registration(&snapshot, &mixed_pair));
        assert!(owner.withdraw_native_registration(&snapshot, &pair));
        assert!(!owner.withdraw_native_registration(&snapshot, &pair));
        assert_eq!(owner.current_epoch(), snapshot.epoch + 1);
        assert_eq!(owner.published_capture_count(), 0);
        let current = owner.snapshot_if_available().unwrap();
        assert_eq!(
            owner.publish_native_if_current(&current, &env, preview, &pair),
            Err(CaptureUnavailable::NativeRegistrationChanged)
        );
        assert_eq!(
            owner.reserve_native_attempt(&current, &env).unwrap_err(),
            CaptureUnavailable::NativeAttemptBusy
        );
        assert!(!owner.settle_native_withdrawal(&snapshot, &mixed_pair));
        assert!(owner.settle_native_withdrawal(&snapshot, &pair));
        let next = owner
            .reserve_native_attempt(&current, &env)
            .unwrap()
            .attempt;
        assert!(!owner.settle_native_withdrawal(&snapshot, &pair));
        assert!(owner.settle_native_failure(&next));
    }

    #[test]
    fn native_registration_invalidated_by_controlled_mutation_can_drain() {
        let env = test_env();
        let owner = adopted_owner(&env);
        let old = owner.snapshot_if_available().unwrap();
        let attempt = owner.reserve_native_attempt(&old, &env).unwrap().attempt;
        let pair = native_pair();
        owner
            .register_native_attempt(&attempt, &env, &pair)
            .unwrap();
        owner
            .begin_mutation(MutationKind::HarnessStore)
            .commit_clean();
        let current = owner.snapshot_if_available().unwrap();
        assert!(owner.withdraw_native_registration(&old, &pair));
        assert_eq!(owner.current_epoch(), current.epoch);
        assert_eq!(
            owner.reserve_native_attempt(&current, &env).unwrap_err(),
            CaptureUnavailable::NativeAttemptBusy
        );
        assert!(owner.settle_native_withdrawal(&old, &pair));
        let next = owner
            .reserve_native_attempt(&current, &env)
            .unwrap()
            .attempt;
        let next_pair = native_pair();
        owner
            .register_native_attempt(&next, &env, &next_pair)
            .unwrap();
        assert!(!owner.withdraw_native_registration(&old, &pair));
        assert_eq!(
            owner.verify_native_registration(&current, &env, &next_pair),
            Ok(())
        );
    }

    #[test]
    fn native_replacement_epoch_exhaustion_keeps_unwithdrawn_registration() {
        let env = test_env();
        let owner = adopted_owner(&env);
        owner.set_epoch_for_test(u64::MAX - 1);
        let snapshot = owner.snapshot_if_available().unwrap();
        let attempt = owner
            .reserve_native_attempt(&snapshot, &env)
            .unwrap()
            .attempt;
        let pair = native_pair();
        owner
            .register_native_attempt(&attempt, &env, &pair)
            .unwrap();
        let preview = uuid::Uuid::new_v4();
        owner
            .publish_native_if_current(&snapshot, &env, preview, &pair)
            .unwrap();
        assert_eq!(
            owner.reserve_native_attempt(&snapshot, &env).unwrap_err(),
            CaptureUnavailable::EpochExhausted
        );
        assert_eq!(
            owner.verify_native_published(preview, &snapshot, &env, &pair),
            Ok(())
        );
        assert!(owner.withdraw_native_registration(&snapshot, &pair));
        assert!(owner.settle_native_withdrawal(&snapshot, &pair));
        assert_eq!(owner.current_epoch(), u64::MAX);
    }

    #[test]
    fn native_admission_requires_current_owner_environment_workspace_and_epoch() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        let start = owner.snapshot_if_available().unwrap();
        assert_eq!(
            owner.reserve_native_attempt(&start, &env).unwrap_err(),
            CaptureUnavailable::WorkspaceGenerationChanged
        );

        let owner = adopted_owner(&env);
        let current = owner.snapshot_if_available().unwrap();
        let foreign = adopted_owner(&env).snapshot_if_available().unwrap();
        assert_eq!(
            owner.reserve_native_attempt(&foreign, &env).unwrap_err(),
            CaptureUnavailable::OwnerReplaced
        );
        let drift = StartupEnvironmentIdentity {
            build_identity: [0xA5; 32],
            ..env.clone()
        };
        assert_eq!(
            owner.reserve_native_attempt(&current, &drift).unwrap_err(),
            CaptureUnavailable::EnvironmentReplaced
        );
        let writer = owner.begin_mutation(MutationKind::HarnessStore);
        assert_eq!(
            owner.reserve_native_attempt(&current, &env).unwrap_err(),
            CaptureUnavailable::WriterInFlight
        );
        writer.commit_clean();
        assert_eq!(
            owner.reserve_native_attempt(&current, &env).unwrap_err(),
            CaptureUnavailable::EpochChanged
        );
        owner.set_epoch_for_test(u64::MAX);
        let exhausted = owner.snapshot_if_available().unwrap();
        assert_eq!(
            owner.reserve_native_attempt(&exhausted, &env).unwrap_err(),
            CaptureUnavailable::EpochExhausted
        );
    }

    #[test]
    fn publish_if_current_enforces_fence_capacity_and_epoch_clearing() {
        let env = test_env();
        let owner = ConfigurationCaptureOwner::new_startup(env.clone(), false);
        let snap = owner.snapshot_if_available().unwrap();

        let mut ids = Vec::new();
        for _ in 0..MAX_PUBLISHED_CAPTURES {
            let id = uuid::Uuid::new_v4();
            owner.publish_if_current(&snap, &env, id).unwrap();
            assert_eq!(owner.verify_published(id, &snap, &env), Ok(()));
            ids.push(id);
        }
        assert_eq!(owner.published_capture_count(), MAX_PUBLISHED_CAPTURES);

        // Fifth simultaneous publication exceeds MAX_PUBLISHED_CAPTURES.
        let overflow_id = uuid::Uuid::new_v4();
        assert_eq!(
            owner.publish_if_current(&snap, &env, overflow_id),
            Err(CaptureUnavailable::PublicationCapacityExceeded)
        );
        assert_eq!(
            owner.verify_published(overflow_id, &snap, &env),
            Err(CaptureUnavailable::NotPublished)
        );

        // Unpublishing one frees capacity and makes that ID NotPublished.
        let removed = ids.pop().unwrap();
        owner.unpublish(removed);
        assert_eq!(owner.published_capture_count(), MAX_PUBLISHED_CAPTURES - 1);
        assert_eq!(
            owner.verify_published(removed, &snap, &env),
            Err(CaptureUnavailable::NotPublished)
        );
        owner.publish_if_current(&snap, &env, overflow_id).unwrap();
        assert_eq!(owner.published_capture_count(), MAX_PUBLISHED_CAPTURES);

        // Starting a mutation bumps epoch and clears all prior published registrations.
        let tok = owner.begin_mutation(MutationKind::HarnessStore);
        assert_eq!(owner.published_capture_count(), 0);
        assert_eq!(
            owner.publish_if_current(&snap, &env, uuid::Uuid::new_v4()),
            Err(CaptureUnavailable::WriterInFlight)
        );
        tok.commit_clean();

        assert_eq!(
            owner.verify_published(overflow_id, &snap, &env),
            Err(CaptureUnavailable::EpochChanged)
        );
        assert_eq!(
            owner.publish_if_current(&snap, &env, uuid::Uuid::new_v4()),
            Err(CaptureUnavailable::EpochChanged)
        );
    }
}

#[cfg(test)]
#[path = "configuration_capture_owner_tests.rs"]
mod enrollment_tests;
