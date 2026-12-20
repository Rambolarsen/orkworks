use super::super::{
    codex_catalog::fixture_catalog,
    preview_status,
    tests::{binding, fixture},
    Marker,
};
use super::*;
use serde_json::{json, Value};
use uuid::Uuid;

fn route(purpose: Purpose) -> Binding {
    let mut b = binding("one", purpose);
    b.provider = "codex".into();
    b.endpoint = None;
    b.exclusions.clear();
    if purpose == Purpose::Peon {
        b.disclosure_version = 2;
    } else {
        b.context = Context::SourceCode;
        b.disclosure_version = 3;
    }
    b
}

fn release(patch: u32, byte: u8) -> Candidate {
    let version = [0, 177, patch];
    Candidate::checked(
        &fixture_catalog(version, byte),
        Prefix::Homebrew,
        version,
        &[byte; 32],
    )
    .unwrap()
}

fn document(store: &Store) -> Value {
    serde_json::from_slice(&std::fs::read(store.document_path()).unwrap()).unwrap()
}

#[test]
fn mixed_permissions_round_trip_without_widening_exact_grants() {
    let (_home, store, exact, _) = fixture();
    let before = store.approve(None, exact.clone()).unwrap();
    let original = document(&store)["grants"][0].clone();
    assert!(original.get("update").is_none());
    let peon = route(Purpose::Peon);
    let first = store
        .approve_codex(before.revision, peon.clone(), &release(3, 1))
        .unwrap();
    assert_eq!(document(&store)["version"], 2);
    assert_eq!(document(&store)["grants"][0], original);
    assert_eq!(store.capture(&peon), Ok(None));
    assert_eq!(preview_status(Some(&store), &peon), "changed");
    assert_eq!(
        store.with_admission(&peon, first.grants[1].revision, || panic!("exact bypass")),
        Ok(None::<()>)
    );
    let replaced = store.approve(first.revision, peon.clone()).unwrap();
    assert_eq!(document(&store)["version"], 1);
    assert_eq!(document(&store)["grants"][0], original);
    assert!(store
        .prepare_codex(&peon, &release(4, 2))
        .unwrap()
        .is_none());
    assert_eq!(
        store.capture(&peon).unwrap(),
        Some(replaced.grants[1].revision)
    );
}

#[test]
fn preview_does_not_write_and_failed_launch_cannot_undo_a_committed_upgrade() {
    let (home, store, _, _) = fixture();
    let mut revision = None;
    for purpose in [
        Purpose::Peon,
        Purpose::TaskmasterManual,
        Purpose::TaskmasterBackground,
    ] {
        revision = store
            .approve_codex(revision, route(purpose), &release(9, 1))
            .unwrap()
            .revision;
    }
    let before = store.inspect().unwrap();
    let b = route(Purpose::TaskmasterManual);
    let newest = release(10, 2);
    let next = store.prepare_codex(&b, &newest).unwrap().unwrap();
    assert_eq!(store.inspect().unwrap(), before);
    let admission = next.commit().unwrap();
    let reopened = Store::new(home.path().to_owned());
    let after = reopened.inspect().unwrap();
    assert_ne!(after.revision, before.revision);
    assert_ne!(after.grants[1].revision, before.grants[1].revision);
    for i in [0, 2] {
        assert_eq!(after.grants[i], before.grants[i]);
    }
    assert_eq!(admission.with_admission(|| false), Ok(Some(false)));
    for rejected in [
        release(9, 1),
        release(10, 3),
        Candidate::checked(
            &fixture_catalog([0, 177, 11], 4),
            Prefix::Local,
            [0, 177, 11],
            &[4; 32],
        )
        .unwrap(),
    ] {
        assert!(reopened.prepare_codex(&b, &rejected).unwrap().is_none());
    }
    let mut changed = b.clone();
    changed.transport_fingerprint = "e".repeat(64);
    assert!(reopened
        .prepare_codex(&changed, &release(11, 3))
        .unwrap()
        .is_none());
    let same = reopened
        .prepare_codex(&b, &newest)
        .unwrap()
        .unwrap()
        .commit()
        .unwrap();
    assert_eq!(same.with_admission(|| 7), Ok(Some(7)));
    assert_eq!(reopened.inspect().unwrap(), after);
    let revoked = reopened.revoke_taskmaster(after.revision).unwrap();
    assert_eq!(document(&reopened)["version"], 2);
    assert_eq!(same.with_admission(|| panic!("revoked")), Ok(None::<()>));
    reopened
        .revoke_purpose(revoked.revision, Purpose::Peon)
        .unwrap();
    assert_eq!(document(&reopened)["version"], 1);
}

