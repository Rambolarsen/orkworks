//! Observation-specific weak shared admission. No filesystem work under registry/state locks.
use super::*;
use std::io;
type SqlResult<T> = std::result::Result<T, crate::session_store::StoreError>;
#[derive(Default)]
struct State {
    legacy: usize,
    sql: bool,
    busy: bool,
    /// Deletions allowed to remove a session's evidence from a SQL workspace.
    removals: u64,
    /// Writes allowed to add evidence to a SQL workspace.
    saves: u64,
    /// Sessions' accepted observations when last read, if that worked, and at which
    /// change.
    counts: HashMap<String, (u64, Option<usize>)>,
    domain: Option<DomainState>,
}
struct DomainState {
    identity: Arc<()>,
    retired: bool,
}
pub(super) struct Owner {
    state: Mutex<State>,
}
pub(super) struct Legacy {
    owner: Arc<Owner>,
}
pub(crate) struct SqlOwner {
    _owner: Arc<Owner>,
    _registration: Option<Registration>,
}
/// Original admitted file ownership; read-only opening never constructs this type.
pub(crate) struct SqlWriter {
    candidate: SqlCandidate,
    admission: crate::session_application::sql_writes::ObservationWriteAdmission,
    deadline: std::time::Instant,
    used: bool,
}
impl SqlWriter {
    /// Blocking-only, outside application guards. Actual effects retain the owner.
    pub(crate) fn persist(
        self,
        request: sql_origin::ScanRequest,
        origin: ObservationOrigin,
        key: &str,
        candidate: ObservationCandidate,
    ) -> std::result::Result<RecordOutcome, sql_origin::WriteError> {
        if self.used {
            return Err(crate::session_store::StoreError::Conflict.into());
        }
        sql_origin::persist(
            &self.candidate.directory,
            self.admission,
            request.limit_deadline(self.deadline),
            origin,
            key,
            candidate,
        )
    }
    pub(crate) fn persist_batch(
        &mut self,
        request: sql_origin::ScanRequest,
        generation: u64,
        candidates: Vec<(usize, ObservationCandidate)>,
    ) -> std::result::Result<
        Vec<(
            usize,
            std::result::Result<RecordOutcome, sql_origin::WriteError>,
        )>,
        sql_origin::WriteError,
    > {
        if self.used {
            return Err(crate::session_store::StoreError::Conflict.into());
        }
        // Retain physical exclusivity through settlement, without retaining a
        // reusable permission for another inventory/batch under this claim.
        self.used = true;
        sql_origin::persist_batch(
            &self.candidate.directory,
            &self.admission,
            request.limit_deadline(self.deadline),
            generation,
            candidates,
        )
    }
    /// Evidence whose producer chose its own keys. As with a batch, one admission
    /// gives one write.
    pub(crate) fn persist_reported(
        &mut self,
        request: sql_origin::ScanRequest,
        evidence: Vec<(ObservationOrigin, String, ObservationCandidate)>,
    ) -> std::result::Result<
        Vec<std::result::Result<RecordOutcome, sql_origin::WriteError>>,
        sql_origin::WriteError,
    > {
        if self.used {
            return Err(crate::session_store::StoreError::Conflict.into());
        }
        self.used = true;
        sql_origin::persist_reported(
            &self.candidate.directory,
            &self.admission,
            request.limit_deadline(self.deadline),
            evidence,
        )
    }
    /// Removes repeated Peon hits from the admitted session's evidence, except those
    /// in `protected_ids`. Returns the removed IDs. One admission gives one trim.
    pub(crate) fn trim(
        self,
        request: sql_origin::ScanRequest,
        protected_ids: &HashSet<String>,
        now: DateTime<Utc>,
    ) -> SqlResult<Vec<String>> {
        if self.used {
            return Err(crate::session_store::StoreError::Conflict);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            sql_origin::trim::trim(
                &self.candidate.directory,
                self.admission.source(),
                request.limit_deadline(self.deadline),
                protected_ids,
                now,
            )
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (request, protected_ids, now);
            Err(crate::session_store::StoreError::Unsupported)
        }
    }
}
/// Admitted original Workflow deletion; no read/write or second-removal upgrade.
pub(crate) struct SqlCleanup {
    _candidate: SqlCandidate,
    store: WorkflowObservationStore,
    admission: crate::session_application::sql_writes::WorkflowCleanupAdmission,
    used: bool,
}
impl SqlCleanup {
    pub(crate) fn remove(&mut self) -> io::Result<()> {
        if self.used {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "cleanup grant already used",
            ));
        }
        self.used = true;
        self.store
            .delete_admitted(self.admission.identity().session_id())
    }
}
pub(crate) struct SqlCandidate {
    owner: Arc<Owner>,
    registration: Option<Registration>,
    directory: fs::File,
    admitted: bool,
}
impl Owner {
    pub(super) fn legacy(self: &Arc<Self>) -> io::Result<Legacy> {
        self.admit_legacy(None)
    }

