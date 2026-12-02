//! Dormant Stage 3 Codex typed-join capture producer and status revalidator (#2327).
//!
//! Joins:
//! - Exact unmodified stock `EMBEDDED_BUILTINS` resolution (`codex`, explicit `modelId`),
//! - Stage 1's fixed five-resource physical observer (`codex_capture_owner::LeasePool`)
//!   and `#1959` pure standard POSIX hook-fragment projector,
//! - Strict directory-pinned `O_NOFOLLOW | O_NONBLOCK` reads of `workspace.json`
//!   and `codex-hook-observation.json`,
//! - Explicit prequalified native/isolation (`#1946`) and `SessionStart` context
//!   evidence witnesses (never filled with booleans, never probed at capture/status),
//! - Stage 2's `ConfigurationCaptureOwner` atomic leaf-lock publication fence
//!   (`publish_if_current` / `verify_published` / `unpublish`).
//!
//! Strictly dormant: no HTTP routes, no production custody-pool bootstrap activation,
//! no prepared `Start`, and zero changes to ordinary/manual behavior.

#![allow(dead_code)] // Dormant Stage 3 producer; Stage 4 activation remains separately gated.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::codex_capture_leaves::{
    compute_leaf_commitments, encode_canonical_base64, validate_absolute_path, validate_opaque_id,
    validate_stock_tool_id, validate_text, CatalogLeafV1, IntegrationLeafV1, LeafActiveSelection,
    LeafAdapter, LeafCodecError, LeafCommand, LeafInventoryItem, LeafPlatform, LeafPresence,
    LeafResourceRecord, LeafResourceRole, LeafResourceState, LeafRuntimePolicy,
    ADAPTER_POLICY_VERSION_V1, CATALOG_KIND, CATALOG_SCHEMA_VERSION, EMBEDDED_BUILTINS_MAX_BYTES,
    INTEGRATION_KIND, INTEGRATION_SCHEMA_VERSION, MAX_ARGV_COUNT, MAX_ARG_BYTES, MAX_LIST_ITEMS,
    MAX_MODEL_ID_BYTES, RESOLVER_POLICY_STOCK_V1, USER_DOCUMENT_STATE_ABSENT,
};
use super::configuration_capture_owner::{
    CaptureFenceSnapshot, CaptureUnavailable, ConfigurationCaptureOwner, NativeCustodyPair,
    StartupEnvironmentIdentity,
};
use crate::harness::definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS};
use crate::harness::integrations::codex_fragment::expected_standard_posix_codex_fingerprint;
use crate::harness::registry::{resolve_document, ResolvedHarnessRegistry};
use crate::metadata::hook_observation::{
    Stamp as HookObservationStamp, Store as HookObservationStore,
};
use crate::metadata::StrictMetadataReadError;
use crate::runtime::codex_launch::{render_isolated_arguments, IsolationAdvertisement};
use crate::workspace_runtime::WorkspaceLease;
use crate::AppState;

#[cfg(target_os = "macos")]
use super::codex_capture_owner::lease::{
    FiveResourceObservation, LeaseError, LeaseHandle, LeasePool, RevalidateOutcome,
};
#[cfg(target_os = "macos")]
use super::codex_capture_owner::observer::{DenialCategory, ResourceTag};

pub(crate) const CAPTURE_TTL: Duration = Duration::from_secs(30);
pub(crate) const OBSERVER_OP_DEADLINE: Duration = Duration::from_secs(3);
const CODEX_MIN_VERSION: (u64, u64, u64) = (0, 114, 0);
const CODEX_TOOL_ID: &str = "codex";

/// Opaque live-owner identity verified strictly by `Arc::ptr_eq`.
#[derive(Clone)]
pub(crate) struct EvidenceOwnerToken(Arc<()>);

impl EvidenceOwnerToken {
    pub(crate) fn new() -> Self {
        Self(Arc::new(()))
    }

    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for EvidenceOwnerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("EvidenceOwnerToken(..)")
    }
}

/// Explicit environment snapshot passed to capture and status revalidation.
/// Avoids mutating process-global env vars in parallel tests while binding
/// `HOME` and `CODEX_HOME` strictly against startup identity.
#[derive(Clone, Debug)]
pub(crate) struct LiveCaptureEnvironment {
    pub(crate) startup_env: StartupEnvironmentIdentity,
    pub(crate) env_home: Option<PathBuf>,
    pub(crate) codex_home_override: Option<OsString>,
}

impl LiveCaptureEnvironment {
    pub(crate) fn current() -> Self {
        Self {
            startup_env: StartupEnvironmentIdentity::current(),
            env_home: std::env::var_os("HOME").map(PathBuf::from),
            codex_home_override: std::env::var_os("CODEX_HOME"),
        }
    }
}

/// Owner-retained canonical packaged scripts root (never developer checkout).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PackagedAssetRoot {
    canonical_path: PathBuf,
    utf8_path: String,
}

impl PackagedAssetRoot {
    pub(crate) fn from_canonical(
        path: PathBuf,
        platform: LeafPlatform,
    ) -> Result<Self, CaptureError> {
        let utf8 = path_to_scalar_utf8(&path, platform)?;
        // Reject symlinks or unnormalized paths if the filesystem resolves to a different path.
        let resolved_path = match std::fs::canonicalize(&path) {
            Ok(canonical) if canonical != path => {
                // First check if the symlink target is the developer checkout.
                let manifest_scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
                if canonical == manifest_scripts
                    || std::fs::canonicalize(&manifest_scripts)
                        .is_ok_and(|canonical_dev| canonical_dev == canonical)
                {
                    return Err(CaptureError::Unavailable(
                        UnavailableReason::NonPackagedAssetRoot,
                    ));
                }
                return Err(CaptureError::Unavailable(UnavailableReason::InvalidPath));
            }
            Ok(canonical) => Some(canonical),
            Err(_) => None,
        };
        // Explicitly reject developer checkout `CARGO_MANIFEST_DIR/scripts`.
        let manifest_scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
        let canonical_dev = std::fs::canonicalize(&manifest_scripts).ok();
        let is_dev_checkout = path == manifest_scripts
            || canonical_dev.as_ref().is_some_and(|dev| *dev == path)
            || resolved_path.as_ref().is_some_and(|res| {
                *res == manifest_scripts || canonical_dev.as_ref().is_some_and(|dev| *dev == *res)
            });
        if is_dev_checkout {
            return Err(CaptureError::Unavailable(
                UnavailableReason::NonPackagedAssetRoot,
            ));
        }
        Ok(Self {
            canonical_path: path,
            utf8_path: utf8,
        })
    }

    pub(crate) fn as_path(&self) -> &Path {
        &self.canonical_path
    }

    pub(crate) fn as_utf8(&self) -> &str {
        &self.utf8_path
    }
}

