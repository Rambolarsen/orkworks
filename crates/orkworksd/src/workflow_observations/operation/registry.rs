//! One weak owner registry for both canonical path and live physical directories.
//! Native identity collection precedes the registry mutex; it never takes an
//! owner-state lock. A registration retains the pins, not the registry.
use super::*;
use std::sync::OnceLock;

#[derive(Default)]
struct Registry {
    paths: HashMap<PathBuf, Weak<Owner>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    physical: HashMap<native::Identity, Weak<native::Claim>>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fences: native::Fences,
}

#[derive(Clone)]
pub(in crate::workflow_observations) struct Registration {
    pub(in crate::workflow_observations) owner: Arc<Owner>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    native: native::Registration,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    unresolved: bool,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    _fence: Option<Arc<()>>,
}

fn registry() -> &'static Mutex<Registry> {
    static OWNERS: OnceLock<Mutex<Registry>> = OnceLock::new();
    OWNERS.get_or_init(|| Mutex::new(Registry::default()))
}

pub(in crate::workflow_observations) fn for_root(root: &Path) -> io::Result<Registration> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let (pins, unresolved) = match native::Pins::open(root) {
        Ok(pins) => (pins, false),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            // The ordinary path has historically accepted a traversable but
            // unreadable root. It is not physical proof. Keep the unknown
            // registration live and refuse bound continuity in either order.
            (native::Pins::default(), true)
        }
        Err(error) => return Err(error),
    };

    let mut registry = registry()
        .lock()
        .map_err(|_| io::Error::other("observation registry unavailable"))?;
    registry.paths.retain(|_, owner| owner.strong_count() > 0);
    let path_owner = registry.paths.get(root).and_then(Weak::upgrade);

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let fence = registry.fences.enroll(false, unresolved)?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let (owner, native) = native::register(&mut registry.physical, path_owner, &pins)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let owner = path_owner.unwrap_or_else(new_owner);

    registry.paths.insert(root.into(), Arc::downgrade(&owner));
    Ok(Registration {
        owner,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        native,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        unresolved,
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        _fence: fence,
    })
}