#[test]
fn pending_publication_and_competing_writers_block_stale_attempts() {
    let (home, store, other, _) = fixture();
    let peer = Store::new(home.path().to_owned());
    let b = route(Purpose::Peon);
    let first = store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let newer = release(4, 2);
    let prepare = || store.prepare_codex(&b, &newer).unwrap().unwrap();
    let stale = prepare();
    let changed = peer.approve(first.revision, other).unwrap();
    assert!(matches!(stale.commit(), Err(Error::Conflict)));
    let stale = prepare();
    let revoked = peer
        .revoke_grant(changed.revision, first.grants[0].revision)
        .unwrap();
    peer.approve_codex(revoked.revision, b.clone(), &release(3, 1))
        .unwrap();
    assert!(matches!(stale.commit(), Err(Error::Conflict)));
    let attempt = prepare();
    let pending = Uuid::new_v4();
    peer.simulate_pending(pending).unwrap();
    assert!(matches!(attempt.commit(), Err(Error::RecoveryRequired(id)) if id == pending));
    assert!(store.recover_empty(pending).unwrap().grants.is_empty());
}

#[test]
fn malformed_or_misplaced_update_evidence_is_never_an_exact_grant() {
    let (_home, store, _, _) = fixture();
    let b = route(Purpose::Peon);
    store.approve_codex(None, b, &release(3, 1)).unwrap();
    let valid = document(&store);
    let reject = |doc: Value| {
        assert_eq!(
            Store::decode(Marker::Clear, Some(&serde_json::to_vec(&doc).unwrap())),
            Err(Error::Invalid)
        );
    };
    for (path, value) in [
        ("/version", json!(1)),
        ("/version", json!(3)),
        ("/grants/0/update", Value::Null),
        (
            "/grants/0/update/policy",
            json!({"verified_codex_darwin_arm64_v1":null}),
        ),
        ("/grants/0/update/prefix", json!({"/opt/homebrew":null})),
        ("/grants/0/update/policy", json!("unrestricted")),
        ("/grants/0/update/prefix", json!("/tmp")),
        ("/grants/0/update/version", json!([1, 2])),
        ("/grants/0/update/version", json!([1, 2, 4294967296u64])),
        ("/grants/0/update/digest", json!("A".repeat(64))),
        ("/grants/0/binding/provider", json!("claude-code")),
        ("/grants/0/binding/disclosureVersion", json!(1)),
        (
            "/grants/0/binding/endpoint",
            json!("http://127.0.0.1:12345"),
        ),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(path).unwrap() = value;
        reject(bad);
    }
    let mut missing = valid.clone();
    missing["grants"][0]
        .as_object_mut()
        .unwrap()
        .remove("update");
    reject(missing);
    assert!(!format!("{:?}", store.inspect().unwrap()).contains(&"01".repeat(32)));
}

#[cfg(unix)]
#[test]
fn failed_upgrade_write_leaves_a_recovery_marker_and_no_admission() {
    let (home, store, _, _) = fixture();
    let b = route(Purpose::Peon);
    store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let newer = release(4, 2);
    let attempt = store.prepare_codex(&b, &newer).unwrap().unwrap();
    let blocked = store
        .document_path()
        .with_file_name("authority.json.write-blocked");
    std::fs::create_dir(&blocked).unwrap();
    assert!(matches!(attempt.commit(), Err(Error::Unavailable)));
    assert!(store.locally_denied());
    let peer = Store::new(home.path().to_owned());
    let Err(Error::RecoveryRequired(pending)) = peer.inspect() else {
        panic!("lost pending marker")
    };
    std::fs::remove_dir(blocked).unwrap();
    peer.recover_empty(pending).unwrap();
    assert!(peer.prepare_codex(&b, &release(4, 2)).unwrap().is_none());
}

