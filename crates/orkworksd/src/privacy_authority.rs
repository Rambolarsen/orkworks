//! Provider authorization store (GDPR provider controls, #2174).
//! Desktop-main reviewed Peon and Taskmaster approval persists grants enforced
//! at live Peon (Ollama + CLI) and Taskmaster Brain CLI dispatch boundaries.
//! The document is not provider preferences.
#![allow(dead_code)]

mod catalog_revocation;
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
mod codex_catalog;
mod codex_policy;
mod codex_updates;
#[cfg(any(all(test, unix), all(target_os = "macos", target_arch = "aarch64")))]
mod verified_claude;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(crate) use verified_claude::native::InventoryImage;
#[cfg(any(test, all(target_os = "macos", target_arch = "aarch64")))]
mod verified_codex;
pub(crate) use catalog_revocation::{
    revoke_for_harness_catalog_change, revoke_taskmaster_for_inference_trust_change,
};
mod ollama_route;
mod peon_dispatch;
pub(crate) use peon_dispatch::{
    run_peon_output_for_caller, run_peon_output_for_capture, run_peon_title_for_caller,
    PeonAdmissionReceipt, PeonGuardedOutcome, PeonPrivacyBlockReason,
};
mod peon_route;
pub(crate) use peon_route::review_peon_policy;
pub(crate) use peon_route::{
    approve_peon_review, preview_peon, with_peon_capture_grant, PeonReviewToken,
};
pub(crate) use taskmaster_route::review_taskmaster_policy;
mod storage;
mod taskmaster_dispatch;
pub(crate) use taskmaster_dispatch::{
    inspect_brain_privacy_status, prepare_brain_admission, TaskmasterAdmissionReceipt,
    TaskmasterPrivacyBlockReason,
};
mod taskmaster_route;
#[cfg(any(
    test,
    all(
        windows,
        target_arch = "x86_64",
        feature = "windows-brain-qualification"
    )
))]
pub(crate) use taskmaster_route::prepare_taskmaster_review;
pub(crate) use taskmaster_route::{
    approve_taskmaster_review, preview_taskmaster, revoke_taskmaster_for_settings_change,
    TaskmasterReviewToken,
};
#[cfg(test)]
mod catalog_revocation_tests;
#[cfg(test)]
mod peon_dispatch_tests;
#[cfg(test)]
mod taskmaster_dispatch_tests;
#[cfg(test)]
mod taskmaster_route_tests;
#[cfg(test)]
mod tests;

use crate::{harness::definition::parse_strict_json, workspace_runtime::WorkspaceIdentity};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
};
use uuid::Uuid;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_GRANTS: usize = 256;
const DOCUMENT: &str = "authority.json";
const PENDING: &str = ".publication-pending";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Revision([u8; 16]);

impl Revision {
    fn new() -> Self {
        Self(*Uuid::new_v4().as_bytes())
    }