/// Explicit `#1946` prequalified native/isolation evidence witness.
/// Must be produced by a separately authorized qualification operation;
/// capture and status never probe executables or accept bare booleans.
#[derive(Clone)]
pub(crate) struct PrequalifiedNativeIsolationEvidence {
    pub(crate) evidence_owner: EvidenceOwnerToken,
    pub(crate) executable_custody: EvidenceOwnerToken,
    pub(crate) capture_owner_id: uuid::Uuid,
    pub(crate) capture_epoch: u64,
    pub(crate) workspace_generation: u64,
    pub(crate) build_identity: [u8; 32],
    pub(crate) platform: LeafPlatform,
    pub(crate) tool_id: String,
    pub(crate) model_id: String,
    pub(crate) verified_tool_version: (u64, u64, u64),
    pub(crate) capability_evidence_id: String,
    pub(crate) capability_evidence_revision: u64,
    pub(crate) canonical_executable: String,
    pub(crate) canonical_workspace_root: String,
    pub(crate) isolation_advertisement: IsolationAdvertisement,
    pub(crate) verified_base_command: LeafCommand,
    pub(crate) verified_final_command: LeafCommand,
}

/// Explicit code-owned `SessionStart` helper context policy witness.
/// Stage 4 remains responsible for qualifying the real production helper policy;
/// Stage 3 denies capture if this witness is missing or mismatched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionStartContextPolicy {
    QualifiedExactOneTurnV1,
}