#[test]
fn racing_revoke_and_upgrade_never_authorize_a_stale_start() {
    let (_home, store, _, _) = fixture();
    let b = route(Purpose::TaskmasterBackground);
    let approved = store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let newer = release(4, 2);
    let attempt = store.prepare_codex(&b, &newer).unwrap().unwrap();
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let revoke = scope.spawn(|| {
            ready.wait();
            store.revoke_purpose(approved.revision, b.purpose)
        });
        ready.wait();
        let committed = attempt.commit();
        match (committed, revoke.join().unwrap()) {
            (Err(Error::Conflict), Ok(empty)) => assert!(empty.grants.is_empty()),
            (Ok(admission), Err(Error::Conflict)) => {
                // A losing revocation must hold the immediate local denial fence.
                assert!(store.locally_denied());
                assert_eq!(
                    admission.with_admission(|| panic!("failed revoke")),
                    Err::<Option<()>, _>(Error::Unavailable)
                );
                let latest = store.inspect().unwrap();
                store.revoke_purpose(latest.revision, b.purpose).unwrap();
            }
            _ => panic!("both edits used one document revision"),
        }
    });
    assert!(store.inspect().unwrap().grants.is_empty());
}

#[test]
fn expiry_during_preparation_or_before_start_never_authorizes_a_launch() {
    let (_home, store, _, _) = fixture();
    let b = route(Purpose::Peon);
    let original = store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let newer = release(4, 2);
    let prepare = || store.prepare_codex(&b, &newer).unwrap().unwrap();
    // Close the signed window without sleeping or changing the system clock.
    let mut expired = prepare();
    let mut closed = release(4, 2);
    closed.window.end = closed.window.start;
    expired.candidate = &closed;
    assert!(matches!(expired.commit(), Err(Error::Conflict)));
    assert_eq!(store.inspect().unwrap(), original);

    let mut admitted = prepare().commit().unwrap();
    let advanced = store.inspect().unwrap();
    assert_ne!(advanced.revision, original.revision);
    admitted.0.candidate = &closed;
    assert_eq!(
        admitted.with_admission(|| panic!("expired after commit")),
        Ok(None::<()>)
    );
    assert_eq!(store.inspect().unwrap(), advanced);
}

#[test]
fn route_admission_checks_observed_revisions_and_blocks_stale_publication() {
    let (_home, store, other, _) = fixture();
    let b = route(Purpose::Peon);
    let start = store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let candidate = release(4, 2);
    let stale = store
        .prepare_codex(&b, &candidate)
        .unwrap()
        .unwrap()
        .observed();
    let changed = store.approve(start.revision, other).unwrap();
    assert!(store
        .prepare_codex(&b, &candidate)
        .unwrap()
        .unwrap()
        .commit_observed(stale)
        .is_err());
    assert_eq!(store.inspect().unwrap(), changed);
    let fresh = store.prepare_codex(&b, &candidate).unwrap().unwrap();
    let observed = fresh.observed();
    let receipt = fresh.commit_observed(observed).unwrap();
    assert_ne!(receipt.observed(), observed);
    assert_eq!(receipt.with_admission(|| 1), Ok(Some(1)));
    let current = store.inspect().unwrap();
    store
        .revoke_purpose(current.revision, Purpose::Peon)
        .unwrap();
    assert_eq!(receipt.with_admission(|| panic!("stale")), Ok(None::<()>));
}

