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

struct CaptureOwnerState {
    epoch: u64,
    workspace_generation: u64,
    in_flight_writers: usize,
    uncertain: Option<UncertaintyReason>,
    exhausted: bool,
    published_captures: HashMap<uuid::Uuid, CaptureFenceSnapshot>,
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

    #[allow(dead_code)]
    pub(crate) fn verify_publication(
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
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_available()?;
        if state.epoch != snapshot.epoch {
            return Err(CaptureUnavailable::EpochChanged);
        }
        if state.workspace_generation != snapshot.workspace_generation {
            return Err(CaptureUnavailable::WorkspaceGenerationChanged);
        }
        Ok(())
    }

    /// Atomically verifies `snapshot` + `live_env` and registers `preview_id`
    /// under `fence` so no controlled writer can enter between final check and
    /// publication. Strictly preserves the out-degree-0 leaf-lock invariant
    /// (pure in-memory bounded map insertion; zero closures, I/O, or nested locks).
    #[allow(dead_code)]
    pub(crate) fn publish_if_current(
        &self,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
        preview_id: uuid::Uuid,
    ) -> Result<(), CaptureUnavailable> {
        if snapshot.owner_id != self.owner_id {
            return Err(CaptureUnavailable::OwnerReplaced);
        }
        if live_env != &self.startup_env {
            return Err(CaptureUnavailable::EnvironmentReplaced);
        }
        let mut state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_available()?;
        if state.epoch != snapshot.epoch {
            return Err(CaptureUnavailable::EpochChanged);
        }
        if state.workspace_generation != snapshot.workspace_generation {
            return Err(CaptureUnavailable::WorkspaceGenerationChanged);
        }
        if state.published_captures.contains_key(&preview_id)
            || state.published_captures.len() >= MAX_PUBLISHED_CAPTURES
        {
            return Err(CaptureUnavailable::PublicationCapacityExceeded);
        }
        state.published_captures.insert(preview_id, *snapshot);
        Ok(())
    }

    /// Verifies that `preview_id` remains atomically published at `snapshot`
    /// under `fence` and that no controlled mutation, replacement, or explicit
    /// unpublish has occurred.
    #[allow(dead_code)]
    pub(crate) fn verify_published(
        &self,
        preview_id: uuid::Uuid,
        snapshot: &CaptureFenceSnapshot,
        live_env: &StartupEnvironmentIdentity,
    ) -> Result<(), CaptureUnavailable> {
        if snapshot.owner_id != self.owner_id {
            return Err(CaptureUnavailable::OwnerReplaced);
        }
        if live_env != &self.startup_env {
            return Err(CaptureUnavailable::EnvironmentReplaced);
        }
        let state = self.fence.lock().unwrap_or_else(|e| e.into_inner());
        state.check_available()?;
        if state.epoch != snapshot.epoch {
            return Err(CaptureUnavailable::EpochChanged);
        }
        if state.workspace_generation != snapshot.workspace_generation {
            return Err(CaptureUnavailable::WorkspaceGenerationChanged);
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
