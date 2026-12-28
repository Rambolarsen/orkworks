//! Offline drill only. All profiles, saved workspaces and confirmations are synthetic.
use super::*;
use crate::runtime::retention::retention_cleanup_once;
use crate::session_application::SessionApplication;
use chrono::{DateTime, Duration, Utc};

#[derive(Clone, Copy, Debug)]
enum Removal {
    Forget,
    Expiry,
}

fn backup(f: &Fixture) -> PathBuf {
    f.run(Request::Backup(f.path.clone(), None), CONFIRM_BACKUP)
        .0
        .unwrap();
    let backups = f.backups();
    assert_eq!(backups.len(), 1);
    backups.into_iter().next().unwrap()
}

fn remove_target(f: &Fixture, removal: Removal) {
    let state = crate::test_support::test_app_state_with_workspace(&f.path);
    *state.workspace.lock().unwrap() = None;
    let app = SessionApplication::new(state.clone());
    app.open_workspace(f.path.clone(), &f.host.home.join("workspaces"))
        .unwrap();
    {
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        assert_eq!(store.root_path().canonicalize().unwrap(), f.root);
        assert!(store.read_session("a").is_some());
        assert!(!store.read_terminal_output("a", 10).is_empty());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        match removal {
            Removal::Forget => {
                app.forget_session("a").await.unwrap();
            }
            Removal::Expiry => {
                state.retention_config.write().await.applied = true;
                let archived = CREATED.parse::<DateTime<Utc>>().unwrap() + Duration::days(7);
                retention_cleanup_once(&state, archived).await;
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .organization
                    .set_favorited_at("b", CREATED, true, &archived.to_rfc3339())
                    .unwrap();
                retention_cleanup_once(&state, archived + Duration::days(30)).await;
            }
        }
    });
    let ws = state.workspace.lock().unwrap();
    let store = &ws.as_ref().unwrap().metadata;
    assert!(store.read_session("a").is_none());
    assert!(store.read_session("b").is_some());
    assert!(!f.root.join("events/a.terminal").try_exists().unwrap());
}

fn confirmed_restore(f: &Fixture, bundle: &Path) -> Outcome<()> {
    f.run(
        Request::Restore(f.path.clone(), bundle.to_owned(), None),
        CONFIRM_RESTORE,
    )
    .0
}

// Stand-in for an independent authority. Fixture history is known because
// we just created the backup ourselves. A seal alone says nothing about age.
// Real enrollment, authenticated generations and concurrent changes are
// outside this single-threaded experiment.
struct Witness {
    workspace: String,
    seal: String,
    erased_since_capture: bool,
}