    fn admit_legacy(self: &Arc<Self>, identity: Option<&Arc<()>>) -> io::Result<Legacy> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("observation admission unavailable"))?;
        if state.sql {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SQL observation authority required",
            ));
        }
        if state.busy {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "observation opening is active",
            ));
        }
        match (&state.domain, identity) {
            (None, None) => {}
            (Some(domain), Some(identity))
                if !domain.retired && Arc::ptr_eq(&domain.identity, identity) => {}
            _ => return Err(domain_conflict()),
        }
        state.legacy = state
            .legacy
            .checked_add(1)
            .ok_or_else(|| io::Error::other("observation admission exhausted"))?;
        Ok(Legacy {
            owner: self.clone(),
        })
    }
    fn sql(self: &Arc<Self>, directory: fs::File) -> SqlResult<SqlCandidate> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| crate::session_store::StoreError::Unavailable)?;
        if state.legacy != 0 || state.busy || state.domain.is_some() {
            return Err(crate::session_store::StoreError::Busy);
        }
        state.busy = true;
        Ok(SqlCandidate {
            owner: self.clone(),
            registration: None,
            directory,
            admitted: false,
        })
    }
}
// A reservation is not proof of physical ownership. The checked physical
// registry and application store binding must be implemented before this
// private source-only seam gets any production caller.
#[derive(Clone)]
#[allow(dead_code)]
struct Domain {
    owner: Arc<Owner>,
    identity: Arc<()>,
}

fn domain_conflict() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "observation domain changed",
    )
}

fn domain_busy() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "observation operations are active",
    )
}

impl Owner {
    #[allow(dead_code)]
    fn begin_domain(self: &Arc<Self>) -> io::Result<Domain> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("observation admission unavailable"))?;
        if state.sql || state.domain.is_some() {
            return Err(domain_conflict());
        }
        if state.legacy != 0 || state.busy {
            return Err(domain_busy());
        }
        Ok(Domain::reserve(self, &mut state))
    }
}

#[allow(dead_code)]
impl Domain {
    fn reserve(owner: &Arc<Owner>, state: &mut State) -> Self {
        let identity = Arc::new(());
        state.domain = Some(DomainState {
            identity: identity.clone(),
            retired: false,
        });
        Self {
            owner: owner.clone(),
            identity,
        }
    }

    fn legacy(&self) -> io::Result<Legacy> {
        self.owner.admit_legacy(Some(&self.identity))
    }

    /// Only idle authority can retire. A busy return leaves its state intact;
    /// callers must not wait for a filesystem effect under application guards.
    fn try_retire(&self) -> io::Result<()> {
        let mut state = self
            .owner
            .state
            .lock()
            .map_err(|_| io::Error::other("observation admission unavailable"))?;
        if state.legacy != 0 || state.busy {
            return Err(domain_busy());
        }
        let domain = state.domain.as_mut().ok_or_else(domain_conflict)?;
        if domain.retired || !Arc::ptr_eq(&domain.identity, &self.identity) {
            return Err(domain_conflict());
        }
        domain.retired = true;
        Ok(())
    }

    /// Keep the owner reserved across the retirement/rebuild interval; no
    /// unbound legacy or SQL admission can slip in. The eventual checked
    /// registry must prove the replacement's identity before calling this.
    fn replace(&self) -> io::Result<Self> {
        let mut state = self
            .owner
            .state
            .lock()
            .map_err(|_| io::Error::other("observation admission unavailable"))?;
        if state.legacy != 0 || state.busy {
            return Err(domain_busy());
        }
        let domain = state.domain.as_ref().ok_or_else(domain_conflict)?;
        if state.sql || !domain.retired || !Arc::ptr_eq(&domain.identity, &self.identity) {
            return Err(domain_conflict());
        }
        Ok(Self::reserve(&self.owner, &mut state))
    }
}