    fn valid(self) -> bool {
        let id = Uuid::from_bytes(self.0);
        id.get_version_num() == 4 && id.get_variant() == uuid::Variant::RFC4122
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Purpose {
    Peon,
    TaskmasterManual,
    TaskmasterBackground,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Execution {
    Local,
    External,
    Unknown,
}

/// The initial policy deliberately requires an exact scope match. It does
/// not silently grant a possibly narrower scope which it cannot compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Context {
    PeonTerminal,
    SessionObservations,
    Workflow,
    SourceCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WorkspaceScope {
    canonical_path: String,
    directory_fingerprint: String,
}

impl WorkspaceScope {
    pub(crate) fn capture(
        identity: &WorkspaceIdentity,
        metadata_root: &Path,
    ) -> Result<Self, Error> {
        identity.revalidate().map_err(|_| Error::Unavailable)?;
        let origin =
            crate::workspace_runtime::read_origin_file(metadata_root).ok_or(Error::Unavailable)?;
        if origin.canonical_path != identity.canonical_path() {
            return Err(Error::Unavailable);
        }
        let scope = Self {
            canonical_path: identity
                .canonical_path()
                .to_str()
                .ok_or(Error::Unavailable)?
                .into(),
            directory_fingerprint: identity
                .privacy_fingerprint()
                .map_err(|_| Error::Unavailable)?,
        };
        if !scope.valid() {
            return Err(Error::Invalid);
        }
        identity.revalidate().map_err(|_| Error::Unavailable)?;
        Ok(scope)
    }

    pub(crate) fn canonical_path(&self) -> &str {
        &self.canonical_path
    }

    fn valid(&self) -> bool {
        safe_text(&self.canonical_path, 4096)
            && Path::new(&self.canonical_path).is_absolute()
            && digest(&self.directory_fingerprint)
    }
}

/// A sidecar-derived disclosure binding, not an IPC deserialization contract.
/// Transport fingerprints are opaque digests, not paths or credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Binding {
    pub(crate) workspace: WorkspaceScope,
    pub(crate) purpose: Purpose,
    pub(crate) provider: String,
    pub(crate) transport_fingerprint: String,
    pub(crate) model: String,
    pub(crate) endpoint: Option<String>,
    pub(crate) execution: Execution,
    pub(crate) context: Context,
    pub(crate) exclusions: Vec<String>,
    pub(crate) disclosure_version: u32,
}

impl Binding {
    fn valid(&self) -> bool {
        self.workspace.valid()
            && safe_text(&self.provider, 256)
            && digest(&self.transport_fingerprint)
            && safe_text(&self.model, 512)
            && self.endpoint.as_ref().is_none_or(|endpoint| {
                safe_text(endpoint, 2048)
                    && crate::providers::normalize_ollama_base_url(endpoint)
                        .is_ok_and(|canonical| canonical == *endpoint)
            })
            && (self.provider != "ollama" || self.endpoint.is_some())
            && self.disclosure_version != 0
            && self.exclusions.len() <= 64
            && self.exclusions.iter().all(|path| safe_text(path, 512))
            && match self.purpose {
                Purpose::Peon => {
                    self.context == Context::PeonTerminal && self.exclusions.is_empty()
                }
                _ => self.context != Context::PeonTerminal,
            }
    }

    fn key(&self) -> (&WorkspaceScope, Purpose) {
        (&self.workspace, self.purpose)
    }
}

fn safe_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Grant {
    pub(crate) revision: Revision,
    pub(crate) binding: Binding,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "codex_updates::present"
    )]
    update: Option<codex_updates::CodexUpdate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) revision: Option<Revision>,
    pub(crate) grants: Vec<Grant>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    version: u8,
    revision: Revision,
    grants: Vec<Grant>,
}

impl Document {
    fn version_for(grants: &[Grant]) -> u8 {
        if grants.iter().any(|g| g.update.is_some()) {
            2
        } else {
            1
        }
    }

    fn valid(&self) -> bool {
        let mut keys = HashSet::new();
        let mut revisions = HashSet::new();
        self.version == Self::version_for(&self.grants)
            && self.revision.valid()
            && self.grants.len() <= MAX_GRANTS
            && self.grants.iter().all(|grant| {
                grant.revision.valid()
                    && grant.binding.valid()
                    && grant
                        .update
                        .as_ref()
                        .is_none_or(|u| u.valid_for(&grant.binding))
                    && keys.insert(grant.binding.key())
                    && revisions.insert(grant.revision.0)
            })
    }