#[derive(Clone)]
pub(crate) struct PrequalifiedSessionStartContextEvidence {
    pub(crate) evidence_owner: EvidenceOwnerToken,
    pub(crate) capture_owner_id: uuid::Uuid,
    pub(crate) capture_epoch: u64,
    pub(crate) workspace_generation: u64,
    pub(crate) build_identity: [u8; 32],
    pub(crate) policy: SessionStartContextPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnavailableReason {
    UnsupportedProfile,
    OwnerUnavailable(CaptureUnavailable),
    EpochBoundaryInvalid,
    WorkspaceNotAdopted,
    WorkspaceMissing,
    WorkspaceLeaseMissing,
    EnvironmentDrift,
    CodexHomeOverrideRejected,
    HarnessStorePathMismatch,
    NonPackagedAssetRoot,
    NonStockCatalog,
    InvalidModelId,
    InvalidPath,
    WorkspaceMemoryUnavailable(StrictMetadataReadError),
    ActiveSelectionInvalid,
    HookObservationUnavailable(StrictMetadataReadError),
    HookObservationFingerprintMismatch,
    MissingNativeIsolationEvidence,
    NativeIsolationEvidenceMismatch,
    MissingSessionStartContextEvidence,
    SessionStartContextEvidenceMismatch,
    IsolationNotAdvertised,
    CommandLimitExceeded,
    ObserverUnavailable,
    ObserverDenied,
    LeafEncodingFailed(LeafCodecError),
    ExpiredBeforePublish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureError {
    Changed,
    Unavailable(UnavailableReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusInvalidationReason {
    PreviouslyInvalidated,
    Expired,
    OwnerChanged,
    WorkspaceChanged,
    WorkspaceMemoryChanged,
    HookObservationChanged,
    EvidenceOwnerChanged,
    PhysicalResourcesChanged,
    ObserverUnavailable,
    ExplicitlyInvalidated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureStatus {
    Valid { expires_at: Instant },
    Busy,
    Invalidated(StatusInvalidationReason),
}

/// Platform-neutral observation payload returned by `CaptureObserver`.
/// Ephemeral: consumed to build/hash `IntegrationLeafV1`, then dropped immediately.
#[derive(Debug)]
pub(crate) struct ObservedFiveResources {
    pub(crate) codex_hook_fragment: Vec<u8>,
    pub(crate) installed_metadata_helper: Vec<u8>,
    pub(crate) installed_reporter: Vec<u8>,
    pub(crate) source_metadata_helper: Vec<u8>,
    pub(crate) source_reporter: Vec<u8>,
}

#[cfg(target_os = "macos")]
impl ObservedFiveResources {
    fn from_five_resource_observation(obs: FiveResourceObservation) -> Self {
        Self {
            codex_hook_fragment: obs.leaf_bytes(ResourceTag::CodexHookFragment).to_vec(),
            installed_metadata_helper: obs
                .leaf_bytes(ResourceTag::InstalledMetadataHelper)
                .to_vec(),
            installed_reporter: obs.leaf_bytes(ResourceTag::InstalledReporter).to_vec(),
            source_metadata_helper: obs.leaf_bytes(ResourceTag::SourceMetadataHelper).to_vec(),
            source_reporter: obs.leaf_bytes(ResourceTag::SourceReporter).to_vec(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObserverRevalidateOutcome {
    Fresh,
    /// Slot was already drained or quarantined by the observer; caller must NOT double-release.
    DrainedOrQuarantined(StatusInvalidationReason),
    /// Slot may still be `Bound`; caller MUST call `release(handle, deadline)`.
    StillBoundFailure(StatusInvalidationReason),
}

/// Private crate-internal observer seam.
/// Production macOS code uses `LeasePoolObserver` wrapping Stage 1's real `LeasePool`.
pub(crate) trait CaptureObserver {
    type Handle: Send;

    fn bind_and_observe_five(
        &self,
        workspace: &Path,
        home: &Path,
        packaged: &Path,
        ttl: Duration,
        op_deadline: Duration,
    ) -> Result<(Self::Handle, Instant, ObservedFiveResources), CaptureError>;

    fn revalidate(&self, handle: &Self::Handle, op_deadline: Duration)
        -> ObserverRevalidateOutcome;

    fn release(&self, handle: Self::Handle, op_deadline: Duration);
}

/// Production macOS adapter wrapping Stage 1's live five-resource `LeasePool`.
/// Never acquired while holding `AppState` locks or `ConfigurationCaptureOwner::fence`.
#[cfg(target_os = "macos")]
pub(crate) struct LeasePoolObserver {
    pool: Mutex<LeasePool>,
}

#[cfg(target_os = "macos")]
impl LeasePoolObserver {
    pub(crate) fn new(pool: LeasePool) -> Self {
        Self {
            pool: Mutex::new(pool),
        }
    }

    pub(crate) fn pool(&self) -> &Mutex<LeasePool> {
        &self.pool
    }
}

#[cfg(target_os = "macos")]
impl CaptureObserver for LeasePoolObserver {
    type Handle = LeaseHandle;

    fn bind_and_observe_five(
        &self,
        workspace: &Path,
        home: &Path,
        packaged: &Path,
        ttl: Duration,
        op_deadline: Duration,
    ) -> Result<(Self::Handle, Instant, ObservedFiveResources), CaptureError> {
        if LeafPlatform::current() != Some(LeafPlatform::MacosArm64) {
            return Err(CaptureError::Unavailable(
                UnavailableReason::UnsupportedProfile,
            ));
        }
        let Ok(mut pool) = self.pool.lock() else {
            return Err(CaptureError::Unavailable(
                UnavailableReason::ObserverUnavailable,
            ));
        };
        match pool.bind_and_observe_five_resources(workspace, home, packaged, ttl, op_deadline) {
            Ok((handle, obs)) => {
                let lease_expires_at = handle.expires_at();
                let observed = ObservedFiveResources::from_five_resource_observation(obs);
                Ok((handle, lease_expires_at, observed))
            }
            Err(LeaseError::ObservationDenied(DenialCategory::ConcurrentChangeObserved)) => {
                Err(CaptureError::Changed)
            }
            Err(LeaseError::ObservationDenied(_)) => {
                Err(CaptureError::Unavailable(UnavailableReason::ObserverDenied))
            }
            Err(_) => Err(CaptureError::Unavailable(
                UnavailableReason::ObserverUnavailable,
            )),
        }
    }

    fn revalidate(
        &self,
        handle: &Self::Handle,
        op_deadline: Duration,
    ) -> ObserverRevalidateOutcome {
        let Ok(mut pool) = self.pool.lock() else {
            return ObserverRevalidateOutcome::StillBoundFailure(
                StatusInvalidationReason::ObserverUnavailable,
            );
        };
        match pool.revalidate(handle, op_deadline) {
            Ok(RevalidateOutcome::Fresh) => ObserverRevalidateOutcome::Fresh,
            Ok(RevalidateOutcome::Changed) => ObserverRevalidateOutcome::DrainedOrQuarantined(
                StatusInvalidationReason::PhysicalResourcesChanged,
            ),
            Err(LeaseError::Expired) => {
                ObserverRevalidateOutcome::DrainedOrQuarantined(StatusInvalidationReason::Expired)
            }
            Err(
                LeaseError::SequenceExhausted
                | LeaseError::OperationTimedOut
                | LeaseError::WorkerExited
                | LeaseError::ProtocolViolation
                | LeaseError::StaleReleaseAck
                | LeaseError::InvalidHandle,
            ) => ObserverRevalidateOutcome::DrainedOrQuarantined(
                StatusInvalidationReason::ObserverUnavailable,
            ),
            Err(
                LeaseError::GlobalDescriptorCapExceeded
                | LeaseError::SlotDescriptorQuotaExceeded
                | LeaseError::Unavailable
                | LeaseError::ObservationDenied(_)
                | LeaseError::ObservationRejected
                | LeaseError::RootOpenFailed,
            ) => ObserverRevalidateOutcome::StillBoundFailure(
                StatusInvalidationReason::ObserverUnavailable,
            ),
        }
    }

    fn release(&self, handle: Self::Handle, op_deadline: Duration) {
        if let Ok(mut pool) = self.pool.lock() {
            let _ = pool.release(handle, op_deadline);
        }
    }
}

/// Request inputs for one dormant Stage 3 capture attempt.
pub(crate) struct CodexCaptureRequest<'a> {
    pub(crate) platform: LeafPlatform,
    pub(crate) requested_tool_id: &'a str,
    pub(crate) model_id: &'a str,
    pub(crate) home_root: &'a Path,
    pub(crate) packaged_root: &'a PackagedAssetRoot,
    pub(crate) live_env: &'a LiveCaptureEnvironment,
    pub(crate) native_isolation: Option<&'a PrequalifiedNativeIsolationEvidence>,
    pub(crate) session_start_context: Option<&'a PrequalifiedSessionStartContextEvidence>,
}

/// Optional test-only race injection hooks at the slow-read and pre-publish boundaries.
#[cfg(test)]
pub(crate) struct CaptureRaceHooks<'a> {
    pub(crate) after_observer_bind: Option<&'a dyn Fn()>,
    pub(crate) before_atomic_publish: Option<&'a dyn Fn()>,
}

enum CaptureLeaseState<H> {
    Bound(H),
    Validating { invalidated: bool },
    Invalidated,
}

/// Ensures an unexpected panic during `status_revalidate` transitions
/// `CaptureLeaseState::Validating` to `Invalidated`, unpublishes `preview_id`,
/// and releases any still-bound custody handle rather than stranding a worker slot.
struct ValidatingPanicGuard<'a, O: CaptureObserver> {
    state: &'a Mutex<CaptureLeaseState<O::Handle>>,
    capture_owner: &'a ConfigurationCaptureOwner,
    preview_id: uuid::Uuid,
    observer: &'a O,
    handle: Option<O::Handle>,
    armed: bool,
}

impl<'a, O: CaptureObserver> ValidatingPanicGuard<'a, O> {
    fn arm(
        state: &'a Mutex<CaptureLeaseState<O::Handle>>,
        capture_owner: &'a ConfigurationCaptureOwner,
        preview_id: uuid::Uuid,
        observer: &'a O,
        handle: O::Handle,
    ) -> Self {
        Self {
            state,
            capture_owner,
            preview_id,
            observer,
            handle: Some(handle),
            armed: true,
        }
    }

    fn handle_ref(&self) -> &O::Handle {
        self.handle
            .as_ref()
            .expect("bound lease handle must be present while validating")
    }

    /// Drops the handle WITHOUT calling `observer.release` after the observer
    /// has already drained or quarantined the slot.
    fn drop_drained_handle(&mut self) {
        let _ = self.handle.take();
    }

    /// Takes the still-bound handle to restore `CaptureLeaseState::Bound` and disarms.
    fn take_and_disarm(&mut self) -> O::Handle {
        self.armed = false;
        self.handle
            .take()
            .expect("bound lease handle must be present on restore")
    }

    /// Disarms and executes fail-closed invalidation (latching `Invalidated`,
    /// unpublishing `preview_id`, and releasing any still-bound handle).
    fn finalize_invalid(&mut self, reason: StatusInvalidationReason) -> CaptureStatus {
        self.armed = false;
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            *guard = CaptureLeaseState::Invalidated;
        }
        self.capture_owner.unpublish(self.preview_id);
        if let Some(h) = self.handle.take() {
            self.observer.release(h, OBSERVER_OP_DEADLINE);
        }
        CaptureStatus::Invalidated(reason)
    }
}

impl<O: CaptureObserver> Drop for ValidatingPanicGuard<'_, O> {
    fn drop(&mut self) {
        if self.armed {
            {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                *guard = CaptureLeaseState::Invalidated;
            }
            self.capture_owner.unpublish(self.preview_id);
            if let Some(h) = self.handle.take() {
                self.observer.release(h, OBSERVER_OP_DEADLINE);
            }
        }
    }
}

/// Ensures an early return or panic during `capture_codex_configuration_inner`
/// always releases a bound custody handle rather than leaking a worker slot.
struct BindHandleGuard<'a, O: CaptureObserver> {
    observer: &'a O,
    handle: Option<O::Handle>,
}

impl<'a, O: CaptureObserver> BindHandleGuard<'a, O> {
    fn new(observer: &'a O, handle: O::Handle) -> Self {
        Self {
            observer,
            handle: Some(handle),
        }
    }

    fn take_for_publish(mut self) -> O::Handle {
        self.handle
            .take()
            .expect("bound lease handle must still be owned at publish")
    }
}

impl<O: CaptureObserver> Drop for BindHandleGuard<'_, O> {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            self.observer.release(h, OBSERVER_OP_DEADLINE);
        }
    }
}

