use super::*;
use crate::workflow_observations::ordinary_io::OrdinaryIo;
use crate::workspace_runtime::WorkspaceLease;
use std::{os::unix::fs::PermissionsExt, sync::Barrier};

// Uncertainty is installation-wide. Run those fixtures in their own real
// test-binary process so other checked SQL fixtures in the parallel suite
// cannot be suppressed by these deliberately unresolved registrations.
fn isolated_child(flag: &str, name: &str) -> bool {
    if std::env::var_os(flag).is_some() {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(flag, "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "isolated fixture failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn fixture() -> (tempfile::TempDir, PathBuf, Arc<WorkspaceLease>) {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("metadata");
    let lease = Arc::new(WorkspaceLease::acquire(&root).unwrap());
    fs::create_dir(root.join("workflow-observations")).unwrap();
    (outer, root, lease)
}

#[test]
fn qualified_domain_blocks_legacy_and_sql_across_renamed_root() {
    let (outer, root, lease) = fixture();
    let store = WorkflowObservationStore::open(root.clone()).unwrap();
    let legacy = store.owner.legacy().unwrap();
    let renamed = outer.path().join("renamed");
    fs::rename(&root, &renamed).unwrap();
    let candidate = OrdinaryIo::open(&renamed, lease.clone()).unwrap();
    assert_eq!(
        BoundDomain::reserve(candidate).err().unwrap().kind(),
        io::ErrorKind::WouldBlock
    );
    drop(legacy);
    let domain = BoundDomain::reserve(OrdinaryIo::open(&renamed, lease.clone()).unwrap()).unwrap();
    assert!(store.workspace_observations().is_err());
    assert!(WorkflowObservationStore::open(renamed.clone()).is_err());
    assert!(SqlCandidate::bind(&renamed, &lease).is_err());
    let permit = domain.admit().unwrap();
    assert_eq!(
        domain.try_retire().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    drop(permit);
    domain.try_retire().unwrap();
    let new = domain.replace().unwrap();
    assert!(domain.admit().is_err());
    assert!(new.admit().is_ok());
}

#[test]
fn held_physical_admission_blocks_moved_child_and_root_even_without_domain_handle() {
    let (outer, root, lease) = fixture();
    let domain = BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).unwrap();
    let permit = domain.admit().unwrap();
    let original = root.join("workflow-observations");
    let new_root = outer.path().join("other");
    let other_lease = Arc::new(WorkspaceLease::acquire(&new_root).unwrap());
    fs::rename(&original, new_root.join("workflow-observations")).unwrap();
    let renamed_root = outer.path().join("renamed-root");
    fs::rename(&root, &renamed_root).unwrap();
    drop(domain);
    // Root-only lookup must refuse before the legacy opener creates a new child.
    assert!(WorkflowObservationStore::open(renamed_root.clone()).is_err());
    assert!(!renamed_root.join("workflow-observations").exists());
    // A moved child is a conflict even when the new root and lease differ.
    assert!(WorkflowObservationStore::open(new_root.clone()).is_err());
    assert!(
        BoundDomain::reserve(OrdinaryIo::open(&new_root, other_lease.clone()).unwrap()).is_err()
    );
    assert!(permit.validate().is_err());
    drop(permit);
    assert!(BoundDomain::reserve(OrdinaryIo::open(&new_root, other_lease).unwrap()).is_ok());
}

#[test]
fn conflicting_existing_root_and_child_owners_refuse_without_merging() {
    let (_a, a, _lease_a) = fixture();
    let (b_outer, b, lease_b) = fixture();
    let a_store = WorkflowObservationStore::open(a.clone()).unwrap();
    let b_store = WorkflowObservationStore::open(b.clone()).unwrap();
    assert!(!Arc::ptr_eq(&a_store.owner, &b_store.owner));
    let original_b = b_outer.path().join("original-b");
    fs::rename(b.join("workflow-observations"), &original_b).unwrap();
    fs::rename(
        a.join("workflow-observations"),
        b.join("workflow-observations"),
    )
    .unwrap();
    fs::write(b.join("workflow-observations/sequence"), b"17").unwrap();
    assert!(WorkflowObservationStore::open(b.clone()).is_err());
    assert!(BoundDomain::reserve(OrdinaryIo::open(&b, lease_b).unwrap()).is_err());
    assert_eq!(
        fs::read(b.join("workflow-observations/sequence")).unwrap(),
        b"17"
    );
    assert!(a_store.owner.legacy().is_ok());
    assert!(b_store.owner.legacy().is_ok());
}

#[test]
fn physical_registry_reserves_one_generation_and_does_not_keep_pins_alive() {
    let (_outer, root, lease) = fixture();
    let start = Arc::new(Barrier::new(2));
    let mut workers = Vec::new();
    for _ in 0..2 {
        let root = root.clone();
        let lease = lease.clone();
        let start = start.clone();
        workers.push(std::thread::spawn(move || {
            let candidate = OrdinaryIo::open(&root, lease).unwrap();
            start.wait();
            BoundDomain::reserve(candidate)
        }));
    }
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let winner = results.into_iter().find_map(Result::ok).unwrap();
    let permit = winner.admit().unwrap();
    drop(winner);
    assert!(WorkflowObservationStore::open(root.clone()).is_err());
    drop(permit);
    assert!(WorkflowObservationStore::open(root).is_ok());
}

#[test]
fn sql_authority_remains_exclusive_after_root_rename() {
    let (outer, root, lease) = fixture();
    let mut sql = SqlCandidate::bind(&root, &lease).unwrap();
    sql.admit_file(&FileClaim::new()).unwrap();
    let sql_owner = sql.settle().unwrap();
    let renamed = outer.path().join("renamed");
    fs::rename(&root, &renamed).unwrap();
    assert!(WorkflowObservationStore::open(renamed.clone()).is_err());
    assert!(BoundDomain::reserve(OrdinaryIo::open(&renamed, lease).unwrap()).is_err());
    drop(sql_owner);
}

#[test]
fn unreadable_legacy_root_keeps_ordinary_open_without_granting_bound_continuity() {
    const CHILD: &str = "ORKWORKS_TEST_OBSERVATION_REGISTRY_PERMISSION_CHILD";
    const NAME: &str = "workflow_observations::operation::physical_registry_tests::unreadable_legacy_root_keeps_ordinary_open_without_granting_bound_continuity";
    // Existing SQL fixtures may hold checked physical authority in unrelated
    // parallel tests. Run this installation-wide uncertainty control in an
    // isolated test-binary process, not against that shared global registry.
    if !isolated_child(CHILD, NAME) {
        return;
    }
    let (outer, root, lease) = fixture();
    let permissions = fs::metadata(&root).unwrap().permissions();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o111)).unwrap();
    // A superuser can still read this directory; the permission fixture isn't
    // meaningful on such a host. The isolated registry fence test covers it.
    if fs::read_dir(&root).is_ok() {
        fs::set_permissions(&root, permissions).unwrap();
        return;
    }
    assert!(fs::read_dir(root.join("workflow-observations")).is_ok());
    let opened = WorkflowObservationStore::open(root.clone());
    fs::set_permissions(&root, permissions.clone()).unwrap();
    let store = opened.expect("legacy lookup must retain traversal-only compatibility");
    assert!(store.workspace_observations().is_ok());
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).is_err());
    assert!(SqlCandidate::bind(&root, &lease).is_err());
    drop(store);

    let bound = BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o111)).unwrap();
    let unresolved = WorkflowObservationStore::open(root.clone());
    fs::set_permissions(&root, permissions.clone()).unwrap();
    assert!(
        unresolved.is_err(),
        "missing physical proof must not bypass a bound generation"
    );
    drop(bound);
    assert!(WorkflowObservationStore::open(root.clone()).is_ok());

    let mut sql = SqlCandidate::bind(&root, &lease).unwrap();
    sql.admit_file(&FileClaim::new()).unwrap();
    let sql_owner = sql.settle().unwrap();
    let renamed = outer.path().join("renamed");
    fs::rename(&root, &renamed).unwrap();
    fs::set_permissions(&renamed, fs::Permissions::from_mode(0o111)).unwrap();
    let unresolved = WorkflowObservationStore::open(renamed.clone());
    fs::set_permissions(&renamed, permissions).unwrap();
    assert!(
        unresolved.is_err(),
        "missing physical proof must not bypass settled SQL exclusion through a renamed root"
    );
    drop(sql_owner);
    assert!(WorkflowObservationStore::open(renamed).is_ok());
}