impl Drop for Legacy {
    fn drop(&mut self) {
        self.owner.state.lock().unwrap().legacy -= 1;
    }
}
impl Drop for SqlCandidate {
    fn drop(&mut self) {
        self.owner.state.lock().unwrap().busy = false;
    }
}
impl SqlCandidate {
    pub(crate) fn revalidate(
        &self,
        root: &Path,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> SqlResult<()> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            use std::os::unix::fs::MetadataExt;
            let current = deletion::Anchor::open(root)?.checked_directory(lease)?;
            let before = self.directory.metadata()?;
            let after = current.metadata()?;
            if before.dev() != after.dev() || before.ino() != after.ino() {
                return Err(crate::session_store::StoreError::Conflict);
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (root, lease);
            Err(crate::session_store::StoreError::Unsupported)
        }
    }

    /// The SQL workspace's observation owner. It holds no legacy view: records
    /// are read through SQL scopes, and every legacy operation stays refused.
    #[cfg(any(test, feature = "sqlite-activation"))]
    pub(crate) fn into_store(self, root: &Path) -> SqlResult<WorkflowObservationStore> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            use crate::session_store::StoreError;
            if !self.admitted {
                return Err(StoreError::Conflict);
            }
            let registration = self.registration.clone().ok_or(StoreError::Conflict)?;
            let anchor = deletion::Anchor::open(&root_key(root)?)?;
            registration.check_identity(anchor.physical_identity()?)?;
            Ok(WorkflowObservationStore::for_sql(
                self.owner.clone(),
                registration,
                root,
                anchor,
            ))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = root;
            Err(crate::session_store::StoreError::Unsupported)
        }
    }

    pub(crate) fn settle(self) -> SqlResult<SqlOwner> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        Ok(SqlOwner {
            _owner: self.owner.clone(),
            _registration: self.registration.clone(),
        })
    }
    /// Only a checked application opener can turn this read-only binding into admission.
    pub(crate) fn bind(
        root: &Path,
        lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> SqlResult<Self> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let canonical = root_key(root)?;
            let registration = for_root(&canonical)?;
            let anchor = deletion::Anchor::open(&canonical)?;
            registration.check_identity(anchor.physical_identity()?)?;
            let directory = anchor.checked_directory(lease)?;
            let registration = registration.checked()?;
            let mut candidate = registration.owner.sql(directory)?;
            candidate.registration = Some(registration);
            Ok(candidate)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (root, lease);
            Err(crate::session_store::StoreError::Unsupported)
        }
    }

    /// Only a short checked application callback can supply this sealed token.
    pub(crate) fn admit(
        &mut self,
        _admission: crate::session_application::sql_writes::ObservationOpenAdmission,
        claim: &FileClaim,
    ) -> SqlResult<()> {
        self.admit_file(claim)
    }
    fn admit_file(&mut self, claim: &FileClaim) -> SqlResult<()> {
        if self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        claim.admit()?;
        self.owner
            .state
            .lock()
            .map_err(|_| crate::session_store::StoreError::Unavailable)?
            .sql = true;
        self.admitted = true;
        Ok(())
    }
    /// Memory-only admission in the short checked application callback. The
    /// returned grant leaves that callback before any filesystem work starts.
    pub(crate) fn admit_write(
        mut self,
        admission: crate::session_application::sql_writes::ObservationWriteAdmission,
        claim: &FileClaim,
    ) -> SqlResult<SqlWriter> {
        if !admission
            .revocation()
            .valid_for(&self.owner, admission.source())
        {
            return Err(crate::session_store::StoreError::Conflict);
        }
        self.admit_file(claim)?;
        let state = self.owner.state.lock();
        let mut state = state.map_err(|_| crate::session_store::StoreError::Unavailable)?;
        state.saves += 1;
        drop(state);
        Ok(SqlWriter {
            candidate: self,
            admission,
            deadline: claim.deadline,
            used: false,
        })
    }
    /// The sealed token proves the caller has already won its deletion claim.
    /// This callback is memory-only; removal happens after application guards drop.
    pub(crate) fn admit_cleanup(
        mut self,
        admission: crate::session_application::sql_writes::WorkflowCleanupAdmission,
        store: WorkflowObservationStore,
    ) -> SqlResult<SqlCleanup> {
        if self.admitted || !Arc::ptr_eq(&self.owner, &store.owner) {
            return Err(crate::session_store::StoreError::Conflict);
        }
        let mut state = self
            .owner
            .state
            .lock()
            .map_err(|_| crate::session_store::StoreError::Unavailable)?;
        state.sql = true;
        state.removals += 1;
        drop(state);
        self.admitted = true;
        Ok(SqlCleanup {
            _candidate: self,
            store,
            admission,
            used: false,
        })
    }
    pub(crate) fn read_scope(
        &self,
        request: sql_origin::ScanRequest,
        epoch: &str,
        workspace_hash: &str,
    ) -> SqlResult<sql_origin::Snapshot> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        request.read_at(&self.directory, epoch, workspace_hash)
    }
    pub(crate) fn read(
        &self,
        request: sql_origin::ScanRequest,
        source: &crate::session_store::ObservationSource,
    ) -> SqlResult<sql_origin::Snapshot> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        request.read_at(
            &self.directory,
            source.database_epoch(),
            source.workspace_sha256(),
        )
    }
    /// The newest accepted observations of the workspace, oldest first.
    pub(crate) fn read_workspace(
        &self,
        request: sql_origin::ScanRequest,
        epoch: &str,
        workspace_hash: &str,
    ) -> SqlResult<Vec<WorkflowObservation>> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        request.read_workspace_at(&self.directory, epoch, workspace_hash)
    }
    /// The sessions whose evidence holds repeated Peon hits that a trim would remove.
    pub(crate) fn redundant_sessions(
        &self,
        request: sql_origin::ScanRequest,
        epoch: &str,
        workspace_hash: &str,
        protected_ids: &HashSet<String>,
    ) -> SqlResult<Vec<String>> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            sql_origin::trim::redundant_sessions(
                &self.directory,
                request,
                epoch,
                workspace_hash,
                protected_ids,
            )
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = (request, epoch, workspace_hash, protected_ids);
            Err(crate::session_store::StoreError::Unsupported)
        }
    }
    /// One session's accepted observations. No other session's evidence is read.
    pub(crate) fn read_session(
        &self,
        request: sql_origin::ScanRequest,
        source: &crate::session_store::ObservationSource,
    ) -> SqlResult<Vec<WorkflowObservation>> {
        if !self.admitted {
            return Err(crate::session_store::StoreError::Conflict);
        }
        request.read_session_at(&self.directory, source)
    }
}
mod registry;
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
use registry::BoundDomain;
pub(super) use registry::{for_root, Registration};