/// Bounded published Stage 3 capture record.
/// Retains ZERO raw leaf bytes, ZERO carrier JSON, ZERO hook-observation JSON,
/// ZERO credentials/secrets, and only a `Weak<WorkspaceLease>` (never pinning
/// `.sidecar.lock` across workspace switches).
pub(crate) struct PublishedCodexCapture<H> {
    preview_id: uuid::Uuid,
    snapshot: CaptureFenceSnapshot,
    workspace_id: String,
    canonical_workspace_root: String,
    metadata_root: PathBuf,
    tool_id: String,
    model_id: String,
    active_selection_revision: u64,
    sorted_active_tool_ids: Vec<String>,
    catalog_digest: String,
    integration_digest: String,
    final_command: LeafCommand,
    expires_at: Instant,
    weak_workspace_lease: Weak<WorkspaceLease>,
    hook_observation_store: Arc<HookObservationStore>,
    hook_observation_stamp: HookObservationStamp,
    harness_registry: Arc<ResolvedHarnessRegistry>,
    native_evidence_owner: EvidenceOwnerToken,
    executable_custody_owner: EvidenceOwnerToken,
    context_evidence_owner: EvidenceOwnerToken,
    lease_state: Mutex<CaptureLeaseState<H>>,
}

impl<H> fmt::Debug for PublishedCodexCapture<H> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublishedCodexCapture")
            .field("preview_id", &self.preview_id)
            .field("owner_id", &self.snapshot.owner_id)
            .field("epoch", &self.snapshot.epoch)
            .field("workspace_generation", &self.snapshot.workspace_generation)
            .field("workspace_id", &self.workspace_id)
            .field("tool_id", &self.tool_id)
            .field("model_id", &self.model_id)
            .field("active_selection_revision", &self.active_selection_revision)
            .field("catalog_digest", &self.catalog_digest)
            .field("integration_digest", &self.integration_digest)
            .field("final_command", &self.final_command)
            .finish_non_exhaustive()
    }
}

impl<H: Send> PublishedCodexCapture<H> {
    pub(crate) fn preview_id(&self) -> uuid::Uuid {
        self.preview_id
    }

    pub(crate) fn snapshot(&self) -> CaptureFenceSnapshot {
        self.snapshot
    }

    pub(crate) fn workspace_id(&self) -> &str {
        &self.workspace_id
    }

    pub(crate) fn catalog_digest(&self) -> &str {
        &self.catalog_digest
    }

    pub(crate) fn integration_digest(&self) -> &str {
        &self.integration_digest
    }

    pub(crate) fn final_command(&self) -> &LeafCommand {
        &self.final_command
    }

    pub(crate) fn expires_at(&self) -> Instant {
        self.expires_at
    }

    /// Explicitly invalidates this capture and releases any bound custody lease.
    /// If `status_revalidate` is currently in flight (`Validating`), latches
    /// `invalidated = true` permanently BEFORE unpublishing so the in-flight
    /// validator observes `ExplicitlyInvalidated` and releases the handle upon
    /// return instead of restoring `Bound`.
    pub(crate) fn invalidate_and_release<O: CaptureObserver<Handle = H>>(
        &self,
        capture_owner: &ConfigurationCaptureOwner,
        observer: &O,
    ) {
        let to_release = {
            let mut guard = self.lease_state.lock().unwrap_or_else(|e| e.into_inner());
            match std::mem::replace(&mut *guard, CaptureLeaseState::Invalidated) {
                CaptureLeaseState::Bound(handle) => Some(handle),
                CaptureLeaseState::Validating { .. } => {
                    *guard = CaptureLeaseState::Validating { invalidated: true };
                    None
                }
                CaptureLeaseState::Invalidated => None,
            }
        };
        capture_owner.unpublish(self.preview_id);
        if let Some(handle) = to_release {
            observer.release(handle, OBSERVER_OP_DEADLINE);
        }
    }

    /// Repeats fresh bounded validation without running probes, repairing files,
    /// or extending the original 30-second `expires_at`.
    pub(crate) fn status_revalidate<O: CaptureObserver<Handle = H>>(
        &self,
        state: &AppState,
        live_env: &LiveCaptureEnvironment,
        native_evidence_owner: &EvidenceOwnerToken,
        executable_custody_owner: &EvidenceOwnerToken,
        context_evidence_owner: &EvidenceOwnerToken,
        observer: &O,
    ) -> CaptureStatus {
        self.status_revalidate_at(
            state,
            live_env,
            native_evidence_owner,
            executable_custody_owner,
            context_evidence_owner,
            observer,
            Instant::now(),
        )
    }