fn new_owner() -> Arc<Owner> {
    Arc::new(Owner {
        state: Mutex::new(State::default()),
    })
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod native {
    use super::*;
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    };

    pub(super) type Identity = (u64, u64);

    struct Pin {
        identity: Identity,
        file: Arc<fs::File>,
    }

    impl Pin {
        fn new(file: fs::File) -> io::Result<Self> {
            let metadata = file.metadata()?;
            if !metadata.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "observation pin is not a directory",
                ));
            }
            Ok(Self {
                identity: (metadata.dev(), metadata.ino()),
                file: Arc::new(file),
            })
        }
    }

    #[derive(Default)]
    pub(super) struct Pins {
        root: Option<Pin>,
        child: Option<Pin>,
    }

    impl Pins {
        pub(super) fn open(root: &Path) -> io::Result<Self> {
            let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
            let file = match fs::OpenOptions::new()
                .read(true)
                .custom_flags(flags)
                .open(root)
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Ok(Self {
                        root: None,
                        child: None,
                    });
                }
                Err(error) => return Err(error),
            };
            let root = Pin::new(file)?;
            // SAFETY: retained root descriptor, fixed NUL-terminated component,
            // and a fresh owned child descriptor on success.
            let fd = unsafe {
                libc::openat(
                    root.file.as_raw_fd(),
                    c"workflow-observations".as_ptr(),
                    libc::O_RDONLY | flags,
                )
            };
            let child = if fd < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::NotFound {
                    return Err(error);
                }
                None
            } else {
                // SAFETY: successful openat returned an owned descriptor.
                Some(Pin::new(unsafe { fs::File::from_raw_fd(fd) })?)
            };
            Ok(Self {
                root: Some(root),
                child,
            })
        }
    }

    /// A failed legacy pin cannot prove separation from checked authority.
    /// The weak markers are non-owning and the decisions are atomic with
    /// registry enrollment. Do not weaken checked SQL exclusion or grant the
    /// new bound profile without proof; otherwise retain legacy compatibility.
    #[derive(Default)]
    pub(super) struct Fences {
        unresolved: Vec<Weak<()>>,
        checked: Vec<Weak<()>>,
    }

    impl Fences {
        pub(super) fn enroll(
            &mut self,
            checked: bool,
            unresolved: bool,
        ) -> io::Result<Option<Arc<()>>> {
            self.unresolved.retain(|marker| marker.strong_count() > 0);
            self.checked.retain(|marker| marker.strong_count() > 0);
            if checked && (unresolved || !self.unresolved.is_empty()) {
                return Err(domain_busy());
            }
            if unresolved && !self.checked.is_empty() {
                return Err(domain_conflict());
            }
            let markers = if checked {
                &mut self.checked
            } else if unresolved {
                &mut self.unresolved
            } else {
                return Ok(None);
            };
            let marker = Arc::new(());
            markers.push(Arc::downgrade(&marker));
            Ok(Some(marker))
        }
    }

    #[cfg(test)]
    #[test]
    fn incomplete_legacy_fence_is_weak_and_excludes_bound_reservations_in_both_orders() {
        let mut fences = Fences::default();
        let unknown = fences.enroll(false, true).unwrap().unwrap();
        let clone = unknown.clone();
        assert!(fences.enroll(true, false).is_err());
        drop(unknown);
        assert!(fences.enroll(true, false).is_err());
        drop(clone);
        let bound = fences.enroll(true, false).unwrap().unwrap();
        let held = bound.clone();
        assert!(fences.enroll(false, true).is_err());
        assert!(fences.enroll(false, false).unwrap().is_none());
        drop(bound);
        assert!(fences.enroll(false, true).is_err());
        drop(held);
        assert!(fences.enroll(false, true).is_ok());
    }

    pub(super) struct Claim {
        owner: Arc<Owner>,
        _pin: Arc<fs::File>,
    }

    #[derive(Clone)]
    pub(super) struct Registration {
        root: Option<(Identity, Arc<Claim>)>,
        child: Option<(Identity, Arc<Claim>)>,
    }

    impl Registration {
        pub(super) fn identity(&self) -> Option<(Identity, Identity)> {
            Some((self.root.as_ref()?.0, self.child.as_ref()?.0))
        }

        pub(super) fn root_only_identity(&self) -> Option<Identity> {
            if self.child.is_some() {
                return None;
            }
            Some(self.root.as_ref()?.0)
        }
    }

    /// A live previous pin on the same owner is positive evidence of an
    /// earlier storage identity, not an exclusively fresh root-only claim.
    pub(super) fn has_other_claim(
        physical: &HashMap<Identity, Weak<Claim>>,
        owner: &Arc<Owner>,
        root: Identity,
    ) -> bool {
        physical.iter().any(|(identity, claim)| {
            *identity != root
                && claim
                    .upgrade()
                    .is_some_and(|claim| Arc::ptr_eq(&claim.owner, owner))
        })
    }

    fn match_owner(
        selected: &mut Option<Arc<Owner>>,
        claim: Option<&Arc<Claim>>,
    ) -> io::Result<()> {
        if let Some(claim) = claim {
            if selected
                .as_ref()
                .is_some_and(|owner| !Arc::ptr_eq(owner, &claim.owner))
            {
                return Err(domain_conflict());
            }
            *selected = Some(claim.owner.clone());
        }
        Ok(())
    }

    pub(super) fn register(
        physical: &mut HashMap<Identity, Weak<Claim>>,
        mut selected: Option<Arc<Owner>>,
        pins: &Pins,
    ) -> io::Result<(Arc<Owner>, Registration)> {
        physical.retain(|_, claim| claim.strong_count() > 0);
        let current = |pin: Option<&Pin>| {
            pin.and_then(|pin| physical.get(&pin.identity))
                .and_then(Weak::upgrade)
        };
        let root = current(pins.root.as_ref());
        let child = current(pins.child.as_ref());
        match_owner(&mut selected, root.as_ref())?;
        match_owner(&mut selected, child.as_ref())?;
        let owner = selected.unwrap_or_else(new_owner);
        let mut enroll = |pin: Option<&Pin>, existing: Option<Arc<Claim>>| {
            pin.map(|pin| {
                let claim = existing.unwrap_or_else(|| {
                    Arc::new(Claim {
                        owner: owner.clone(),
                        _pin: pin.file.clone(),
                    })
                });
                physical.insert(pin.identity, Arc::downgrade(&claim));
                (pin.identity, claim)
            })
        };
        let registration = Registration {
            root: enroll(pins.root.as_ref(), root),
            child: enroll(pins.child.as_ref(), child),
        };
        Ok((owner, registration))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Registration {
    /// A missing pin is normal before mkdir, but a completed legacy open
    /// without both pins is unresolved for the entire resulting cache lifetime.
    pub(in crate::workflow_observations) fn finish_legacy(self) -> io::Result<Self> {
        if self.native.identity().is_none() {
            return self.mark_unresolved();
        }
        Ok(self)
    }

    fn mark_unresolved(mut self) -> io::Result<Self> {
        if !self.unresolved {
            let mut registry = registry()
                .lock()
                .map_err(|_| io::Error::other("observation registry unavailable"))?;
            self._fence = registry.fences.enroll(false, true)?;
            self.unresolved = true;
        }
        Ok(self)
    }

    /// Existing checked SQL candidates also retain a fence against an unknown
    /// physical alias. No new SQL selection or admission token is created.
    pub(in crate::workflow_observations) fn checked(&self) -> io::Result<Self> {
        if self.unresolved || self.native.identity().is_none() {
            return Err(domain_conflict());
        }
        self.checked_fence(None)
    }

    fn checked_new_root(&self, expected: native::Identity) -> io::Result<Self> {
        if self.unresolved || self.native.root_only_identity() != Some(expected) {
            return Err(domain_conflict());
        }
        self.checked_fence(Some(expected))
    }

    fn verify_new_root_claims(&self, expected: native::Identity) -> io::Result<()> {
        let registry = registry()
            .lock()
            .map_err(|_| io::Error::other("observation registry unavailable"))?;
        self.require_only_root_claim(&registry, expected)
    }

    fn require_only_root_claim(
        &self,
        registry: &Registry,
        expected: native::Identity,
    ) -> io::Result<()> {
        if native::has_other_claim(&registry.physical, &self.owner, expected) {
            return Err(domain_conflict());
        }
        Ok(())
    }

    fn checked_fence(&self, new_root: Option<native::Identity>) -> io::Result<Self> {
        let mut registry = registry()
            .lock()
            .map_err(|_| io::Error::other("observation registry unavailable"))?;
        if let Some(expected) = new_root {
            self.require_only_root_claim(&registry, expected)?;
        }
        let fence = registry.fences.enroll(true, false)?;
        let mut result = self.clone();
        result._fence = fence;
        Ok(result)
    }

    /// Ordinary recovery can continue without a cleanup anchor only while
    /// its unresolved registration excludes checked physical authority.
    pub(in crate::workflow_observations) fn verify_legacy_anchor(
        self,
        observed: io::Result<(native::Identity, native::Identity)>,
    ) -> io::Result<Self> {
        if self.unresolved {
            return Ok(self);
        }
        match observed {
            Ok(identity) => {
                self.check_identity(identity)?;
                Ok(self)
            }
            Err(_) => self.mark_unresolved(),
        }
    }

    pub(in crate::workflow_observations) fn check_identity(
        &self,
        expected: (native::Identity, native::Identity),
    ) -> io::Result<()> {
        if self.native.identity() != Some(expected) {
            return Err(domain_conflict());
        }
        Ok(())
    }
}

// Source-only. The checked registry and exact lease now bind the reservation;
// strict reconstruction and the application's retirement/adoption are still
// required before any ordinary writer can select this authority.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(dead_code)]
pub(super) struct BoundDomain {
    domain: Domain,
    registration: Registration,
    io: Arc<ordinary_io::OrdinaryIo>,
    zero: Option<ordinary_io::ZeroProof>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(dead_code)]
pub(super) struct BoundAdmission {
    // Release the operation count before releasing its original pins/lease.
    _permit: Legacy,
    _registration: Registration,
    io: Arc<ordinary_io::OrdinaryIo>,
    zero: Option<ordinary_io::ZeroProof>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(dead_code)]
impl BoundDomain {
    pub(super) fn reserve(io: ordinary_io::OrdinaryIo) -> io::Result<Self> {
        io.validate()?;
        let registration = for_root(io.canonical_root())?;
        let identity = io.identity();
        registration.check_identity((identity.root, identity.directory))?;
        let registration = registration.checked()?;
        let domain = registration.owner.begin_domain()?;
        if let Err(error) = io.validate() {
            // No runtime caller can use a failed reservation. Fence the token
            // rather than restoring unbound authority across uncertain I/O.
            domain.try_retire()?;
            return Err(error);
        }
        Ok(Self {
            domain,
            registration,
            io: Arc::new(io),
            zero: None,
        })
    }

    /// Root-only preflight must prove physical absence before reservation.
    /// Keep the same checked owner and its admission across exclusive mkdir,
    /// full child enrollment and zero settlement. Never start another domain.
    pub(super) fn create_new(
        root: &Path,
        lease: Arc<crate::workspace_runtime::WorkspaceLease>,
        deadline: std::time::Instant,
    ) -> io::Result<Self> {
        let prepared = ordinary_io::NewStoreRoot::prepare(root, lease, deadline)?;
        let original =
            for_root(prepared.canonical_root())?.checked_new_root(prepared.identity())?;
        let domain = original.owner.begin_domain()?;
        let permit = domain.legacy()?;
        // No owner-state lock is held during the registry recheck. Now that
        // legacy admits are fenced, refuse any prior pin enrolled before
        // reservation completed rather than resetting missing live storage.
        if let Err(error) = original.verify_new_root_claims(prepared.identity()) {
            return fail_new(&domain, permit, error);
        }
        let created = match prepared.create(deadline) {
            Ok(created) => created,
            Err(error) => return fail_new(&domain, permit, error),
        };
        // Pin the child before touching its counter. Preserve the old root
        // reservation and checked fence until publication or retirement.
        let registered = match for_root(created.io().canonical_root()) {
            Ok(registered) => registered,
            Err(error) => return fail_new(&domain, permit, error),
        };
        let result = (|| {
            let identity = created.io().identity();
            registered.check_identity((identity.root, identity.directory))?;
            if !Arc::ptr_eq(&original.owner, &registered.owner) {
                return Err(domain_conflict());
            }
            let registration = registered.checked()?;
            let proof = created.initialize(deadline)?;
            Ok((registration, proof))
        })();
        let (registration, proof) = match result {
            Ok(result) => result,
            Err(error) => return fail_new(&domain, permit, error),
        };
        drop(permit);
        Ok(Self {
            domain,
            registration,
            io: Arc::new(created.into_io()),
            zero: Some(proof),
        })
    }

    /// Memory-only admission. Physical validation and effects remain outside
    /// registry/state/application guards; the permit retains all original pins.
    pub(super) fn admit(&self) -> io::Result<BoundAdmission> {
        Ok(BoundAdmission {
            _permit: self.domain.legacy()?,
            _registration: self.registration.clone(),
            io: self.io.clone(),
            zero: self.zero,
        })
    }

    pub(super) fn try_retire(&self) -> io::Result<()> {
        self.domain.try_retire()
    }

    /// Inert marker/physical preflight before selecting a fresh unqualified
    /// replacement of the original retired token.
    pub(super) fn replace_for_recovery(&self, deadline: std::time::Instant) -> io::Result<Self> {
        self.io.reject_sql_markers(deadline)?;
        self.replace()
    }

    pub(super) fn replace(&self) -> io::Result<Self> {
        self.io.validate()?;
        let domain = self.domain.replace()?;
        if let Err(error) = self.io.validate() {
            domain.try_retire()?;
            return Err(error);
        }
        Ok(Self {
            domain,
            registration: self.registration.clone(),
            io: self.io.clone(),
            zero: None,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn fail_new<T>(domain: &Domain, permit: Legacy, error: io::Error) -> io::Result<T> {
    // Retirement cannot run with an outstanding admission. The caller still
    // owns the original registration and any enrolled child until this returns.
    drop(permit);
    domain.try_retire()?;
    Err(error)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(dead_code)]
impl BoundAdmission {
    /// No raw inventory escapes the original admitted lifetime. The caller
    /// holds its unique inner guard and verifies the counter again before
    /// publishing the reconstructed candidate.
    pub(super) fn reconstruct_starting(
        &self,
        now: DateTime<Utc>,
        deadline: std::time::Instant,
    ) -> io::Result<ordinary_reconstruction::Reconstructed> {
        self.io.reject_sql_markers(deadline)?;
        self.io.with_verified_inventory(deadline, |inventory| {
            let candidate = ordinary_reconstruction::reconstruct(
                inventory.counter.as_deref(),
                inventory
                    .segments
                    .iter()
                    .map(|(session, raw)| (session.as_str(), raw.as_slice())),
                now,
                deadline,
            )?;
            #[cfg(test)]
            super::starting::after_reconstruction();
            Ok(candidate)
        })
    }

    pub(super) fn recover_ordinary(
        &self,
        now: DateTime<Utc>,
        deadline: std::time::Instant,
    ) -> io::Result<StoreInner> {
        self.io.recover_tolerant(now, deadline)
    }

    pub(super) fn verify_counter(
        &self,
        counter: u64,
        deadline: std::time::Instant,
    ) -> io::Result<()> {
        if counter == 0 {
            self.io
                .verify_zero(self.zero.ok_or_else(domain_conflict)?, deadline)
        } else {
            self.io.verify_counter(counter, deadline)
        }
    }

    pub(super) fn supports_segment(&self, session: &str) -> io::Result<bool> {
        self.io.supports_segment(session)
    }

    /// Compare the exact prepared target with the authoritative cache before
    /// either a cache-dependent no-op or a mutation. Time-dependent retry
    /// reconstruction is not a new baseline for the live retry map.
    pub(super) fn prepare_matching_segment(
        &self,
        inner: &StoreInner,
        session: &str,
        now: DateTime<Utc>,
        deadline: std::time::Instant,
    ) -> io::Result<ordinary_io::PreparedSegment> {
        let witness = self.io.prepare_segment(session, deadline)?;
        match (witness.raw(), inner.session_cache.get(session)) {
            (None, None) => {}
            (Some(raw), Some(cached)) => {
                let counter = inner.last_issued_sequence.to_string();
                let reconstructed = ordinary_reconstruction::reconstruct(
                    Some(counter.as_bytes()),
                    [(session, raw)],
                    now,
                    deadline,
                )?;
                let actual = &reconstructed.session_cache[session];
                if actual.observations != cached.observations
                    || actual.tombstones != cached.tombstones
                {
                    return Err(domain_conflict());
                }
            }
            _ => return Err(domain_conflict()),
        }
        self.io.verify_prepared(&witness, deadline)?;
        Ok(witness)
    }

    pub(super) fn remove_prepared(
        &self,
        witness: &mut ordinary_io::PreparedSegment,
        deadline: std::time::Instant,
    ) -> io::Result<()> {
        self.io.remove_prepared(witness, deadline)
    }

    pub(super) fn settle_impossible_segment(
        &self,
        session: &str,
        deadline: std::time::Instant,
    ) -> io::Result<()> {
        self.io.settle_impossible_segment(session, deadline)
    }

    pub(super) fn reserve_record_counter(
        &self,
        expected: u64,
        deadline: std::time::Instant,
    ) -> io::Result<u64> {
        self.io.reject_sql_markers(deadline)?;
        if expected == 0 {
            self.io
                .reserve_first_counter(self.zero.ok_or_else(domain_conflict)?, deadline)
        } else {
            self.io.reserve_counter(expected, deadline)
        }
    }

    pub(super) fn persist_prepared(
        &self,
        witness: &mut ordinary_io::PreparedSegment,
        effect: SegmentWrite<'_>,
        deadline: std::time::Instant,
    ) -> io::Result<()> {
        self.io.persist_prepared(witness, effect, deadline)
    }

    pub(super) fn verify_prepared(
        &self,
        witness: &ordinary_io::PreparedSegment,
        deadline: std::time::Instant,
    ) -> io::Result<()> {
        self.io.verify_prepared(witness, deadline)
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        self.io.validate()
    }
}