pub(super) fn root_key(root: &Path) -> io::Result<PathBuf> {
    let mut current = std::path::absolute(root)?;
    let mut suffix = Vec::new();
    let mut resolved = loop {
        match fs::canonicalize(&current) {
            Ok(path) => break path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                suffix.push(
                    current
                        .components()
                        .next_back()
                        .ok_or(error)?
                        .as_os_str()
                        .to_owned(),
                );
                if !current.pop() {
                    return Err(io::ErrorKind::NotFound.into());
                }
            }
            Err(error) => return Err(error),
        }
    };
    for component in suffix.into_iter().rev() {
        if component == ".." {
            resolved.pop();
        } else if component != "." {
            resolved.push(component);
        }
    }
    Ok(resolved)
}
impl WorkflowObservationStore {
    /// Changes whenever a deletion is allowed to remove a session's evidence. That
    /// happens under the workspace lock, so evidence read at one value is complete
    /// for a caller that holds the lock and still sees the same value.
    pub(crate) fn sql_removals(&self) -> SqlResult<u64> {
        let state = self.owner.state.lock();
        let state = state.map_err(|_| crate::session_store::StoreError::Unavailable)?;
        Ok(state.removals)
    }

    /// The change up to which evidence that is read from now on is complete.
    pub(crate) fn sql_change(&self) -> SqlResult<u64> {
        let state = self.owner.state.lock();
        let state = state.map_err(|_| crate::session_store::StoreError::Unavailable)?;
        Ok(state.saves + state.removals)
    }

    pub(crate) fn sql_count_is_current(&self, id: &str) -> bool {
        let Ok(state) = self.owner.state.lock() else {
            return false;
        };
        let counted = state.counts.get(id).map(|(change, _)| *change);
        counted == Some(state.saves + state.removals)
    }