    pub(crate) fn status_revalidate_at<O: CaptureObserver<Handle = H>>(
        &self,
        state: &AppState,
        live_env: &LiveCaptureEnvironment,
        native_evidence_owner: &EvidenceOwnerToken,
        executable_custody_owner: &EvidenceOwnerToken,
        context_evidence_owner: &EvidenceOwnerToken,
        observer: &O,
        now: Instant,
    ) -> CaptureStatus {
        // 1. Single-flight claim of the bound lease handle.
        let handle = {
            let mut guard = self.lease_state.lock().unwrap_or_else(|e| e.into_inner());
            match &*guard {
                CaptureLeaseState::Invalidated => {
                    return CaptureStatus::Invalidated(
                        StatusInvalidationReason::PreviouslyInvalidated,
                    );
                }
                CaptureLeaseState::Validating { .. } => {
                    return CaptureStatus::Busy;
                }
                CaptureLeaseState::Bound(_) => {}
            }
            let prev = std::mem::replace(
                &mut *guard,
                CaptureLeaseState::Validating { invalidated: false },
            );
            match prev {
                CaptureLeaseState::Bound(h) => h,
                _ => unreachable!("checked Bound above"),
            }
        };
        let mut panic_guard = ValidatingPanicGuard::arm(
            &self.lease_state,
            &state.capture_owner,
            self.preview_id,
            observer,
            handle,
        );

        // 2. Pre-IPC checks: expiry, evidence owners, env, live owners, published fence.
        if now >= self.expires_at {
            return panic_guard.finalize_invalid(StatusInvalidationReason::Expired);
        }
        if !self.native_evidence_owner.ptr_eq(native_evidence_owner)
            || !self
                .executable_custody_owner
                .ptr_eq(executable_custody_owner)
            || !self.context_evidence_owner.ptr_eq(context_evidence_owner)
        {
            return panic_guard.finalize_invalid(StatusInvalidationReason::EvidenceOwnerChanged);
        }
        let native_pair = NativeCustodyPair {
            evidence: native_evidence_owner.clone(),
            executable: executable_custody_owner.clone(),
        };
        if live_env.codex_home_override.is_some()
            || live_env.env_home.as_deref() != live_env.startup_env.home_dir.as_deref()
        {
            return panic_guard.finalize_invalid(StatusInvalidationReason::OwnerChanged);
        }
        let Some(transient_lease) = self.weak_workspace_lease.upgrade() else {
            return panic_guard.finalize_invalid(StatusInvalidationReason::WorkspaceChanged);
        };
        let Some(metadata_store) = self.verify_live_app_owners(state, &transient_lease) else {
            return panic_guard.finalize_invalid(StatusInvalidationReason::WorkspaceChanged);
        };
        if matches!(
            *self.lease_state.lock().unwrap_or_else(|e| e.into_inner()),
            CaptureLeaseState::Validating { invalidated: true } | CaptureLeaseState::Invalidated
        ) {
            return panic_guard.finalize_invalid(StatusInvalidationReason::ExplicitlyInvalidated);
        }
        if state
            .capture_owner
            .verify_native_published(
                self.preview_id,
                &self.snapshot,
                &live_env.startup_env,
                &native_pair,
            )
            .is_err()
        {
            return panic_guard.finalize_invalid(StatusInvalidationReason::OwnerChanged);
        }

        // 3. Fresh bounded metadata re-reads outside all application locks.
        let memory = match metadata_store.try_read_workspace_memory_strict(&transient_lease) {
            Ok(m) => m,
            Err(_) => {
                return panic_guard
                    .finalize_invalid(StatusInvalidationReason::WorkspaceMemoryChanged);
            }
        };
        let sorted_ids = match normalize_strict_active_selection(
            &memory.active_harness_ids,
            &self.harness_registry,
        ) {
            Ok(ids) => ids,
            Err(_) => {
                return panic_guard
                    .finalize_invalid(StatusInvalidationReason::WorkspaceMemoryChanged);
            }
        };
        if memory.active_harness_revision != self.active_selection_revision
            || sorted_ids != self.sorted_active_tool_ids
        {
            return panic_guard.finalize_invalid(StatusInvalidationReason::WorkspaceMemoryChanged);
        }
        if !self.hook_observation_stamp.matches_current() {
            return panic_guard.finalize_invalid(StatusInvalidationReason::HookObservationChanged);
        }
        let expected_fp = expected_standard_posix_codex_fingerprint();
        match self.hook_observation_store.read_strict(&transient_lease) {
            Ok(obs) if obs.fingerprint == expected_fp => {
                drop(obs);
            }
            _ => {
                return panic_guard
                    .finalize_invalid(StatusInvalidationReason::HookObservationChanged);
            }
        }
        // Release strong `Arc<WorkspaceLease>` BEFORE slow worker IPC so
        // `.sidecar.lock` is never pinned across concurrent workspace switches.
        drop(metadata_store);
        drop(transient_lease);

        // 4. Slow five-resource physical observer revalidation outside locks.
        match observer.revalidate(panic_guard.handle_ref(), OBSERVER_OP_DEADLINE) {
            ObserverRevalidateOutcome::Fresh => {}
            ObserverRevalidateOutcome::DrainedOrQuarantined(reason) => {
                // Slot is already drained/quarantined; do NOT call observer.release again.
                panic_guard.drop_drained_handle();
                return panic_guard.finalize_invalid(reason);
            }
            ObserverRevalidateOutcome::StillBoundFailure(reason) => {
                return panic_guard.finalize_invalid(reason);
            }
        }

        // 5. Post-IPC re-verification: catch controlled mutations, workspace swaps,
        // expiry, or concurrent explicit invalidation during the slow IPC.
        let post_now = Instant::now().max(now);
        if post_now >= self.expires_at {
            return panic_guard.finalize_invalid(StatusInvalidationReason::Expired);
        }
        if !self.verify_live_app_owners_still_match(state) {
            return panic_guard.finalize_invalid(StatusInvalidationReason::WorkspaceChanged);
        }
        if matches!(
            *self.lease_state.lock().unwrap_or_else(|e| e.into_inner()),
            CaptureLeaseState::Validating { invalidated: true } | CaptureLeaseState::Invalidated
        ) {
            return panic_guard.finalize_invalid(StatusInvalidationReason::ExplicitlyInvalidated);
        }
        if state
            .capture_owner
            .verify_native_published(
                self.preview_id,
                &self.snapshot,
                &live_env.startup_env,
                &native_pair,
            )
            .is_err()
        {
            return panic_guard.finalize_invalid(StatusInvalidationReason::OwnerChanged);
        }

        // 6. Check whether `invalidate_and_release` latched `invalidated = true` while Validating.
        {
            let mut guard = self.lease_state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*guard, CaptureLeaseState::Validating { invalidated: false }) {
                let restored = panic_guard.take_and_disarm();
                *guard = CaptureLeaseState::Bound(restored);
                return CaptureStatus::Valid {
                    expires_at: self.expires_at,
                };
            }
        }
        panic_guard.finalize_invalid(StatusInvalidationReason::ExplicitlyInvalidated)
    }

    fn verify_live_app_owners(
        &self,
        state: &AppState,
        transient_lease: &Arc<WorkspaceLease>,
    ) -> Option<crate::metadata::MetadataStore> {
        // Sequential, non-overlapping locks (never holding workspace + harness_catalog together,
        // and never acquiring `fence` under either).
        let metadata_store = {
            let ws_guard = state.workspace.lock().ok()?;
            let ws = ws_guard.as_ref()?;
            let current_lease = ws.lease.as_ref()?;
            if !Arc::ptr_eq(transient_lease, current_lease)
                || !Arc::ptr_eq(
                    &self.hook_observation_store,
                    &ws.metadata.hook_observation_owner(),
                )
                || ws.metadata.root_path() != self.metadata_root
                || !self.hook_observation_stamp.matches_current()
            {
                return None;
            }
            ws.metadata.reopen_with_shared_workspace_memory()
        };
        let catalog_ok = {
            let catalog_guard = state.harness_catalog.read().ok()?;
            Arc::ptr_eq(&self.harness_registry, &catalog_guard)
        };
        catalog_ok.then_some(metadata_store)
    }

    /// Zero-allocation, ABA-free owner verification used after slow IPC once
    /// `transient_lease` has already been dropped. Comparing `Weak::as_ptr`
    /// against live `Arc::as_ptr` is strictly ABA-free because `ArcInner`
    /// remains allocated for the lifetime of `self.weak_workspace_lease`.
    fn verify_live_app_owners_still_match(&self, state: &AppState) -> bool {
        let ws_ok = {
            let Ok(ws_guard) = state.workspace.lock() else {
                return false;
            };
            ws_guard.as_ref().is_some_and(|ws| {
                ws.lease.as_ref().is_some_and(|cur| {
                    std::ptr::eq(self.weak_workspace_lease.as_ptr(), Arc::as_ptr(cur))
                }) && Arc::ptr_eq(
                    &self.hook_observation_store,
                    &ws.metadata.hook_observation_owner(),
                ) && ws.metadata.root_path() == self.metadata_root
                    && self.hook_observation_stamp.matches_current()
            })
        };
        let cat_ok = {
            let Ok(catalog_guard) = state.harness_catalog.read() else {
                return false;
            };
            Arc::ptr_eq(&self.harness_registry, &catalog_guard)
        };
        ws_ok && cat_ok
    }
}

pub(crate) fn derive_workspace_id(canonical_workspace_root_utf8: &str) -> String {
    hex::encode(Sha256::digest(canonical_workspace_root_utf8.as_bytes()))
}

fn path_to_scalar_utf8(path: &Path, platform: LeafPlatform) -> Result<String, CaptureError> {
    let s = path
        .to_str()
        .ok_or(CaptureError::Unavailable(UnavailableReason::InvalidPath))?;
    validate_absolute_path(s, platform)
        .map_err(|_| CaptureError::Unavailable(UnavailableReason::InvalidPath))?;
    if (s.len() > 1 && s.ends_with('/'))
        || path.components().any(|c| {
            matches!(
                c,
                std::path::Component::CurDir | std::path::Component::ParentDir
            )
        })
    {
        return Err(CaptureError::Unavailable(UnavailableReason::InvalidPath));
    }
    Ok(s.to_owned())
}