#[test]
fn missing_final_legacy_pin_blocks_checked_authority_until_last_registration_drops() {
    const CHILD: &str = "ORKWORKS_TEST_OBSERVATION_REGISTRY_MISSING_PIN_CHILD";
    const NAME: &str = "workflow_observations::operation::physical_registry_tests::missing_final_legacy_pin_blocks_checked_authority_until_last_registration_drops";
    if !isolated_child(CHILD, NAME) {
        return;
    }
    let (_outer, root, lease) = fixture();
    fs::remove_dir(root.join("workflow-observations")).unwrap();
    // Missing child can be normal during initial preflight, but not proof
    // if still missing after the final enrollment. Simulate that boundary.
    let registration = for_root(&root_key(&root).unwrap())
        .unwrap()
        .finish_legacy()
        .unwrap();
    let cloned = registration.clone();
    fs::create_dir(root.join("workflow-observations")).unwrap();
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).is_err());
    drop(registration);
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).is_err());
    drop(cloned);
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease).unwrap()).is_ok());
}

#[test]
fn failed_final_anchor_recheck_fences_checked_reservation_for_legacy_cache_lifetime() {
    const CHILD: &str = "ORKWORKS_TEST_OBSERVATION_REGISTRY_ANCHOR_RECHECK_CHILD";
    const NAME: &str = "workflow_observations::operation::physical_registry_tests::failed_final_anchor_recheck_fences_checked_reservation_for_legacy_cache_lifetime";
    if !isolated_child(CHILD, NAME) {
        return;
    }
    let (outer, root, lease) = fixture();
    let registration = for_root(&root_key(&root).unwrap())
        .unwrap()
        .finish_legacy()
        .unwrap();
    fs::rename(
        root.join("workflow-observations"),
        outer.path().join("retired-child"),
    )
    .unwrap();
    let observed = deletion::Anchor::open(&root).and_then(|anchor| anchor.physical_identity());
    assert!(observed.is_err());
    let registration = registration.verify_legacy_anchor(observed).unwrap();
    fs::create_dir(root.join("workflow-observations")).unwrap();
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease.clone()).unwrap()).is_err());
    assert!(SqlCandidate::bind(&root, &lease).is_err());
    drop(registration);
    assert!(BoundDomain::reserve(OrdinaryIo::open(&root, lease).unwrap()).is_ok());
}