    /// Keeps the counts of `ids` only, so that those of ended sessions do not pile up,
    /// and adds the ones read now. `None` is a count that cannot be read. It is not
    /// tried again until the next change.
    pub(crate) fn set_sql_counts(
        &self,
        ids: &[String],
        change: u64,
        counts: Vec<(String, Option<usize>)>,
    ) {
        if let Ok(mut state) = self.owner.state.lock() {
            state.counts.retain(|id, _| ids.contains(id));
            let counts = counts.into_iter();
            let counts = counts.map(|(id, count)| (id, (change, count)));
            state.counts.extend(counts);
        }
    }

    /// The last count read in a SQL workspace.
    pub(super) fn sql_count(&self, id: &str) -> Option<usize> {
        let state = self.owner.state.lock().ok().filter(|state| state.sql)?;
        state.counts.get(id).and_then(|(_, count)| *count)
    }

    pub(crate) fn sql_candidate(
        &self,
        _lease: &crate::workspace_runtime::WorkspaceLease,
    ) -> SqlResult<SqlCandidate> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let anchor = self.cleanup_anchor.as_ref().as_ref().map_err(|error| {
                crate::session_store::StoreError::Io(io::Error::new(
                    error.kind(),
                    error.to_string(),
                ))
            })?;
            let directory = anchor.checked_directory(_lease)?;
            self.registration
                .check_identity(anchor.physical_identity()?)?;
            let registration = self.registration.checked()?;
            let mut candidate = self.owner.sql(directory)?;
            candidate.registration = Some(registration);
            Ok(candidate)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Err(crate::session_store::StoreError::Unsupported)
        }
    }
}
mod preflight;
pub(super) use preflight::{legacy_preflight, RecordPreflight};

#[cfg(test)]
pub(super) fn preflight_bound(bound: std::time::Duration) {
    preflight::BOUND.with(|slot| slot.set(bound));
}

#[cfg(test)]
pub(super) fn preflight_after_entry(callback: Box<dyn FnOnce()>) {
    preflight::AFTER_ENTRY.with(|slot| *slot.borrow_mut() = Some(callback));
}

#[cfg(test)]
mod domain_tests {
    use super::*;

    fn owner() -> Arc<Owner> {
        Arc::new(Owner {
            state: Mutex::new(State::default()),
        })
    }

    #[test]
    fn independent_legacy_and_sql_admissions_cannot_enter_domain() {
        let owner = owner();
        let legacy = owner.legacy().unwrap();
        assert!(owner.begin_domain().is_err());
        drop(legacy);
        let sql = owner.sql(tempfile::tempfile().unwrap()).unwrap();
        assert!(owner.begin_domain().is_err());
        drop(sql);

        let domain = owner.begin_domain().unwrap();
        assert!(owner.legacy().is_err());
        assert!(owner.begin_domain().is_err());
        assert!(owner.sql(tempfile::tempfile().unwrap()).is_err());
        assert!(domain.legacy().is_ok());
    }

    #[test]
    fn retirement_refuses_outstanding_operations_without_retiring() {
        let owner = owner();
        let domain = owner.begin_domain().unwrap();
        let captured = domain.clone();
        let direct = domain.legacy().unwrap();
        let deferred = captured.legacy().unwrap();
        assert_eq!(
            domain.try_retire().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(direct);
        assert_eq!(
            domain.try_retire().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        drop(deferred);
        assert!(captured.legacy().is_ok());
        assert!(domain.replace().is_err());
        domain.try_retire().unwrap();
        assert!(captured.legacy().is_err());
        assert!(domain.legacy().is_err());
        assert!(owner.legacy().is_err());
        assert!(owner.begin_domain().is_err());
        assert!(owner.sql(tempfile::tempfile().unwrap()).is_err());

        let replacement = domain.replace().unwrap();
        assert!(replacement.legacy().is_ok());
        assert!(captured.legacy().is_err());
        assert!(domain.try_retire().is_err());
        assert!(domain.replace().is_err());
        replacement.try_retire().unwrap();
        assert!(domain.replace().is_err());
        assert!(replacement.replace().unwrap().legacy().is_ok());
    }

    #[test]
    fn established_sql_authority_cannot_be_reopened_as_ordinary_domain() {
        let owner = owner();
        let mut sql = owner.sql(tempfile::tempfile().unwrap()).unwrap();
        sql.admit_file(&FileClaim::new()).unwrap();
        drop(sql);
        assert!(owner.begin_domain().is_err());
        assert!(owner.legacy().is_err());
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod physical_registry_tests;

// Existing-store starting proof; not a runtime admission or adoption path.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) mod starting;