fn normalize_strict_active_selection(
    raw_ids: &[String],
    stock_registry: &ResolvedHarnessRegistry,
) -> Result<Vec<String>, CaptureError> {
    if raw_ids.len() > MAX_LIST_ITEMS {
        return Err(CaptureError::Unavailable(
            UnavailableReason::ActiveSelectionInvalid,
        ));
    }
    let mut unique = BTreeSet::new();
    for id in raw_ids {
        validate_stock_tool_id(id)
            .map_err(|_| CaptureError::Unavailable(UnavailableReason::ActiveSelectionInvalid))?;
        let is_active_stock_canonical = stock_registry
            .get(id)
            .is_some_and(|h| !h.definition.retired && h.definition.id == *id);
        if !is_active_stock_canonical {
            return Err(CaptureError::Unavailable(
                UnavailableReason::ActiveSelectionInvalid,
            ));
        }
        if !unique.insert(id.clone()) {
            return Err(CaptureError::Unavailable(
                UnavailableReason::ActiveSelectionInvalid,
            ));
        }
    }
    if !unique.contains(CODEX_TOOL_ID) {
        return Err(CaptureError::Unavailable(
            UnavailableReason::ActiveSelectionInvalid,
        ));
    }
    Ok(unique.into_iter().collect())
}

/// Executes one dormant Stage 3 capture and atomic publication pass.
pub(crate) fn capture_codex_configuration<O: CaptureObserver>(
    state: &AppState,
    request: &CodexCaptureRequest<'_>,
    observer: &O,
) -> Result<PublishedCodexCapture<O::Handle>, CaptureError> {
    capture_codex_configuration_inner(
        state,
        request,
        observer,
        #[cfg(test)]
        None,
    )
}

#[cfg(test)]
pub(crate) fn capture_codex_configuration_with_hooks<O: CaptureObserver>(
    state: &AppState,
    request: &CodexCaptureRequest<'_>,
    observer: &O,
    hooks: CaptureRaceHooks<'_>,
) -> Result<PublishedCodexCapture<O::Handle>, CaptureError> {
    capture_codex_configuration_inner(state, request, observer, Some(hooks))
}

