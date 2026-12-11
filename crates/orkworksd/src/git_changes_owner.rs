//! Process-wide bounded Git inspection ownership and publication fence.
//! Native resolution and capture run outside this short lock. Owner mutations
//! invalidate matching witnesses while retaining any occupied worker slot.
use crate::{
    git_changes::{Capture, CaptureStore, ExactHead, EXTENDED_BUDGET},
    session_location::{GitLocationSource, WorktreeBinding},
};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

const LEASE: Duration = Duration::from_secs(10);
const RETENTION: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LocationAuthority {
    Agent(WorktreeBinding),
    Harness(String),
    Process { pid: u32, cwd: PathBuf },
    Launch(String),
}
impl LocationAuthority {
    pub(crate) fn source(&self) -> GitLocationSource {
        match self {
            Self::Agent(_) => GitLocationSource::Agent,
            Self::Harness(_) => GitLocationSource::Harness,
            Self::Process { .. } => GitLocationSource::Process,
            Self::Launch(_) => GitLocationSource::Launch,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SubjectWitness {
    pub(crate) session_id: String,
    pub(crate) created_at: String,
    pub(crate) root: PathBuf,
    pub(crate) authority: LocationAuthority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OperationWitness {
    pub(crate) subject: SubjectWitness,
    pub(crate) head: ExactHead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocationChange {
    Binding,
    ReportedCwd,
    Process,
    Incarnation,
}
impl LocationChange {
    fn affects(self, witness: &SubjectWitness) -> bool {
        match self {
            Self::Binding | Self::Incarnation => true,
            Self::ReportedCwd => !matches!(witness.authority, LocationAuthority::Agent(_)),
            Self::Process => matches!(
                witness.authority,
                LocationAuthority::Process { .. } | LocationAuthority::Launch(_)
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwnerError {
    Busy,
    Stale,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum OperationStatus {
    Running,
    Cancelling,
    Complete,
    Partial,
    Unavailable,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationView {
    pub(crate) operation_id: String,
    pub(crate) status: OperationStatus,
    pub(crate) elapsed_ms: u64,
    pub(crate) started_at: String,
    pub(crate) finished_at: Option<String>,
    pub(crate) snapshot_id: Option<String>,
}

pub(crate) struct Started {
    pub(crate) id: Uuid,
    pub(crate) witness: OperationWitness,
    pub(crate) admission: Instant,
    pub(crate) cancel: Arc<AtomicBool>,
}

struct Receipt {
    id: Uuid,
    scope: SubjectWitness,
    head: ExactHead,
    expires: Instant,
}

struct Extended {
    head: ExactHead,
    admission: Instant,
    started_at: String,
    lease_until: Instant,
    cancel: Arc<AtomicBool>,
}
impl Extended {
    fn view(&self, id: Uuid, now: Instant) -> OperationView {
        OperationView {
            operation_id: id.to_string(),
            status: if self.cancel.load(Ordering::Acquire) {
                OperationStatus::Cancelling
            } else {
                OperationStatus::Running
            },
            elapsed_ms: now.saturating_duration_since(self.admission).as_millis() as u64,
            started_at: self.started_at.clone(),
            finished_at: None,
            snapshot_id: None,
        }
    }
}

enum Kind {
    Normal,
    Extended(Extended),
}
struct Active {
    id: Uuid,
    generation: u64,
    session_id: String,
    scope: Option<SubjectWitness>,
    invalidated: bool,
    kind: Kind,
}
impl Active {
    fn invalidate(&mut self) {
        self.invalidated = true;
        if let Kind::Extended(extended) = &self.kind {
            extended.cancel.store(true, Ordering::Release);
        }
    }
}
struct Terminal {
    id: Uuid,
    witness: OperationWitness,
    view: OperationView,
    expires: Instant,
}

/// Exactly one active slot, one receipt, one terminal record, and the original
/// bounded immutable capture store. Invalidation never releases the slot.
#[derive(Default)]
pub(crate) struct GitChangesOwner {
    generation: u64,
    pending_root_removals: usize,
    unconfirmed_root: Option<PathBuf>,
    unconfirmed_multiple: bool,
    #[cfg(all(test, windows))]
    fixture_extended: bool,
    #[cfg(all(test, windows))]
    fixture_normal_age: Duration,
    #[cfg(all(test, windows))]
    fixture_visit: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(all(test, windows))]
    pub(crate) fixture_normal_diagnostics: Option<crate::git_changes::CaptureDiagnostics>,
    #[cfg(all(test, windows))]
    pub(crate) fixture_extended_diagnostics: Option<crate::git_changes::CaptureDiagnostics>,
    active: Option<Active>,
    receipt: Option<Receipt>,
    terminal: Option<Terminal>,
    store: CaptureStore,
    snapshots: Vec<(String, SubjectWitness)>,
}

impl GitChangesOwner {
    /// Production activation remains a separate owner gate. No environment,
    /// request, platform string or renderer setting can select this mode.
    pub(crate) fn extended_enabled(&self) -> bool {
        #[cfg(all(test, windows))]
        {
            self.fixture_extended
        }
        #[cfg(not(all(test, windows)))]
        {
            false
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn enable_extended_fixture(&mut self, ordinary_age: Duration) {
        self.fixture_extended = true;
        self.fixture_normal_age = ordinary_age;
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_fixture_visit(&mut self, visit: Box<dyn FnOnce() + Send>) {
        self.fixture_visit = Some(visit);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn take_fixture_visit(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.fixture_visit.take()
    }

    #[cfg(windows)]
    pub(crate) fn ordinary_capture_start(&self) -> Instant {
        let now = Instant::now();
        #[cfg(test)]
        if self.fixture_extended {
            return now.checked_sub(self.fixture_normal_age).unwrap_or(now);
        }
        now
    }

    fn prune(&mut self, now: Instant) {
        if self.receipt.as_ref().is_some_and(|r| now >= r.expires) {
            self.receipt = None;
        }
        if self.terminal.as_ref().is_some_and(|t| now >= t.expires) {
            self.terminal = None;
        }
        self.snapshots
            .retain(|(id, _)| self.store.contains_id_at(id, now));
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn reserve_normal(
        &mut self,
        session_id: &str,
        now: Instant,
    ) -> Result<Uuid, OwnerError> {
        self.prune(now);
        if self.unconfirmed_multiple {
            return Err(OwnerError::Unavailable);
        }
        if self.active.is_some() || self.pending_root_removals != 0 {
            return Err(OwnerError::Busy);
        }
        self.receipt = None;
        let id = Uuid::new_v4();
        self.active = Some(Active {
            id,
            generation: self.generation,
            session_id: session_id.into(),
            scope: None,
            invalidated: false,
            kind: Kind::Normal,
        });
        Ok(id)
    }

    pub(crate) fn bind_normal(
        &mut self,
        id: Uuid,
        scope: SubjectWitness,
    ) -> Result<(), OwnerError> {
        if !self.root_available(&scope.root) {
            return Err(OwnerError::Unavailable);
        }
        let active = self
            .active
            .as_mut()
            .filter(|active| {
                active.id == id
                    && !active.invalidated
                    && active.generation == self.generation
                    && matches!(active.kind, Kind::Normal)
                    && active.session_id == scope.session_id
                    && active.scope.is_none()
            })
            .ok_or(OwnerError::Stale)?;
        active.scope = Some(scope);
        Ok(())
    }

    fn take_active(&mut self, id: Uuid, longer: bool) -> Option<Active> {
        if self.active.as_ref().is_some_and(|active| {
            active.id == id && matches!(active.kind, Kind::Extended(_)) == longer
        }) {
            self.active.take()
        } else {
            None
        }
    }

    fn insert_snapshot(
        &mut self,
        scope: &SubjectWitness,
        capture: Capture,
        now: Instant,
    ) -> Option<String> {
        if capture.session_id != scope.session_id
            || Path::new(&capture.worktree) != scope.root
            || capture.git_context_source != Some(scope.authority.source())
        {
            return None;
        }
        let id = capture.snapshot_id.clone();
        if capture
            .created
            .is_none_or(|created| now.saturating_duration_since(created) >= RETENTION)
        {
            return None;
        }
        self.store.insert_at(capture, now);
        self.snapshots
            .retain(|(id, _)| self.store.contains_id_at(id, now));
        self.snapshots.push((id.clone(), scope.clone()));
        Some(id)
    }

    /// Caller has already revalidated native scope and (for an eligibility
    /// receipt) exact HEAD outside the lock. The matching admitted witness
    /// remains the publication cutoff; stale completion only releases itself.
    pub(crate) fn finish_normal(
        &mut self,
        id: Uuid,
        checked_scope: &SubjectWitness,
        capture: Option<Capture>,
        eligibility: Option<ExactHead>,
        now: Instant,
    ) -> Result<Option<Uuid>, OwnerError> {
        let active = self.take_active(id, false).ok_or(OwnerError::Stale)?;
        if active.invalidated
            || active.generation != self.generation
            || active.scope.as_ref() != Some(checked_scope)
        {
            return Err(OwnerError::Stale);
        }
        // Even an erroneous internal caller cannot grant eligibility to a
        // complete ordinary capture.
        let eligibility =
            eligibility.filter(|_| capture.as_ref().is_none_or(|capture| capture.partial));
        if let Some(capture) = capture {
            self.insert_snapshot(checked_scope, capture, now)
                .ok_or(OwnerError::Stale)?;
        }
        self.receipt = eligibility.map(|head| Receipt {
            id: Uuid::new_v4(),
            scope: checked_scope.clone(),
            head,
            expires: now + RETENTION,
        });
        Ok(self.receipt.as_ref().map(|receipt| receipt.id))
    }

    pub(crate) fn start_extended(
        &mut self,
        session_id: &str,
        receipt_id: Uuid,
        now: Instant,
    ) -> Result<Started, OwnerError> {
        self.prune(now);
        if self.unconfirmed_multiple {
            return Err(OwnerError::Unavailable);
        }
        if self.active.is_some() || self.pending_root_removals != 0 {
            return Err(OwnerError::Busy);
        }
        if !self.receipt.as_ref().is_some_and(|receipt| {
            receipt.id == receipt_id && receipt.scope.session_id == session_id
        }) {
            return Err(OwnerError::Stale);
        }
        if self
            .receipt
            .as_ref()
            .is_some_and(|r| !self.root_available(&r.scope.root))
        {
            return Err(OwnerError::Unavailable);
        }
        let receipt = self.receipt.take().expect("validated receipt");
        let id = Uuid::new_v4();
        let cancel = Arc::new(AtomicBool::new(false));
        self.terminal = None;
        self.active = Some(Active {
            id,
            generation: self.generation,
            session_id: session_id.into(),
            scope: Some(receipt.scope.clone()),
            invalidated: false,
            kind: Kind::Extended(Extended {
                head: receipt.head.clone(),
                admission: now,
                started_at: crate::workspace_runtime::iso_now(),
                lease_until: now + LEASE,
                cancel: cancel.clone(),
            }),
        });
        Ok(Started {
            id,
            witness: OperationWitness {
                subject: receipt.scope,
                head: receipt.head,
            },
            admission: now,
            cancel,
        })
    }

    pub(crate) fn operation_scope(
        &mut self,
        session_id: &str,
        id: Uuid,
        now: Instant,
    ) -> Option<OperationWitness> {
        self.prune(now);
        if let Some(active) = self.active.as_ref().filter(|active| {
            active.id == id && active.session_id == session_id && !active.invalidated
        }) {
            if let Kind::Extended(extended) = &active.kind {
                return Some(OperationWitness {
                    subject: active.scope.clone()?,
                    head: extended.head.clone(),
                });
            }
        }
        self.terminal
            .as_ref()
            .filter(|terminal| {
                terminal.id == id && terminal.witness.subject.session_id == session_id
            })
            .map(|terminal| terminal.witness.clone())
    }

    /// Promptly request cancellation for an exact known admitted owner.
    /// No terminal contents are returned here; the HTTP response still
    /// validates native scope before calling cancel/observe.
    pub(crate) fn request_cancel(&mut self, session_id: &str, id: Uuid) {
        if let Some(active) = self.active.as_mut().filter(|active| {
            active.id == id && active.session_id == session_id && !active.invalidated
        }) {
            if let Kind::Extended(extended) = &active.kind {
                extended.cancel.store(true, Ordering::Release);
            }
        }
    }

    pub(crate) fn invalidate_operation(&mut self, session_id: &str, id: Uuid) {
        if let Some(active) = self
            .active
            .as_mut()
            .filter(|active| active.id == id && active.session_id == session_id)
        {
            active.invalidate();
        }
        if self.terminal.as_ref().is_some_and(|terminal| {
            terminal.id == id && terminal.witness.subject.session_id == session_id
        }) {
            if let Some(snapshot) = self
                .terminal
                .take()
                .and_then(|terminal| terminal.view.snapshot_id)
            {
                self.snapshots.retain(|(id, _)| id != &snapshot);
                self.store.retain(|capture| capture.snapshot_id != snapshot);
            }
        }
    }

    /// Independent expiry supervisor calls this even when no client request
    /// ever arrives. It requests stop but cannot release the worker slot.
    pub(crate) fn expire_lease(&mut self, id: Uuid, now: Instant) -> bool {
        let Some(active) = self.active.as_mut().filter(|active| active.id == id) else {
            return false;
        };
        let Kind::Extended(extended) = &mut active.kind else {
            return false;
        };
        if now >= extended.lease_until {
            extended.cancel.store(true, Ordering::Release);
        }
        true
    }

    fn operation_action(
        &mut self,
        session_id: &str,
        id: Uuid,
        checked: &OperationWitness,
        now: Instant,
        cancel: bool,
    ) -> Result<OperationView, OwnerError> {
        self.prune(now);
        self.expire_lease(id, now);
        if let Some(active) = self.active.as_mut().filter(|active| {
            active.id == id && active.session_id == session_id && !active.invalidated
        }) {
            let Kind::Extended(extended) = &mut active.kind else {
                return Err(OwnerError::Stale);
            };
            if active.scope.as_ref() != Some(&checked.subject) || extended.head != checked.head {
                active.invalidate();
                return Err(OwnerError::Stale);
            }
            if cancel {
                extended.cancel.store(true, Ordering::Release);
            } else if !extended.cancel.load(Ordering::Acquire)
                && now < extended.lease_until
                && now.saturating_duration_since(extended.admission) < EXTENDED_BUDGET
            {
                extended.lease_until = now + LEASE;
            }
            return Ok(extended.view(id, now));
        }
        let terminal = self
            .terminal
            .as_ref()
            .filter(|terminal| {
                terminal.id == id
                    && terminal.witness.subject.session_id == session_id
                    && &terminal.witness == checked
            })
            .ok_or(OwnerError::Stale)?;
        if terminal
            .view
            .snapshot_id
            .as_ref()
            .is_some_and(|id| !self.store.contains_id_at(id, now))
        {
            return Err(OwnerError::Stale);
        }
        Ok(terminal.view.clone())
    }

    /// Renew only after exact current scope validation, while the same
    /// operation remains admitted with an unexpired lease and deadline.
    pub(crate) fn observe(
        &mut self,
        session_id: &str,
        id: Uuid,
        checked: &OperationWitness,
        now: Instant,
    ) -> Result<OperationView, OwnerError> {
        self.operation_action(session_id, id, checked, now, false)
    }

    pub(crate) fn cancel(
        &mut self,
        session_id: &str,
        id: Uuid,
        checked: &OperationWitness,
        now: Instant,
    ) -> Result<OperationView, OwnerError> {
        self.operation_action(session_id, id, checked, now, true)
    }

    /// Called only after worker and private scratch/native handles are gone.
    /// Content requires an exact checked native witness; a no-content terminal
    /// can retain the admitted witness for later validated observation.
    /// Time/lease/cancel and publication are resolved under the same lock.
    pub(crate) fn finish_extended(
        &mut self,
        id: Uuid,
        checked: Option<&OperationWitness>,
        capture: Option<Capture>,
        now: Instant,
    ) {
        self.expire_lease(id, now);
        let Some(active) = self.take_active(id, true) else {
            return;
        };
        if active.invalidated || active.generation != self.generation {
            return;
        }
        let Kind::Extended(extended) = active.kind else {
            unreachable!()
        };
        let witness = OperationWitness {
            subject: active
                .scope
                .expect("extended admission carries receipt scope"),
            head: extended.head.clone(),
        };
        if checked != Some(&witness) && (checked.is_some() || capture.is_some()) {
            return;
        }
        let mut view = extended.view(id, now);
        view.finished_at = Some(crate::workspace_runtime::iso_now());
        view.status = if extended.cancel.load(Ordering::Acquire) {
            OperationStatus::Cancelled
        } else if let Some(capture) = capture {
            if !capture.partial
                && now.saturating_duration_since(extended.admission) >= EXTENDED_BUDGET
            {
                OperationStatus::Unavailable
            } else {
                let status = if capture.partial {
                    OperationStatus::Partial
                } else {
                    OperationStatus::Complete
                };
                view.snapshot_id = self.insert_snapshot(&witness.subject, capture, now);
                if view.snapshot_id.is_some() {
                    status
                } else {
                    OperationStatus::Unavailable
                }
            }
        } else {
            OperationStatus::Unavailable
        };
        self.terminal = Some(Terminal {
            id,
            witness,
            view,
            expires: now + RETENTION,
        });
    }

    /// Ensure a panic/dispatch failure releases only its own admission.
    pub(crate) fn abandon(&mut self, id: Uuid, now: Instant) {
        if self.take_active(id, false).is_none() {
            self.finish_extended(id, None, None, now);
        }
    }

    pub(crate) fn snapshot_scope(
        &self,
        session_id: &str,
        id: &str,
        now: Instant,
    ) -> Option<SubjectWitness> {
        self.snapshots
            .iter()
            .find(|(snapshot, scope)| snapshot == id && scope.session_id == session_id)
            .filter(|_| self.store.contains_id_at(id, now))
            .map(|(_, scope)| scope.clone())
    }

    pub(crate) fn snapshot(
        &self,
        checked_scope: &SubjectWitness,
        id: &str,
        now: Instant,
    ) -> Result<&Capture, OwnerError> {
        if self
            .snapshot_scope(&checked_scope.session_id, id, now)
            .as_ref()
            != Some(checked_scope)
        {
            return Err(OwnerError::Stale);
        }
        self.store
            .find_at(&checked_scope.session_id, &checked_scope.root, id, now)
            .map_err(|_| OwnerError::Stale)
    }

    fn invalidate_matching(&mut self, matches: impl Fn(&str, Option<&SubjectWitness>) -> bool) {
        if let Some(active) = self
            .active
            .as_mut()
            .filter(|active| matches(&active.session_id, active.scope.as_ref()))
        {
            active.invalidate();
        }
        if self
            .receipt
            .as_ref()
            .is_some_and(|receipt| matches(&receipt.scope.session_id, Some(&receipt.scope)))
        {
            self.receipt = None;
        }
        if self.terminal.as_ref().is_some_and(|terminal| {
            matches(
                &terminal.witness.subject.session_id,
                Some(&terminal.witness.subject),
            )
        }) {
            self.terminal = None;
        }
        self.snapshots
            .retain(|(_, scope)| !matches(&scope.session_id, Some(scope)));
        self.store.retain(|capture| {
            self.snapshots
                .iter()
                .any(|(id, _)| id == &capture.snapshot_id)
        });
    }

    pub(crate) fn invalidate_session(&mut self, session_id: &str, change: LocationChange) {
        // Before native resolution the normal admission has no selected tier;
        // a concurrent known location change for that session is conservatively
        // stale rather than guessing which input would have won.
        self.invalidate_matching(|id, scope| {
            id == session_id && scope.is_none_or(|scope| change.affects(scope))
        });
    }

    fn root_available(&self, root: &Path) -> bool {
        !self.unconfirmed_multiple
            && self
                .unconfirmed_root
                .as_ref()
                .is_none_or(|blocked| !same_root(blocked, root))
    }

    fn unconfirmed_cleanup(&mut self, root: &Path) {
        self.invalidate_root(root);
        match &self.unconfirmed_root {
            Some(blocked) if !same_root(blocked, root) => {
                // Bounded fail-closed fallback for multiple unresolved roots.
                self.unconfirmed_multiple = true;
                self.invalidate_matching(|_, _| true);
            }
            None => self.unconfirmed_root = Some(root.to_owned()),
            _ => {}
        }
    }

    pub(crate) fn invalidate_root(&mut self, root: &Path) {
        self.invalidate_matching(|_, scope| scope.is_none_or(|scope| same_root(&scope.root, root)));
    }

    fn invalidate_registered_inputs(&mut self, info: &crate::session_types::SessionInfo) {
        self.invalidate_matching(|id, witness| {
            id == info.id
                && witness.is_none_or(|witness| {
                    if witness.created_at != info.created_at {
                        return true;
                    }
                    match &witness.authority {
                        LocationAuthority::Agent(binding) => {
                            info.worktree_binding.as_ref() != Some(binding)
                        }
                        LocationAuthority::Launch(cwd) => {
                            info.worktree_binding.is_some() || cwd != &info.cwd
                        }
                        _ => info.worktree_binding.is_some(),
                    }
                })
        });
    }

    pub(crate) fn invalidate_workspace(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.invalidate_matching(|_, _| true);
    }
}

fn same_root(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    // Managed records and resolver roots can differ by the Windows verbatim
    // prefix. Conservative case matching only affects invalidation, never access.
    #[cfg(windows)]
    if let (Some(left), Some(right)) = (left.to_str(), right.to_str()) {
        return crate::session_location::normalize_windows_path(left)
            .eq_ignore_ascii_case(&crate::session_location::normalize_windows_path(right));
    }
    false
}

pub(crate) type SharedOwner = Arc<std::sync::Mutex<GitChangesOwner>>;

/// Guard held through actual off-lock managed-worktree mutation and the
/// organization outcome. While any such transition is pending, no new
/// inspection admission is safe before its subject has been resolved.
pub(crate) struct ManagedRemovalGuard {
    owner: SharedOwner,
    root: PathBuf,
    unconfirmed: AtomicBool,
}
impl crate::probe_process::ProbeCustody for ManagedRemovalGuard {
    fn cleanup_unconfirmed(&self) {
        self.unconfirmed.store(true, Ordering::Release);
    }
}
impl Drop for ManagedRemovalGuard {
    fn drop(&mut self) {
        let mut owner = self.owner.lock().unwrap();
        if self.unconfirmed.load(Ordering::Acquire) {
            owner.unconfirmed_cleanup(&self.root);
        }
        owner.pending_root_removals -= 1;
    }
}

impl crate::AppState {
    pub(crate) fn git_changes_owner(&self) -> SharedOwner {
        self.git_context_cache.lock().unwrap().changes_owner.clone()
    }

    pub(crate) fn invalidate_git_location(&self, id: &str, change: LocationChange) {
        self.git_changes_owner()
            .lock()
            .unwrap()
            .invalidate_session(id, change);
    }

    pub(crate) fn invalidate_git_registered_inputs(
        &self,
        info: &crate::session_types::SessionInfo,
    ) {
        self.git_changes_owner()
            .lock()
            .unwrap()
            .invalidate_registered_inputs(info);
    }

    pub(crate) fn set_git_reported_cwd(&self, id: &str, cwd: String) -> bool {
        let owner = self.git_changes_owner();
        let mut reported = self.peon.reported_cwd.write().unwrap();
        if reported.get(id) == Some(&cwd) {
            return false;
        }
        let mut owner = owner.lock().unwrap();
        owner.invalidate_session(id, LocationChange::ReportedCwd);
        reported.insert(id.to_owned(), cwd);
        true
    }

    pub(crate) fn set_git_location_pid(&self, id: &str, pid: u32) {
        let owner = self.git_changes_owner();
        let mut pids = self.session_pids.lock().unwrap();
        if pids.get(id) != Some(&pid) {
            let mut owner = owner.lock().unwrap();
            owner.invalidate_session(id, LocationChange::Process);
            pids.insert(id.to_owned(), pid);
        }
    }

    pub(crate) fn clear_git_location_tracking(&self, id: &str) {
        let owner = self.git_changes_owner();
        {
            let mut reported = self.peon.reported_cwd.write().unwrap();
            if reported.contains_key(id) {
                let mut owner = owner.lock().unwrap();
                owner.invalidate_session(id, LocationChange::ReportedCwd);
                reported.remove(id);
            }
        }
        let mut pids = self.session_pids.lock().unwrap();
        if pids.contains_key(id) {
            let mut owner = owner.lock().unwrap();
            owner.invalidate_session(id, LocationChange::Process);
            pids.remove(id);
        }
    }

    pub(crate) fn begin_git_worktree_removal(&self, root: &Path) -> Arc<ManagedRemovalGuard> {
        let owner = self.git_changes_owner();
        {
            let mut owner = owner.lock().unwrap();
            owner.pending_root_removals += 1;
            owner.invalidate_root(root);
        }
        Arc::new(ManagedRemovalGuard {
            owner,
            root: root.to_owned(),
            unconfirmed: AtomicBool::new(false),
        })
    }

    /// Source-owner ordering: workspace, sessions, then the short operation
    /// fence. No source or metadata I/O may run inside this closure.
    pub(crate) fn with_git_changes_fence<T>(
        &self,
        owner: &SharedOwner,
        action: impl FnOnce(&mut GitChangesOwner) -> T,
    ) -> T {
        let _workspace = self.workspace.lock().unwrap();
        let _sessions = self.sessions.lock().unwrap();
        action(&mut owner.lock().unwrap())
    }
}

pub(crate) struct WorkerPermit {
    pub(crate) owner: SharedOwner,
    pub(crate) id: Uuid,
}
impl Drop for WorkerPermit {
    fn drop(&mut self) {
        self.owner.lock().unwrap().abandon(self.id, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git_changes::{Capture, Comparison, ExactHead},
        session_location::WorktreeBinding,
    };
    use std::{
        path::PathBuf,
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };

    fn scope(session: &str) -> SubjectWitness {
        SubjectWitness {
            session_id: session.into(),
            created_at: "incarnation".into(),
            root: PathBuf::from("fixture"),
            authority: LocationAuthority::Agent(WorktreeBinding {
                root: "fixture".into(),
                common_dir: "fixture/.git".into(),
            }),
        }
    }

    fn operation(scope: &SubjectWitness) -> OperationWitness {
        OperationWitness {
            subject: scope.clone(),
            head: head(),
        }
    }

    fn head() -> ExactHead {
        ExactHead {
            symbolic: Some("refs/heads/main".into()),
            oid: None,
        }
    }

    fn capture(scope: &SubjectWitness, now: Instant) -> Capture {
        Capture {
            snapshot_id: uuid::Uuid::new_v4().to_string(),
            session_id: scope.session_id.clone(),
            git_context_source: Some(scope.authority.source()),
            worktree: scope.root.display().to_string(),
            branch: "main".into(),
            comparison: Comparison::Uncommitted,
            base_ref: None,
            base_oid: None,
            baseline_oid: None,
            head_oid: None,
            commit_oid: None,
            commit_kind: None,
            commit_subject: None,
            commit_parent_count: None,
            commits: vec![],
            commits_limited: false,
            captured_at: "now".into(),
            partial: false,
            notice: None,
            files: vec![],
            patches: Default::default(),
            created: Some(now),
            diagnostics: Default::default(),
        }
    }

    fn eligible(owner: &mut GitChangesOwner, scope: &SubjectWitness, now: Instant) -> uuid::Uuid {
        let normal = owner.reserve_normal(&scope.session_id, now).unwrap();
        owner.bind_normal(normal, scope.clone()).unwrap();
        owner
            .finish_normal(normal, scope, None, Some(head()), now)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn cache_clear_keeps_the_same_occupied_owner() {
        let now = Instant::now();
        let mut cache = crate::session_projection::GitContextCache::default();
        let original = cache.changes_owner.clone();
        let token = original.lock().unwrap().reserve_normal("s", now).unwrap();
        original
            .lock()
            .unwrap()
            .bind_normal(token, scope("s"))
            .unwrap();
        cache.clear();
        let current = cache.changes_owner.clone();
        assert!(Arc::ptr_eq(&original, &current));
        assert_eq!(
            current.lock().unwrap().reserve_normal("other", now),
            Err(OwnerError::Busy)
        );
        original.lock().unwrap().abandon(token, now);
        assert!(current.lock().unwrap().reserve_normal("other", now).is_ok());
    }

    #[test]
    fn stable_slot_survives_workspace_invalidation_until_worker_returns() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let normal = owner.reserve_normal("s", now).unwrap();
        owner.bind_normal(normal, scope("s")).unwrap();
        owner.invalidate_workspace();
        assert_eq!(owner.reserve_normal("other", now), Err(OwnerError::Busy));
        assert_eq!(
            owner.finish_normal(normal, &scope("s"), None, Some(head()), now),
            Err(OwnerError::Stale)
        );
        assert!(owner.reserve_normal("other", now).is_ok());
    }

    #[test]
    fn receipt_is_exact_one_use_and_replaced_or_expired() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let first = eligible(&mut owner, &subject, now);
        let replacement = eligible(&mut owner, &subject, now);
        assert_ne!(first, replacement);
        assert!(matches!(
            owner.start_extended("s", first, now),
            Err(OwnerError::Stale)
        ));
        assert!(matches!(
            owner.start_extended("other", replacement, now),
            Err(OwnerError::Stale)
        ));
        let started = owner.start_extended("s", replacement, now).unwrap();
        assert_eq!(owner.reserve_normal("s", now), Err(OwnerError::Busy));
        assert!(owner.start_extended("s", replacement, now).is_err());
        owner.finish_extended(started.id, Some(&operation(&subject)), None, now);
        assert!(matches!(
            owner.start_extended("s", replacement, now),
            Err(OwnerError::Stale)
        ));
        let expired = eligible(&mut owner, &subject, now);
        assert!(matches!(
            owner.start_extended("s", expired, now + Duration::from_secs(300)),
            Err(OwnerError::Stale)
        ));
    }

    #[test]
    fn lost_start_expires_without_observation_and_late_poll_cannot_revive() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        owner.expire_lease(started.id, now + Duration::from_secs(10));
        assert!(started.cancel.load(Ordering::Acquire));
        let view = owner
            .observe(
                "s",
                started.id,
                &operation(&subject),
                now + Duration::from_secs(11),
            )
            .unwrap();
        assert_eq!(view.status, OperationStatus::Cancelling);
        assert_eq!(owner.reserve_normal("other", now), Err(OwnerError::Busy));
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now + Duration::from_secs(11),
        );
        let view = owner
            .observe(
                "s",
                started.id,
                &operation(&subject),
                now + Duration::from_secs(11),
            )
            .unwrap();
        assert_eq!(view.status, OperationStatus::Cancelled);
        assert!(view.snapshot_id.is_none());
    }

    #[test]
    fn publication_and_cancellation_have_one_winner_and_deadline_keeps_complete_out() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        let snapshot = capture(&subject, now);
        let snapshot_id = snapshot.snapshot_id.clone();
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(snapshot),
            now + Duration::from_secs(1),
        );
        assert_eq!(
            owner
                .cancel(
                    "s",
                    started.id,
                    &operation(&subject),
                    now + Duration::from_secs(2)
                )
                .unwrap()
                .status,
            OperationStatus::Complete
        );
        assert!(owner.snapshot_scope("s", &snapshot_id, now).is_some());

        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        owner
            .cancel("s", started.id, &operation(&subject), now)
            .unwrap();
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now,
        );
        let view = owner
            .observe("s", started.id, &operation(&subject), now)
            .unwrap();
        assert_eq!(view.status, OperationStatus::Cancelled);
        assert!(view.snapshot_id.is_none());

        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        for seconds in (1..60).step_by(5) {
            owner
                .observe(
                    "s",
                    started.id,
                    &operation(&subject),
                    now + Duration::from_secs(seconds),
                )
                .unwrap();
        }
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now + Duration::from_secs(60),
        );
        let view = owner
            .observe(
                "s",
                started.id,
                &operation(&subject),
                now + Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(view.status, OperationStatus::Unavailable);
        assert!(view.snapshot_id.is_none());
    }

    #[test]
    fn known_scope_change_invalidates_receipts_active_and_retained_snapshots_not_unrelated_input() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let normal = owner.reserve_normal("s", now).unwrap();
        owner.bind_normal(normal, subject.clone()).unwrap();
        let mut snapshot = capture(&subject, now);
        snapshot.partial = true;
        let snapshot_id = snapshot.snapshot_id.clone();
        let receipt = owner
            .finish_normal(normal, &subject, Some(snapshot), Some(head()), now)
            .unwrap()
            .unwrap();
        owner.invalidate_session("s", LocationChange::ReportedCwd);
        assert!(owner.snapshot_scope("s", &snapshot_id, now).is_some());
        let started = owner.start_extended("s", receipt, now).unwrap();
        owner.invalidate_session("s", LocationChange::Binding);
        owner.invalidate_session("s", LocationChange::Binding); // known A-to-B-to-A
        assert!(started.cancel.load(Ordering::Acquire));
        assert!(owner.snapshot_scope("s", &snapshot_id, now).is_none());
        assert_eq!(owner.reserve_normal("s", now), Err(OwnerError::Busy));
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now,
        );
        assert!(owner
            .observe("s", started.id, &operation(&subject), now)
            .is_err());
        assert!(eligible(&mut owner, &subject, now) != receipt);
    }
    #[test]
    fn extended_workspace_clear_and_stale_abandon_cannot_release_replacement() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        owner.invalidate_workspace();
        assert!(started.cancel.load(Ordering::Acquire));
        assert_eq!(owner.reserve_normal("other", now), Err(OwnerError::Busy));
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now,
        );
        assert!(owner.operation_scope("s", started.id, now).is_none());
        let replacement = owner.reserve_normal("other", now).unwrap();
        owner.abandon(started.id, now);
        assert_eq!(owner.reserve_normal("s", now), Err(OwnerError::Busy));
        owner.abandon(replacement, now);
        assert!(owner.reserve_normal("s", now).is_ok());
    }

    #[test]
    fn exact_operation_head_and_snapshot_eviction_expiry_are_fenced() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        let mut other = operation(&subject);
        other.head.symbolic = Some("refs/heads/other".into());
        assert!(owner.cancel("s", started.id, &other, now).is_err());
        assert!(owner.operation_scope("s", started.id, now).is_none());
        assert!(started.cancel.load(Ordering::Acquire));
        owner.finish_extended(
            started.id,
            Some(&operation(&subject)),
            Some(capture(&subject, now)),
            now,
        );

        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        let snapshot = capture(&subject, now);
        let snapshot_id = snapshot.snapshot_id.clone();
        owner.finish_extended(started.id, Some(&operation(&subject)), Some(snapshot), now);
        for _ in 0..2 {
            let normal = owner.reserve_normal("s", now).unwrap();
            owner.bind_normal(normal, subject.clone()).unwrap();
            assert_eq!(
                owner.finish_normal(normal, &subject, Some(capture(&subject, now)), None, now),
                Ok(None)
            );
        }
        assert!(owner.snapshot_scope("s", &snapshot_id, now).is_none());
        assert!(owner
            .observe("s", started.id, &operation(&subject), now)
            .is_err());
        let receipt = eligible(&mut owner, &subject, now);
        let started = owner.start_extended("s", receipt, now).unwrap();
        owner.finish_extended(started.id, Some(&operation(&subject)), None, now);
        assert_eq!(
            owner
                .observe("s", started.id, &operation(&subject), now)
                .unwrap()
                .status,
            OperationStatus::Unavailable
        );
        assert!(owner
            .operation_scope("s", started.id, now + Duration::from_secs(300))
            .is_none());
    }

    #[test]
    fn complete_ordinary_capture_cannot_issue_timeout_receipt() {
        let now = Instant::now();
        let mut owner = GitChangesOwner::default();
        let subject = scope("s");
        let normal = owner.reserve_normal("s", now).unwrap();
        owner.bind_normal(normal, subject.clone()).unwrap();
        assert_eq!(
            owner.finish_normal(
                normal,
                &subject,
                Some(capture(&subject, now)),
                Some(head()),
                now
            ),
            Ok(None)
        );
    }
    #[test]
    fn actual_location_input_updates_fence_known_scope_changes() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let now = Instant::now();
        let owner = state.git_changes_owner();
        let mut subject = scope("s");
        subject.authority = LocationAuthority::Harness("A".into());
        assert!(state.set_git_reported_cwd("s", "A".into()));
        let receipt = eligible(&mut owner.lock().unwrap(), &subject, now);
        assert!(!state.set_git_reported_cwd("s", "A".into()));
        state.set_git_location_pid("s", 1234); // irrelevant while Harness wins
        let started = owner
            .lock()
            .unwrap()
            .start_extended("s", receipt, now)
            .unwrap();
        assert!(!started.cancel.load(Ordering::Acquire));
        state.set_git_reported_cwd("s", "B".into());
        state.set_git_reported_cwd("s", "A".into());
        assert!(started.cancel.load(Ordering::Acquire));
        owner
            .lock()
            .unwrap()
            .finish_extended(started.id, Some(&operation(&subject)), None, now);
        assert!(owner
            .lock()
            .unwrap()
            .operation_scope("s", started.id, now)
            .is_none());
    }

    #[test]
    fn off_lock_managed_removal_keeps_new_admissions_busy_and_invalidates_existing_scope() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let owner = state.git_changes_owner();
        let now = Instant::now();
        let subject = scope("s");
        let receipt = eligible(&mut owner.lock().unwrap(), &subject, now);
        let started = owner
            .lock()
            .unwrap()
            .start_extended("s", receipt, now)
            .unwrap();
        let transition = state.begin_git_worktree_removal(&subject.root);
        assert!(started.cancel.load(Ordering::Acquire));
        owner.lock().unwrap().abandon(started.id, now);
        assert_eq!(
            owner.lock().unwrap().reserve_normal("other", now),
            Err(OwnerError::Busy)
        );
        drop(transition);
        assert!(owner.lock().unwrap().reserve_normal("other", now).is_ok());
    }
    #[test]
    fn detached_cleanup_custody_blocks_until_last_hold_and_unconfirmed_root_stays_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let owner = state.git_changes_owner();
        let now = Instant::now();
        let subject = scope("s");
        let caller = state.begin_git_worktree_removal(&subject.root);
        let native = caller.clone();
        drop(caller);
        assert_eq!(
            owner.lock().unwrap().reserve_normal("s", now),
            Err(OwnerError::Busy)
        );
        crate::probe_process::ProbeCustody::cleanup_unconfirmed(native.as_ref());
        drop(native);
        let admitted = owner.lock().unwrap().reserve_normal("s", now).unwrap();
        assert_eq!(
            owner.lock().unwrap().bind_normal(admitted, subject),
            Err(OwnerError::Unavailable)
        );
        owner.lock().unwrap().abandon(admitted, now);
        let mut unrelated = scope("other");
        unrelated.root = PathBuf::from("elsewhere");
        let admitted = owner.lock().unwrap().reserve_normal("other", now).unwrap();
        owner
            .lock()
            .unwrap()
            .bind_normal(admitted, unrelated)
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn managed_root_invalidation_matches_canonical_and_ordinary_windows_spellings() {
        assert!(same_root(
            Path::new(r"\\?\C:\fixture\Root"),
            Path::new(r"c:\fixture\root")
        ));
        assert!(!same_root(
            Path::new(r"\\?\C:\fixture\Root"),
            Path::new(r"C:\fixture\Root2")
        ));
    }

    #[test]
    fn multiple_unconfirmed_cleanup_roots_fail_closed_without_unbounded_records() {
        let mut owner = GitChangesOwner::default();
        owner.unconfirmed_cleanup(Path::new("first"));
        owner.unconfirmed_cleanup(Path::new("second"));
        assert_eq!(
            owner.reserve_normal("other", Instant::now()),
            Err(OwnerError::Unavailable)
        );
        assert!(owner.unconfirmed_multiple);
        assert_eq!(owner.unconfirmed_root.as_deref(), Some(Path::new("first")));
    }
}