#[test]
fn exact_codex_policy_requires_the_matching_workspace() {
    let (_home, store, _, _) = fixture();
    let mut exact = route(Purpose::Peon);
    exact.disclosure_version = 1;
    store.approve(None, exact.clone()).unwrap();
    let preview =
        |b: &Binding| super::super::codex_policy::preview(Some(&store), b, |_| unreachable!());
    assert_eq!(preview(&exact), ("authorized", Some("exact")));
    exact.workspace.directory_fingerprint = "e".repeat(64);
    assert_eq!(preview(&exact), ("missing", None));
}

#[test]
fn verified_previews_distinguish_outages_from_changed_routes() {
    let (_home, store, _, _) = fixture();
    let b = route(Purpose::Peon);
    store
        .approve_codex(None, b.clone(), &release(3, 1))
        .unwrap();
    let preview = |result| super::super::codex_policy::preview(Some(&store), &b, |_| result);
    assert_eq!(preview(Ok(true)), ("authorized", Some("verified")));
    assert_eq!(preview(Ok(false)), ("changed", None));
    assert_eq!(preview(Err(Error::Unavailable)), ("unavailable", None));
    assert_eq!(preview(Err(Error::Conflict)), ("changed", None));
}

#[test]
fn publication_tracks_the_admitted_grant_across_unrelated_edits() {
    for purpose in [
        Purpose::Peon,
        Purpose::TaskmasterManual,
        Purpose::TaskmasterBackground,
    ] {
        let (_home, store, other, _) = fixture();
        let binding = route(purpose);
        let old = release(3, 1);
        let current = release(4, 2);
        store.approve_codex(None, binding.clone(), &old).unwrap();
        let attempt = store.prepare_codex(&binding, &current).unwrap().unwrap();
        let before = attempt.observed();
        let admission = attempt.commit_observed(before).unwrap();
        let grant = admission.observed().grant;
        assert_ne!(grant, before.grant);
        assert_eq!(admission.with_admission(|| ()), Ok(Some(())));

        let changed = store
            .approve(store.inspect().unwrap().revision, other)
            .unwrap();
        assert_eq!(
            admission.with_admission(|| panic!("stale launch")),
            Ok(None::<()>)
        );
        let publish =
            |candidate: &Candidate| store.with_codex_publication(&binding, grant, candidate, || 42);
        assert_eq!(publish(&current), Ok(Some(42)));
        assert_eq!(publish(&old), Ok(None));
        assert_eq!(publish(&release(4, 3)), Ok(None));
        let mut expired = release(4, 2);
        expired.window.end = expired.window.start;
        assert_eq!(publish(&expired), Ok(None));
        assert_eq!(store.inspect().unwrap(), changed);

        let replaced = store
            .approve_codex(changed.revision, binding.clone(), &current)
            .unwrap();
        assert_eq!(publish(&current), Ok(None));
        store.revoke_all(replaced.revision).unwrap();
        assert_eq!(publish(&current), Ok(None));
        let pending = Uuid::new_v4();
        store.simulate_pending(pending).unwrap();
        assert!(matches!(publish(&current), Err(Error::RecoveryRequired(id)) if id == pending));
    }
}

#[test]
fn claude_floors_survive_restart_and_never_admit_codex() {
    let (_home, store, _, _) = fixture();
    let mut b = route(Purpose::Peon);
    b.provider = "claude-code".into();
    let mut old = release(1, 7);
    let mut new = release(2, 8);
    old.update.policy = Policy::VerifiedClaude;
    new.update.policy = Policy::VerifiedClaude;
    assert!(store
        .approve_codex(None, route(Purpose::Peon), &old)
        .is_err());
    store.approve_codex(None, b.clone(), &old).unwrap();
    let store = Store::new(store.root.parent().unwrap().to_owned());
    assert!(store.prepare_codex(&b, &release(2, 8)).unwrap().is_none());
    assert!(store.capture(&b).unwrap().is_none());
    store
        .prepare_codex(&b, &new)
        .unwrap()
        .unwrap()
        .commit()
        .unwrap();
    assert!(store.prepare_codex(&b, &old).unwrap().is_none());
    new.update.digest = "ff".repeat(32);
    assert!(store.prepare_codex(&b, &new).unwrap().is_none());
}