fn capture_codex_configuration_inner<O: CaptureObserver>(
    state: &AppState,
    request: &CodexCaptureRequest<'_>,
    observer: &O,
    #[cfg(test)] hooks: Option<CaptureRaceHooks<'_>>,
) -> Result<PublishedCodexCapture<O::Handle>, CaptureError> {
    let capture_started_at = Instant::now();

    // 1. Pre-I/O profile, model, environment, and owner fence snapshot (outside legacy locks).
    if request.platform != LeafPlatform::MacosArm64 || request.requested_tool_id != CODEX_TOOL_ID {
        return Err(CaptureError::Unavailable(
            UnavailableReason::UnsupportedProfile,
        ));
    }
    validate_text(request.model_id, MAX_MODEL_ID_BYTES, false, true)
        .map_err(|_| CaptureError::Unavailable(UnavailableReason::InvalidModelId))?;

    if request.live_env.codex_home_override.is_some() {
        return Err(CaptureError::Unavailable(
            UnavailableReason::CodexHomeOverrideRejected,
        ));
    }
    let home_utf8 = path_to_scalar_utf8(request.home_root, request.platform)?;
    if request.live_env.env_home.as_deref() != Some(request.home_root)
        || request.live_env.startup_env.home_dir.as_deref() != Some(request.home_root)
        || request.live_env.startup_env.scripts_source_dir.as_deref()
            != Some(request.packaged_root.as_path())
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::EnvironmentDrift,
        ));
    }
    let expected_harnesses_path = request.home_root.join(".orkworks").join("harnesses.json");
    if state.harness_store.path() != expected_harnesses_path {
        return Err(CaptureError::Unavailable(
            UnavailableReason::HarnessStorePathMismatch,
        ));
    }

    let snapshot = state
        .capture_owner
        .snapshot_if_available_matching_env(&request.live_env.startup_env)
        .map_err(|e| CaptureError::Unavailable(UnavailableReason::OwnerUnavailable(e)))?;
    if snapshot.epoch == 0 || snapshot.epoch == u64::MAX {
        return Err(CaptureError::Unavailable(
            UnavailableReason::EpochBoundaryInvalid,
        ));
    }
    if snapshot.workspace_generation == 0 {
        return Err(CaptureError::Unavailable(
            UnavailableReason::WorkspaceNotAdopted,
        ));
    }

    let Some(native_ev) = request.native_isolation else {
        return Err(CaptureError::Unavailable(
            UnavailableReason::MissingNativeIsolationEvidence,
        ));
    };
    let Some(context_ev) = request.session_start_context else {
        return Err(CaptureError::Unavailable(
            UnavailableReason::MissingSessionStartContextEvidence,
        ));
    };
    if native_ev.isolation_advertisement != IsolationAdvertisement::Advertised {
        return Err(CaptureError::Unavailable(
            UnavailableReason::IsolationNotAdvertised,
        ));
    }
    let build_identity = request.live_env.startup_env.build_identity;
    if native_ev.capture_owner_id != snapshot.owner_id
        || native_ev.capture_epoch != snapshot.epoch
        || native_ev.workspace_generation != snapshot.workspace_generation
        || native_ev.build_identity != build_identity
        || native_ev.platform != request.platform
        || native_ev.tool_id != CODEX_TOOL_ID
        || native_ev.model_id != request.model_id
        || native_ev.verified_tool_version < CODEX_MIN_VERSION
        || native_ev.capability_evidence_revision == 0
        || validate_opaque_id(&native_ev.capability_evidence_id).is_err()
        || validate_absolute_path(&native_ev.canonical_executable, request.platform).is_err()
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NativeIsolationEvidenceMismatch,
        ));
    }
    let native_pair = NativeCustodyPair {
        evidence: native_ev.evidence_owner.clone(),
        executable: native_ev.executable_custody.clone(),
    };
    if state
        .capture_owner
        .verify_native_registration(&snapshot, &request.live_env.startup_env, &native_pair)
        .is_err()
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NativeIsolationEvidenceMismatch,
        ));
    }
    if context_ev.capture_owner_id != snapshot.owner_id
        || context_ev.capture_epoch != snapshot.epoch
        || context_ev.workspace_generation != snapshot.workspace_generation
        || context_ev.build_identity != build_identity
        || context_ev.policy != SessionStartContextPolicy::QualifiedExactOneTurnV1
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::SessionStartContextEvidenceMismatch,
        ));
    }

    // Acquire and drop `workspace` and `harness_catalog` sequentially (never overlapping,
    // and never acquiring `fence` under either).
    let (
        workspace_path,
        workspace_utf8,
        metadata_root,
        transient_lease,
        metadata_store,
        hook_store,
        hook_stamp,
    ) = {
        let ws_guard = state
            .workspace
            .lock()
            .map_err(|_| CaptureError::Unavailable(UnavailableReason::WorkspaceMissing))?;
        let ws = ws_guard.as_ref().ok_or(CaptureError::Unavailable(
            UnavailableReason::WorkspaceMissing,
        ))?;
        let lease = ws.lease.clone().ok_or(CaptureError::Unavailable(
            UnavailableReason::WorkspaceLeaseMissing,
        ))?;
        let workspace_utf8 = path_to_scalar_utf8(&ws.path, request.platform)?;
        let hook_store = ws.metadata.hook_observation_owner();
        let hook_stamp = hook_store.stamp();
        let metadata_store = ws.metadata.reopen_with_shared_workspace_memory();
        (
            ws.path.clone(),
            workspace_utf8,
            ws.metadata.root_path(),
            lease,
            metadata_store,
            hook_store,
            hook_stamp,
        )
    };
    if native_ev.canonical_workspace_root != workspace_utf8 {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NativeIsolationEvidenceMismatch,
        ));
    }
    let live_registry = {
        let catalog_guard = state
            .harness_catalog
            .read()
            .map_err(|_| CaptureError::Unavailable(UnavailableReason::NonStockCatalog))?;
        Arc::clone(&catalog_guard)
    };

    // 2. Slow bounded validation, stock resolution, strict metadata reads, and five-resource custody
    //    (all outside application locks and `fence`).
    let embedded_bytes = EMBEDDED_BUILTINS.as_bytes();
    if embedded_bytes.len() > EMBEDDED_BUILTINS_MAX_BYTES {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NonStockCatalog,
        ));
    }
    let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS)
        .map_err(|_| CaptureError::Unavailable(UnavailableReason::NonStockCatalog))?;
    let stock_registry = resolve_document(&builtins, &HarnessUserDocument::default())
        .map_err(|_| CaptureError::Unavailable(UnavailableReason::NonStockCatalog))?;
    if !live_registry.matches_exact_stock(&stock_registry) {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NonStockCatalog,
        ));
    }
    let stock_codex = stock_registry
        .get(CODEX_TOOL_ID)
        .filter(|h| !h.definition.retired && h.definition.id == CODEX_TOOL_ID)
        .ok_or(CaptureError::Unavailable(
            UnavailableReason::NonStockCatalog,
        ))?;
    let template_cmd = stock_codex.build_launch(&workspace_utf8, Some(request.model_id));
    if template_cmd.program != CODEX_TOOL_ID
        || template_cmd.cwd != workspace_utf8
        || template_cmd.args.as_slice() != ["--model", request.model_id]
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NonStockCatalog,
        ));
    }
    let resolved_command = LeafCommand {
        program: native_ev.canonical_executable.clone(),
        argv: template_cmd.args.clone(),
        cwd: workspace_utf8.clone(),
    };
    let rendered_final_args =
        render_isolated_arguments(&template_cmd.args, IsolationAdvertisement::Advertised);
    if rendered_final_args.len() > MAX_ARGV_COUNT
        || rendered_final_args
            .iter()
            .any(|arg| arg.len() > MAX_ARG_BYTES)
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::CommandLimitExceeded,
        ));
    }
    let final_command = LeafCommand {
        program: native_ev.canonical_executable.clone(),
        argv: rendered_final_args,
        cwd: workspace_utf8.clone(),
    };
    if native_ev.verified_base_command != resolved_command
        || native_ev.verified_final_command != final_command
    {
        return Err(CaptureError::Unavailable(
            UnavailableReason::NativeIsolationEvidenceMismatch,
        ));
    }

    // Strict workspace.json read (no unwrap_or_default; caller-ordered IDs sorted by UTF-8 bytes).
    let memory = metadata_store
        .try_read_workspace_memory_strict(&transient_lease)
        .map_err(|e| CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(e)))?;
    let sorted_active_tool_ids =
        normalize_strict_active_selection(&memory.active_harness_ids, &stock_registry)?;
    let active_selection_revision = memory.active_harness_revision;
    drop(memory);
    drop(metadata_store);

    // Strict codex-hook-observation.json read (verified against pure #1959 expected fingerprint).
    if !hook_stamp.matches_current() {
        return Err(CaptureError::Changed);
    }
    let expected_fingerprint = expected_standard_posix_codex_fingerprint();
    let observed_hook = hook_store
        .read_strict(&transient_lease)
        .map_err(|e| CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(e)))?;
    let fp_matches = observed_hook.fingerprint == expected_fingerprint;
    drop(observed_hook);
    if !fp_matches {
        return Err(CaptureError::Unavailable(
            UnavailableReason::HookObservationFingerprintMismatch,
        ));
    }

    // Downgrade strong `Arc<WorkspaceLease>` to `Weak<WorkspaceLease>` BEFORE slow
    // worker IPC so `.sidecar.lock` is never pinned across concurrent workspace switches.
    let weak_workspace_lease = Arc::downgrade(&transient_lease);
    drop(transient_lease);

    // Five-resource physical custody observation outside all locks.
    let (lease_handle, lease_expires_at, observed_five) = observer.bind_and_observe_five(
        &workspace_path,
        request.home_root,
        request.packaged_root.as_path(),
        CAPTURE_TTL,
        OBSERVER_OP_DEADLINE,
    )?;
    let bind_guard = BindHandleGuard::new(observer, lease_handle);
    let expires_at = (capture_started_at + CAPTURE_TTL).min(lease_expires_at);

    #[cfg(test)]
    if let Some(hook) = hooks.as_ref().and_then(|h| h.after_observer_bind) {
        hook();
    }

    // Build canonical leaves transiently, compute commitments, and drop raw bytes immediately.
    let workspace_id = derive_workspace_id(&workspace_utf8);
    let commitments_result =
        (|| -> Result<super::codex_capture_leaves::LeafCommitments, CaptureError> {
            let builtin_b64 = encode_canonical_base64(embedded_bytes, EMBEDDED_BUILTINS_MAX_BYTES)
                .map_err(|e| CaptureError::Unavailable(UnavailableReason::LeafEncodingFailed(e)))?;
            let catalog_leaf = CatalogLeafV1 {
                schema_version: CATALOG_SCHEMA_VERSION,
                kind: CATALOG_KIND.into(),
                owner_instance_id: snapshot.owner_id.to_string(),
                owner_revision: snapshot.epoch.to_string(),
                sidecar_build_id: hex::encode(build_identity),
                platform: request.platform,
                requested_tool_id: CODEX_TOOL_ID.into(),
                model_id: request.model_id.into(),
                builtin_document_base64: builtin_b64,
                user_document_state: USER_DOCUMENT_STATE_ABSENT.into(),
                resolver_policy: RESOLVER_POLICY_STOCK_V1.into(),
                resolved_command,
            };
            let catalog_bytes = super::codex_capture_leaves::encode_catalog_leaf(&catalog_leaf)
                .map_err(|e| CaptureError::Unavailable(UnavailableReason::LeafEncodingFailed(e)))?;
            let cat_digest = super::codex_capture_leaves::digest_catalog_bytes(&catalog_bytes);
            drop(catalog_bytes);

            let packaged_utf8 = request.packaged_root.as_utf8();
            let inventory = vec![
                LeafInventoryItem {
                    id: "codex-hook-fragment".into(),
                    role: LeafResourceRole::NativeOwnedFragment,
                    presence: LeafPresence::Required,
                },
                LeafInventoryItem {
                    id: "installed-metadata-helper".into(),
                    role: LeafResourceRole::InstalledAsset,
                    presence: LeafPresence::Required,
                },
                LeafInventoryItem {
                    id: "installed-reporter".into(),
                    role: LeafResourceRole::InstalledAsset,
                    presence: LeafPresence::Required,
                },
                LeafInventoryItem {
                    id: "source-metadata-helper".into(),
                    role: LeafResourceRole::SourceAsset,
                    presence: LeafPresence::Required,
                },
                LeafInventoryItem {
                    id: "source-reporter".into(),
                    role: LeafResourceRole::SourceAsset,
                    presence: LeafPresence::Required,
                },
            ];
            let encode_res = |bytes: &[u8]| -> Result<Option<String>, CaptureError> {
                encode_canonical_base64(
                    bytes,
                    super::codex_capture_leaves::RESOURCE_DECODED_MAX_BYTES,
                )
                .map(Some)
                .map_err(|e| CaptureError::Unavailable(UnavailableReason::LeafEncodingFailed(e)))
            };
            let resources = vec![
                LeafResourceRecord {
                    id: "codex-hook-fragment".into(),
                    role: LeafResourceRole::NativeOwnedFragment,
                    path: format!("{workspace_utf8}/.codex/hooks.json"),
                    state: LeafResourceState::Regular,
                    bytes_base64: encode_res(&observed_five.codex_hook_fragment)?,
                },
                LeafResourceRecord {
                    id: "installed-metadata-helper".into(),
                    role: LeafResourceRole::InstalledAsset,
                    path: format!("{home_utf8}/.orkworks/hook-scripts/session-metadata.py"),
                    state: LeafResourceState::Regular,
                    bytes_base64: encode_res(&observed_five.installed_metadata_helper)?,
                },
                LeafResourceRecord {
                    id: "installed-reporter".into(),
                    role: LeafResourceRole::InstalledAsset,
                    path: format!("{home_utf8}/.orkworks/hook-scripts/report-harness-event.sh"),
                    state: LeafResourceState::Regular,
                    bytes_base64: encode_res(&observed_five.installed_reporter)?,
                },
                LeafResourceRecord {
                    id: "source-metadata-helper".into(),
                    role: LeafResourceRole::SourceAsset,
                    path: format!("{packaged_utf8}/session-metadata.py"),
                    state: LeafResourceState::Regular,
                    bytes_base64: encode_res(&observed_five.source_metadata_helper)?,
                },
                LeafResourceRecord {
                    id: "source-reporter".into(),
                    role: LeafResourceRole::SourceAsset,
                    path: format!("{packaged_utf8}/report-harness-event.sh"),
                    state: LeafResourceState::Regular,
                    bytes_base64: encode_res(&observed_five.source_reporter)?,
                },
            ];
            let integration_leaf = IntegrationLeafV1 {
                schema_version: INTEGRATION_SCHEMA_VERSION,
                kind: INTEGRATION_KIND.into(),
                owner_instance_id: snapshot.owner_id.to_string(),
                owner_revision: snapshot.epoch.to_string(),
                workspace_id: workspace_id.clone(),
                workspace_generation: snapshot.workspace_generation.to_string(),
                catalog_digest: cat_digest,
                selected_tool_id: CODEX_TOOL_ID.into(),
                adapter: LeafAdapter {
                    binding: CODEX_TOOL_ID.into(),
                    representative_tool_id: Some(CODEX_TOOL_ID.into()),
                    policy_version: ADAPTER_POLICY_VERSION_V1.into(),
                },
                active_selection: LeafActiveSelection {
                    revision: active_selection_revision.to_string(),
                    tool_ids: sorted_active_tool_ids.clone(),
                },
                inventory,
                resources,
                runtime_policy: LeafRuntimePolicy::fixed_v1(),
                final_command: final_command.clone(),
            };
            compute_leaf_commitments(&catalog_leaf, &integration_leaf)
                .map_err(|e| CaptureError::Unavailable(UnavailableReason::LeafEncodingFailed(e)))
        })();
    // Drop ephemeral five-resource bytes immediately regardless of outcome.
    drop(observed_five);

    let commitments = commitments_result?;

    // 3. Final owner re-check + atomic owner-fenced publication (`publish_if_current`).
    if Instant::now() >= expires_at {
        return Err(CaptureError::Unavailable(
            UnavailableReason::ExpiredBeforePublish,
        ));
    }
    let owners_still_match = {
        let ws_ok = {
            let Ok(ws_guard) = state.workspace.lock() else {
                return Err(CaptureError::Changed);
            };
            ws_guard.as_ref().is_some_and(|ws| {
                ws.lease.as_ref().is_some_and(|cur| {
                    std::ptr::eq(weak_workspace_lease.as_ptr(), Arc::as_ptr(cur))
                }) && Arc::ptr_eq(&hook_store, &ws.metadata.hook_observation_owner())
                    && ws.metadata.root_path() == metadata_root
                    && hook_stamp.matches_current()
            })
        };
        let cat_ok = {
            let Ok(catalog_guard) = state.harness_catalog.read() else {
                return Err(CaptureError::Changed);
            };
            Arc::ptr_eq(&live_registry, &catalog_guard)
        };
        ws_ok && cat_ok
    };
    if !owners_still_match {
        return Err(CaptureError::Changed);
    }

    #[cfg(test)]
    if let Some(hook) = hooks.as_ref().and_then(|h| h.before_atomic_publish) {
        hook();
    }

    let preview_id = uuid::Uuid::new_v4();
    if let Err(err) = state.capture_owner.publish_native_if_current(
        &snapshot,
        &request.live_env.startup_env,
        preview_id,
        &native_pair,
    ) {
        return Err(match err {
            CaptureUnavailable::EpochChanged
            | CaptureUnavailable::WorkspaceGenerationChanged
            | CaptureUnavailable::WriterInFlight
            | CaptureUnavailable::OwnerReplaced
            | CaptureUnavailable::EnvironmentReplaced => CaptureError::Changed,
            other => CaptureError::Unavailable(UnavailableReason::OwnerUnavailable(other)),
        });
    }

    let lease_handle = bind_guard.take_for_publish();
    Ok(PublishedCodexCapture {
        preview_id,
        snapshot,
        workspace_id,
        canonical_workspace_root: workspace_utf8,
        metadata_root,
        tool_id: CODEX_TOOL_ID.into(),
        model_id: request.model_id.into(),
        active_selection_revision,
        sorted_active_tool_ids,
        catalog_digest: commitments.catalog_digest,
        integration_digest: commitments.integration_digest,
        final_command,
        expires_at,
        weak_workspace_lease,
        hook_observation_store: hook_store,
        hook_observation_stamp: hook_stamp,
        harness_registry: live_registry,
        native_evidence_owner: native_ev.evidence_owner.clone(),
        executable_custody_owner: native_ev.executable_custody.clone(),
        context_evidence_owner: context_ev.evidence_owner.clone(),
        lease_state: Mutex::new(CaptureLeaseState::Bound(lease_handle)),
    })
}

#[cfg(test)]
#[path = "codex_capture_producer_tests.rs"]
mod tests;