impl Witness {
    fn capture(f: &Fixture, bundle: &Path) -> Self {
        let workspace = f.target().workspace;
        let checked = validate_workspace_backup(bundle, &workspace).unwrap();
        Self {
            workspace,
            seal: checked.seal_sha256,
            erased_since_capture: false,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Decision {
    Reject,
    Isolate,
    Restored,
}

fn reviewed_restore(f: &Fixture, bundle: &Path, witness: Option<&Witness>) -> Decision {
    let Some(witness) = witness else {
        return Decision::Isolate;
    };
    let workspace = f.path.to_str().unwrap();
    if workspace != witness.workspace {
        return Decision::Isolate;
    }
    let Ok(checked) = validate_workspace_backup(bundle, workspace) else {
        return Decision::Isolate;
    };
    if checked.seal_sha256 != witness.seal
        || checked.seal.purpose != BackupPurpose::RecoverableWorkspace
    {
        return Decision::Isolate;
    }
    if witness.erased_since_capture {
        return Decision::Reject;
    }
    confirmed_restore(f, bundle).unwrap();
    Decision::Restored
}

fn hold_clean_workspace(f: &Fixture) {
    std::fs::rename(&f.root, f.host.home.join("held")).unwrap();
    assert!(!f.root.try_exists().unwrap());
}

#[test]
fn stale_and_uncertain_backups_leave_present_and_missing_destinations_untouched() {
    for removal in [Removal::Forget, Removal::Expiry] {
        let mut f = Fixture::new(&[("a", "ended"), ("b", "ended")]);
        let bundle = backup(&f);
        let mut witness = Witness::capture(&f, &bundle);
        remove_target(&f, removal);
        witness.erased_since_capture = true;

        // Neither the replacement boundary nor the normal agent check may run.
        f.host.at = Box::new(|_| panic!("unexpected maintenance step"));
        f.host.agents = Box::new(|| panic!("reached restore"));
        for missing in [false, true] {
            if missing {
                hold_clean_workspace(&f);
            }
            let before = tree(&f.host.home);
            assert_eq!(
                reviewed_restore(&f, &bundle, Some(&witness)),
                Decision::Reject
            );
            assert_eq!(tree(&f.host.home), before);
            assert_eq!(reviewed_restore(&f, &bundle, None), Decision::Isolate);
            assert_eq!(tree(&f.host.home), before);
            assert_eq!(f.root.try_exists().unwrap(), !missing);
        }
    }
}

#[test]
fn a_decision_cannot_be_reused_for_another_backup_or_workspace() {
    let f = Fixture::new(&[("a", "ended"), ("b", "ended")]);
    let bundle = backup(&f);
    let mut witness = Witness::capture(&f, &bundle);
    let other = Fixture::new(&[("a", "ended")]);
    let other_bundle = backup(&other);
    let current = Witness::capture(&other, &other_bundle);
    remove_target(&f, Removal::Forget);
    witness.erased_since_capture = true;
    hold_clean_workspace(&other);
    assert_eq!(
        reviewed_restore(&other, &other_bundle, Some(&witness)),
        Decision::Isolate
    );
    // Change one binding at a time on an otherwise positive review.
    let wrong_workspace = Witness {
        workspace: witness.workspace,
        seal: current.seal.clone(),
        erased_since_capture: false,
    };
    assert_eq!(
        reviewed_restore(&other, &other_bundle, Some(&wrong_workspace)),
        Decision::Isolate
    );
    let wrong_seal = Witness {
        workspace: current.workspace.clone(),
        seal: witness.seal,
        erased_since_capture: false,
    };
    assert_eq!(
        reviewed_restore(&other, &other_bundle, Some(&wrong_seal)),
        Decision::Isolate
    );
    assert!(!other.root.try_exists().unwrap());

    assert_eq!(
        reviewed_restore(&other, &other_bundle, Some(&current)),
        Decision::Restored
    );
    let store = MetadataStore::new(&other.root);
    assert!(store.read_session("a").is_some());
    assert_eq!(
        std::fs::read(other.root.join("events/a.terminal")).unwrap(),
        b"output\r\n"
    );
}

#[test]
fn a_valid_old_backup_cannot_replace_a_missing_workspace_without_confirmation() {
    let f = Fixture::new(&[("a", "ended"), ("b", "ended")]);
    let bundle = backup(&f);
    remove_target(&f, Removal::Forget);
    hold_clean_workspace(&f);
    let held = tree(&f.host.home.join("held"));
    let (result, prompt) = f.run(
        Request::Restore(f.path.clone(), bundle, None),
        "agents stopped\n",
    );
    assert!(result.is_err());
    assert!(prompt.contains("Type \"restore\""));
    assert!(!f.root.join("sessions/a.json").try_exists().unwrap());
    assert!(!f.root.join("events/a.terminal").try_exists().unwrap());
    assert_eq!(tree(&f.host.home.join("held")), held);
}

#[test]
#[ignore = "release qualification only: live restore has no independent erasure witness yet (#2173)"]
fn missing_destination_must_not_revive_a_forgotten_session() {
    let f = Fixture::new(&[("a", "ended"), ("b", "ended")]);
    let bundle = backup(&f);
    remove_target(&f, Removal::Forget);
    hold_clean_workspace(&f);
    let result = confirmed_restore(&f, &bundle);
    assert!(
        !f.root.join("events/a.terminal").try_exists().unwrap(),
        "pre-erasure replay returned"
    );
    assert!(
        !f.root.join("sessions/a.json").try_exists().unwrap(),
        "pre-erasure session returned"
    );
    assert!(result.is_err());
    assert!(!f.root.try_exists().unwrap());
}