    fn snapshot(self) -> Snapshot {
        Snapshot {
            revision: Some(self.revision),
            grants: self.grants,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Invalid,
    Unavailable,
    Conflict,
    Limit,
    RecoveryRequired(Uuid),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mutation {
    Approve,
    Revoke(WorkspaceScope, Purpose),
    RevokeGrant(Revision),
    RevokePurpose(Purpose),
    RevokeTaskmaster,
    RevokeAll,
}

struct DenialIntent<'a>(&'a AtomicUsize);
impl<'a> DenialIntent<'a> {
    fn new(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter)
    }
}
impl Drop for DenialIntent<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct RecoveryToken([u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Marker {
    Missing,
    Clear,
    Pending(Uuid),
}

pub(crate) struct Store {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    claude_refresh: tokio::sync::Mutex<Option<std::time::Instant>>,
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    catalog_refresh: tokio::sync::Mutex<Option<std::time::Instant>>,
    status_cache: Mutex<std::collections::HashMap<Purpose, codex_policy::Status>>,
    root: PathBuf,
    // Local mutation serialization plus a separate immediate denial intent.
    // An unrelated successful mutation must never clear a failed revoke.
    failure: Mutex<Option<Mutation>>,
    failed_publication: AtomicBool,
    denial_intents: AtomicUsize,
    // Leaf in-memory queues for single-use reviewed-disclosure challenges.
    // Never acquired while holding `failure` or `storage::Owner`, and never
    // hold locks across I/O or drops.
    // Weak registration only after a successful capture-arm admission. The
    // owner never calls back into the store, so mutation -> capture is a leaf.
    capture_owner: Mutex<Weak<crate::peon_evaluation_capture::CaptureOwner>>,
    peon_reviews: Mutex<peon_route::PendingReviews>,
    taskmaster_reviews: Mutex<taskmaster_route::PendingTaskmasterReviews>,
}

impl Grant {
    pub(crate) fn verified_release_version(&self) -> Option<String> {
        self.update.as_ref().map(|u| u.version())
    }
}

impl Store {
    pub(crate) fn new(user_data_root: PathBuf) -> Self {
        Self {
            root: user_data_root.join("privacy"),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            claude_refresh: Default::default(),
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            catalog_refresh: Default::default(),
            status_cache: Default::default(),
            failure: Mutex::new(None),
            failed_publication: AtomicBool::new(false),
            denial_intents: AtomicUsize::new(0),
            capture_owner: Mutex::new(Weak::new()),
            peon_reviews: Mutex::new(peon_route::PendingReviews::default()),
            taskmaster_reviews: Mutex::new(taskmaster_route::PendingTaskmasterReviews::default()),
        }
    }

    fn attach_capture_owner(
        &self,
        owner: &Arc<crate::peon_evaluation_capture::CaptureOwner>,
    ) -> Result<(), Error> {
        *self.capture_owner.lock().map_err(|_| Error::Unavailable)? = Arc::downgrade(owner);
        Ok(())
    }

    fn retain_capture_grants(&self, grants: &[Grant]) {
        let owner = self
            .capture_owner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .upgrade();
        if let Some(owner) = owner {
            let _ = owner.revoke_unless_grant_current(|revision| {
                grants.iter().any(|grant| grant.revision == revision)
            });
        }
    }

    fn insert_pending_peon_review(
        &self,
        token: PeonReviewToken,
        now: std::time::Instant,
        review: peon_route::PendingPeonReview,
    ) -> Result<(), Error> {
        let evicted = {
            let mut guard = self.peon_reviews.lock().map_err(|_| Error::Unavailable)?;
            guard.insert(token, now, review)
        };
        drop(evicted);
        Ok(())
    }

    fn take_pending_peon_review(
        &self,
        token: PeonReviewToken,
        now: std::time::Instant,
    ) -> Result<Option<peon_route::PendingPeonReview>, Error> {
        let (matched, evicted) = {
            let mut guard = self.peon_reviews.lock().map_err(|_| Error::Unavailable)?;
            guard.take(token, now)
        };
        drop(evicted);
        Ok(matched)
    }

    fn clear_pending_peon_reviews(&self) {
        let evicted = match self.peon_reviews.lock() {
            Ok(mut guard) => guard.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        };
        drop(evicted);
    }

    fn insert_pending_taskmaster_review(
        &self,
        token: TaskmasterReviewToken,
        now: std::time::Instant,
        review: taskmaster_route::PendingTaskmasterReview,
    ) -> Result<(), Error> {
        let evicted = {
            let mut guard = self
                .taskmaster_reviews
                .lock()
                .map_err(|_| Error::Unavailable)?;
            guard.insert(token, now, review)
        };
        drop(evicted);
        Ok(())
    }

    fn take_pending_taskmaster_review(
        &self,
        token: TaskmasterReviewToken,
        now: std::time::Instant,
    ) -> Result<Option<taskmaster_route::PendingTaskmasterReview>, Error> {
        let (matched, evicted) = {
            let mut guard = self
                .taskmaster_reviews
                .lock()
                .map_err(|_| Error::Unavailable)?;
            guard.take(token, now)
        };
        drop(evicted);
        Ok(matched)
    }

    fn clear_pending_taskmaster_reviews(&self) {
        let evicted = match self.taskmaster_reviews.lock() {
            Ok(mut guard) => guard.clear(),
            Err(poisoned) => poisoned.into_inner().clear(),
        };
        drop(evicted);
    }

    #[cfg(test)]
    fn document_path(&self) -> PathBuf {
        self.root.join(DOCUMENT)
    }

    fn owner(&self) -> Result<storage::Owner, Error> {
        storage::Owner::acquire(&self.root).map_err(|_| Error::Unavailable)
    }

    pub(crate) fn inspect(&self) -> Result<Snapshot, Error> {
        let owner = self.owner()?;
        Self::read(&owner)
    }

    fn marker(bytes: Option<&[u8]>) -> Result<Marker, Error> {
        match bytes {
            None => Ok(Marker::Missing),
            Some(b"clear") => Ok(Marker::Clear),
            Some(bytes) => {
                let text = std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
                let id = Uuid::parse_str(text).map_err(|_| Error::Invalid)?;
                if id.to_string() != text || id.get_version_num() != 4 {
                    return Err(Error::Invalid);
                }
                Ok(Marker::Pending(id))
            }
        }
    }

    fn read_marker(owner: &storage::Owner) -> Result<Marker, Error> {
        // Classify bounded malformed markers consistently with explicit corrupt
        // recovery. A marker larger than MAX_BYTES remains unavailable.
        Self::marker(
            owner
                .read(PENDING, MAX_BYTES)
                .map_err(|_| Error::Unavailable)?
                .as_deref(),
        )
    }

    fn decode(marker: Marker, bytes: Option<&[u8]>) -> Result<Snapshot, Error> {
        match (marker, bytes) {
            (Marker::Pending(id), _) => Err(Error::RecoveryRequired(id)),
            (Marker::Missing, None) => Ok(Snapshot {
                revision: None,
                grants: Vec::new(),
            }),
            (Marker::Clear, Some(bytes)) => {
                let doc: Document =
                    parse_strict_json(bytes, MAX_BYTES).map_err(|_| Error::Invalid)?;
                if !doc.valid() {
                    return Err(Error::Invalid);
                }
                Ok(doc.snapshot())
            }
            _ => Err(Error::Invalid),
        }
    }

    fn read(owner: &storage::Owner) -> Result<Snapshot, Error> {
        let marker = Self::read_marker(owner)?;
        if let Marker::Pending(id) = marker {
            return Err(Error::RecoveryRequired(id));
        }
        Self::decode(
            marker,
            owner
                .read(DOCUMENT, MAX_BYTES)
                .map_err(|_| Error::Unavailable)?
                .as_deref(),
        )
    }

    pub(crate) fn locally_denied(&self) -> bool {
        // Observe intent completion first: a failed revoke publishes its
        // fence before dropping the intent's release count.
        self.denial_intents.load(Ordering::Acquire) != 0
            || self.failed_publication.load(Ordering::Acquire)
    }

    /// Take a grant revision during actual preparation, never merely from
    /// a saved preference. The caller also captures its own live fences.
    pub(crate) fn capture(&self, binding: &Binding) -> Result<Option<Revision>, Error> {
        self.with_current(binding, |grant, _| {
            grant.update.is_none().then_some(grant.revision)
        })
    }

    /// Caller must hold its existing live workspace/route admission checks.
    /// A captured revision cannot authorize a later revoke/regrant of the
    /// same tuple. The callback is a short start decision, not a model wait.
    pub(crate) fn with_admission<T>(
        &self,
        binding: &Binding,
        expected: Revision,
        start: impl FnOnce() -> T,
    ) -> Result<Option<T>, Error> {
        self.with_current(binding, |grant, _| {
            (grant.update.is_none() && grant.revision == expected).then(start)
        })
    }

    fn with_current<T>(
        &self,
        binding: &Binding,
        use_grant: impl FnOnce(&Grant, Revision) -> Option<T>,
    ) -> Result<Option<T>, Error> {
        if !binding.valid() || self.locally_denied() {
            return Err(Error::Unavailable);
        }
        let owner = self.owner()?;
        let snapshot = Self::read(&owner)?;
        if self.locally_denied() {
            return Err(Error::Unavailable);
        }
        Ok(snapshot
            .grants
            .iter()
            .find(|grant| grant.binding == *binding)
            .and_then(|grant| use_grant(grant, snapshot.revision?)))
    }

    pub(crate) fn approve(
        &self,
        expected: Option<Revision>,
        binding: Binding,
    ) -> Result<Snapshot, Error> {
        self.replace_grant(expected, binding, None)
    }

    fn replace_grant(
        &self,
        expected: Option<Revision>,
        binding: Binding,
        update: Option<codex_updates::CodexUpdate>,
    ) -> Result<Snapshot, Error> {
        if !binding.valid() || update.as_ref().is_some_and(|u| !u.valid_for(&binding)) {
            return Err(Error::Invalid);
        }
        self.mutate(expected, Mutation::Approve, |grants| {
            grants.retain(|grant| grant.binding.key() != binding.key());
            if grants.len() >= MAX_GRANTS {
                return Err(Error::Limit);
            }
            grants.push(Grant {
                revision: Revision::new(),
                binding,
                update,
            });
            Ok(())
        })
    }

    pub(crate) fn revoke(
        &self,
        expected: Option<Revision>,
        workspace: &WorkspaceScope,
        purpose: Purpose,
    ) -> Result<Snapshot, Error> {
        self.mutate(
            expected,
            Mutation::Revoke(workspace.clone(), purpose),
            |grants| {
                grants.retain(|grant| grant.binding.key() != (workspace, purpose));
                Ok(())
            },
        )
    }

    /// Revoke the exact record reviewed by desktop main, including stale
    /// workspace entries, without accepting a request-supplied path or binding.
    pub(crate) fn revoke_grant(
        &self,
        expected: Option<Revision>,
        grant_revision: Revision,
    ) -> Result<Snapshot, Error> {
        if !grant_revision.valid() {
            return Err(Error::Invalid);
        }
        self.mutate(expected, Mutation::RevokeGrant(grant_revision), |grants| {
            let index = grants
                .iter()
                .position(|grant| grant.revision == grant_revision)
                .ok_or(Error::Conflict)?;
            grants.remove(index);
            Ok(())
        })
    }

    /// Invalidate a globally configured purpose across all workspace entries
    /// before its preference can change. The caller must hold the applicable
    /// existing preference owner and must not publish on any error. This is
    /// not itself a preference transaction or a production IPC operation.
    pub(crate) fn revoke_purpose(
        &self,
        expected: Option<Revision>,
        purpose: Purpose,
    ) -> Result<Snapshot, Error> {
        self.mutate(expected, Mutation::RevokePurpose(purpose), |grants| {
            grants.retain(|grant| grant.binding.purpose != purpose);
            Ok(())
        })
    }

    /// Atomically invalidate both Taskmaster purposes (`TaskmasterManual` and
    /// `TaskmasterBackground`) across all workspace entries before a shared
    /// Taskmaster preference (selection, context level, or exclusions) can
    /// change, preserving unrelated `Peon` grants. The caller must hold the
    /// Taskmaster settings persistence owner and must not publish on any error.
    pub(crate) fn revoke_taskmaster(&self, expected: Option<Revision>) -> Result<Snapshot, Error> {
        self.mutate(expected, Mutation::RevokeTaskmaster, |grants| {
            grants.retain(|grant| {
                !matches!(
                    grant.binding.purpose,
                    Purpose::TaskmasterManual | Purpose::TaskmasterBackground
                )
            });
            Ok(())
        })
    }

    pub(crate) fn revoke_all(&self, expected: Option<Revision>) -> Result<Snapshot, Error> {
        self.mutate(expected, Mutation::RevokeAll, |grants| {
            grants.clear();
            Ok(())
        })
    }

    fn mutate(
        &self,
        expected: Option<Revision>,
        kind: Mutation,
        edit: impl FnOnce(&mut Vec<Grant>) -> Result<(), Error>,
    ) -> Result<Snapshot, Error> {
        let revoke = kind != Mutation::Approve;
        let _intent = revoke.then(|| DenialIntent::new(&self.denial_intents));
        let mut failure = self.failure.lock().map_err(|_| Error::Unavailable)?;
        if failure
            .as_ref()
            .is_some_and(|failed| kind != Mutation::RevokeAll && (!revoke || failed != &kind))
        {
            // A second, different denial intent cannot be forgotten merely
            // because its mutation was blocked by an unresolved first one.
            if revoke {
                *failure = Some(Mutation::RevokeAll);
                self.failed_publication.store(true, Ordering::Release);
                self.retain_capture_grants(&[]);
            }
            return Err(Error::Unavailable);
        }

        let result = (|| {
            let owner = self.owner()?;
            let mut current = Self::read(&owner)?;
            if current.revision != expected {
                return Err(Error::Conflict);
            }
            edit(&mut current.grants)?;
            let next = Document {
                version: Document::version_for(&current.grants),
                revision: Revision::new(),
                grants: current.grants,
            };
            self.retain_capture_grants(&next.grants);
            let bytes = encode(&next)?;
            let pending = Uuid::new_v4();
            self.failed_publication.store(true, Ordering::Release);
            owner
                .write(PENDING, pending.to_string().as_bytes())
                .map_err(|_| Error::Unavailable)?;
            self.finish(&owner, &bytes, pending)?;
            Ok(next.snapshot())
        })();

        match &result {
            Ok(_) => {
                *failure = None;
                self.failed_publication.store(false, Ordering::Release);
            }
            Err(
                Error::Unavailable | Error::Invalid | Error::RecoveryRequired(_) | Error::Conflict,
            ) if revoke || self.failed_publication.load(Ordering::Acquire) => {
                // Combining distinct failed intents conservatively requires
                // an explicit deny-all recovery; a global denial can never
                // be downgraded to a scoped retry.
                *failure = Some(match failure.as_ref() {
                    Some(previous) if previous != &kind => Mutation::RevokeAll,
                    _ => kind,
                });
                self.failed_publication.store(true, Ordering::Release);
            }
            _ => {}
        }
        if self.failed_publication.load(Ordering::Acquire) {
            self.retain_capture_grants(&[]);
        }
        drop(failure);
        if result.is_ok() || revoke {
            self.clear_pending_peon_reviews();
            self.clear_pending_taskmaster_reviews();
        }
        result
    }

    fn finish(&self, owner: &storage::Owner, bytes: &[u8], pending: Uuid) -> Result<(), Error> {
        owner
            .write(DOCUMENT, bytes)
            .map_err(|_| Error::Unavailable)?;
        // Clear is also a durable replacement, not a platform-dependent unlink.
        if owner.write(PENDING, b"clear").is_err() {
            // Best effort leave recovery required if the final write failed at
            // its publication boundary. Do not acknowledge the mutation.
            let _ = owner.write(PENDING, pending.to_string().as_bytes());
            return Err(Error::Unavailable);
        }
        Ok(())
    }

    /// Explicit deny-all recovery for a precisely observed interrupted write.
    pub(crate) fn recover_empty(&self, expected: Uuid) -> Result<Snapshot, Error> {
        self.reset(|owner| {
            if Self::read_marker(owner)? != Marker::Pending(expected) {
                return Err(Error::Conflict);
            }
            Ok(expected)
        })
    }

    /// Read only bounded corrupt records. No recovery token for an inaccessible
    /// or oversized file, a live valid document, or a valid pending marker.
    pub(crate) fn inspect_corruption(&self) -> Result<RecoveryToken, Error> {
        Self::corruption_token(&self.owner()?)
    }

    fn corruption_token(owner: &storage::Owner) -> Result<RecoveryToken, Error> {
        use sha2::{Digest, Sha256};
        let marker = owner
            .read(PENDING, MAX_BYTES)
            .map_err(|_| Error::Unavailable)?;
        let document = owner
            .read(DOCUMENT, MAX_BYTES)
            .map_err(|_| Error::Unavailable)?;
        if !matches!(
            Self::marker(marker.as_deref()).and_then(|m| Self::decode(m, document.as_deref())),
            Err(Error::Invalid)
        ) {
            return Err(Error::Conflict);
        }
        let mut hash = Sha256::new();
        hash.update(b"orkworks-privacy-recovery-v1");
        for value in [marker, document] {
            match value {
                None => hash.update([0]),
                Some(bytes) => {
                    hash.update([1]);
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
            }
        }
        Ok(RecoveryToken(hash.finalize().into()))
    }

    /// An explicit reset can discard only the bounded corrupt state the user
    /// actually reviewed; a stale recovery token must not erase newer grants.
    pub(crate) fn recover_corrupt(&self, expected: RecoveryToken) -> Result<Snapshot, Error> {
        self.reset(|owner| {
            if Self::corruption_token(owner)? != expected {
                return Err(Error::Conflict);
            }
            let pending = Uuid::new_v4();
            owner
                .write(PENDING, pending.to_string().as_bytes())
                .map_err(|_| Error::Unavailable)?;
            Ok(pending)
        })
    }

    fn reset(
        &self,
        verify: impl FnOnce(&storage::Owner) -> Result<Uuid, Error>,
    ) -> Result<Snapshot, Error> {
        let _intent = DenialIntent::new(&self.denial_intents);
        let mut failure = self.failure.lock().map_err(|_| Error::Unavailable)?;
        let result = (|| {
            let owner = self.owner()?;
            let pending = verify(&owner)?;
            self.retain_capture_grants(&[]);
            self.failed_publication.store(true, Ordering::Release);
            let next = Document {
                version: 1,
                revision: Revision::new(),
                grants: Vec::new(),
            };
            self.finish(&owner, &encode(&next)?, pending)?;
            Ok(next.snapshot())
        })();
        match &result {
            Ok(_) => {
                *failure = None;
                self.failed_publication.store(false, Ordering::Release);
            }
            Err(
                Error::Unavailable | Error::Invalid | Error::RecoveryRequired(_) | Error::Conflict,
            ) => {
                *failure = Some(Mutation::RevokeAll);
                self.failed_publication.store(true, Ordering::Release);
            }
            _ => {}
        }
        if self.failed_publication.load(Ordering::Acquire) {
            self.retain_capture_grants(&[]);
        }
        drop(failure);
        self.clear_pending_peon_reviews();
        self.clear_pending_taskmaster_reviews();
        result
    }

    #[cfg(test)]
    fn simulate_pending(&self, pending: Uuid) -> Result<(), Error> {
        self.owner()?
            .write(PENDING, pending.to_string().as_bytes())
            .map_err(|_| Error::Unavailable)
    }
}

fn encode(document: &Document) -> Result<Vec<u8>, Error> {
    if !document.valid() {
        return Err(Error::Invalid);
    }
    let bytes = serde_json::to_vec(document).map_err(|_| Error::Invalid)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

/// Informational only. Dispatch still captures and revalidates a grant revision.
fn preview_status(store: Option<&Store>, binding: &Binding) -> &'static str {
    let Some(store) = store.filter(|s| !s.locally_denied() && binding.valid()) else {
        return "unavailable";
    };
    let Ok(snapshot) = store.inspect() else {
        return "unavailable";
    };
    if store.locally_denied() {
        return "unavailable";
    }
    match snapshot
        .grants
        .iter()
        .find(|g| g.binding.key() == binding.key())
    {
        Some(grant) if grant.update.is_none() && grant.binding == *binding => "authorized",
        Some(_) => "changed",
        None => "missing",
    }
}
