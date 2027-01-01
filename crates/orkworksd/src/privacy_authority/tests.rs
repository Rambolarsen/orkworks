use super::*;

mod native_recovery;

pub(super) fn fixture() -> (tempfile::TempDir, Store, Binding, Binding) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    let a = binding("a", Purpose::Peon);
    let b = binding("b", Purpose::TaskmasterManual);
    (temp, store, a, b)
}

pub(super) fn binding(workspace: &str, purpose: Purpose) -> Binding {
    Binding {
        workspace: WorkspaceScope {
            canonical_path: std::env::temp_dir()
                .join(workspace)
                .to_str()
                .unwrap()
                .into(),
            directory_fingerprint: "a".repeat(64),
        },
        purpose,
        provider: "ollama".into(),
        transport_fingerprint: "b".repeat(64),
        model: "synthetic-model".into(),
        endpoint: Some("http://127.0.0.1:12345".into()),
        execution: Execution::Unknown,
        context: if purpose == Purpose::Peon {
            Context::PeonTerminal
        } else {
            Context::Workflow
        },
        exclusions: if purpose == Purpose::Peon {
            vec![]
        } else {
            vec!["private.md".into()]
        },
        disclosure_version: 1,
    }
}

#[test]
fn missing_store_denies_and_scoped_grants_require_exact_binding() {
    let (_temp, store, a, b) = fixture();
    assert_eq!(store.inspect().unwrap().revision, None);
    assert_eq!(store.capture(&a), Ok(None));
    let first = store.approve(None, a.clone()).unwrap();
    let grant = store.capture(&a).unwrap().unwrap();
    let mut changed = a.clone();
    changed.model = "changed".into();
    assert_eq!(store.capture(&changed), Ok(None));
    assert_eq!(
        store.with_admission(&changed, grant, || panic!("changed route")),
        Ok(None::<()>)
    );
    assert_eq!(store.capture(&b), Ok(None));
    assert_eq!(store.with_admission(&a, grant, || 7), Ok(Some(7)));
    assert_eq!(store.approve(None, b.clone()), Err(Error::Conflict));
    let second = store.approve(first.revision, b.clone()).unwrap();
    let revised = store
        .revoke(second.revision, &a.workspace, a.purpose)
        .unwrap();
    assert_eq!(
        store.with_admission(&a, grant, || panic!("revoked grant")),
        Ok(None::<()>)
    );
    assert!(store.capture(&b).unwrap().is_some());
    let empty = store.revoke_all(revised.revision).unwrap();
    assert_ne!(empty.revision, revised.revision);
    assert!(empty.grants.is_empty());
    assert_eq!(store.capture(&b), Ok(None));
}

#[test]
fn revoke_and_regrant_same_binding_never_revives_a_prepared_attempt() {
    let (_temp, store, a, _) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let old = store.capture(&a).unwrap().unwrap();
    let empty = store.revoke_all(first.revision).unwrap();
    store.approve(empty.revision, a.clone()).unwrap();
    let current = store.capture(&a).unwrap().unwrap();
    assert_ne!(old, current);
    assert_eq!(
        store.with_admission(&a, old, || panic!("stale attempt")),
        Ok(None::<()>)
    );
    assert_eq!(store.with_admission(&a, current, || 7), Ok(Some(7)));
}

#[test]
fn independent_instances_observe_current_revision_and_ignore_backups() {
    let (temp, store, a, _) = fixture();
    let other = Store::new(temp.path().to_path_buf());
    let initial = store.approve(None, a.clone()).unwrap();
    let retained = std::fs::read(store.document_path()).unwrap();
    assert!(other.capture(&a).unwrap().is_some());
    let revoked = store.revoke_all(initial.revision).unwrap();
    std::fs::write(
        store.document_path().with_extension("json.backup"),
        retained,
    )
    .unwrap();
    assert_eq!(other.inspect().unwrap().revision, revoked.revision);
    assert_eq!(other.capture(&a), Ok(None));
    assert_eq!(other.approve(initial.revision, a), Err(Error::Conflict));
}

#[test]
fn corrupt_duplicate_and_oversized_documents_fail_closed() {
    let (_temp, store, a, _) = fixture();
    store.approve(None, a.clone()).unwrap();
    let original = std::fs::read(store.document_path()).unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let grant = doc["grants"][0].clone();
    doc["grants"].as_array_mut().unwrap().push(grant);
    for bytes in [
        b"{".to_vec(),
        serde_json::to_vec(&doc).unwrap(),
        vec![b' '; MAX_BYTES + 1],
    ] {
        std::fs::write(store.document_path(), bytes).unwrap();
        assert!(store.inspect().is_err());
        assert!(store.capture(&a).is_err());
    }
}

#[test]
fn interrupted_publication_blocks_all_instances_until_explicit_reset() {
    let (temp, store, a, _) = fixture();
    let initial = store.approve(None, a.clone()).unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let pending = uuid::Uuid::new_v4();
    store.simulate_pending(pending).unwrap();
    assert_eq!(other.inspect(), Err(Error::RecoveryRequired(pending)));
    assert_eq!(other.capture(&a), Err(Error::RecoveryRequired(pending)));
    assert_eq!(
        other.approve(initial.revision, a.clone()),
        Err(Error::RecoveryRequired(pending))
    );
    assert_eq!(
        other.recover_empty(uuid::Uuid::new_v4()),
        Err(Error::Conflict)
    );
    let reset = other.recover_empty(pending).unwrap();
    assert!(reset.grants.is_empty());
    assert_ne!(reset.revision, initial.revision);
    assert_eq!(store.capture(&a), Ok(None));
}

#[test]
fn admission_serializes_with_revocation_and_failed_revocation_fences_its_owner() {
    let (temp, store, a, _) = fixture();
    let initial = store.approve(None, a.clone()).unwrap();
    let grant = store.capture(&a).unwrap().unwrap();
    let other = Store::new(temp.path().to_path_buf());
    assert_eq!(
        store.with_admission(&a, grant, || {
            // A separate owner cannot commit while the start callback is held.
            assert_eq!(other.revoke_all(initial.revision), Err(Error::Unavailable));
            1
        }),
        Ok(Some(1))
    );
    assert_eq!(other.capture(&a), Err(Error::Unavailable));
    other.revoke_all(initial.revision).unwrap();
    assert_eq!(store.capture(&a), Ok(None));
}

#[test]
fn captured_workspace_identity_rejects_replacement_and_foreign_origin() {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    let metadata = temp.path().join("metadata");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&metadata).unwrap();
    let identity = WorkspaceIdentity::resolve(&workspace).unwrap();
    crate::workspace_runtime::write_origin_file_if_absent(&metadata, identity.canonical_path());
    let before = WorkspaceScope::capture(&identity, &metadata).unwrap();
    let reopened = WorkspaceIdentity::resolve(&workspace).unwrap();
    assert_eq!(
        before,
        WorkspaceScope::capture(&reopened, &metadata).unwrap()
    );
    assert!(WorkspaceScope::capture(&identity, temp.path()).is_err());
    std::fs::rename(&workspace, temp.path().join("old")).unwrap();
    std::fs::create_dir(&workspace).unwrap();
    assert!(WorkspaceScope::capture(&identity, &metadata).is_err());
    let replacement = WorkspaceIdentity::resolve(&workspace).unwrap();
    assert_ne!(
        before,
        WorkspaceScope::capture(&replacement, &metadata).unwrap()
    );
}

#[test]
fn invalid_route_and_secret_bearing_endpoint_are_rejected() {
    let (_temp, store, mut a, _) = fixture();
    a.endpoint = Some("https://user:password@example.invalid/".into());
    assert_eq!(store.approve(None, a.clone()), Err(Error::Invalid));
    a.endpoint = Some("https://example.invalid/?key=synthetic".into());
    assert_eq!(store.approve(None, a), Err(Error::Invalid));
    assert!(store.inspect().unwrap().grants.is_empty());
}

#[cfg(unix)]
#[test]
fn private_files_reject_links_and_failed_publication_recovers_as_denial() {
    use std::os::unix::fs::{symlink, MetadataExt};
    let (temp, store, a, _) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    assert_eq!(
        std::fs::metadata(store.document_path()).unwrap().mode() & 0o077,
        0
    );
    let failure = store
        .document_path()
        .with_file_name("authority.json.write-blocked");
    std::fs::create_dir(&failure).unwrap();
    assert_eq!(store.revoke_all(first.revision), Err(Error::Unavailable));
    let other = Store::new(temp.path().to_path_buf());
    let Err(Error::RecoveryRequired(pending)) = other.inspect() else {
        panic!("interruption marker missing")
    };
    assert!(other.capture(&a).is_err());
    std::fs::remove_dir(failure).unwrap();
    other.recover_empty(pending).unwrap();
    assert_eq!(other.capture(&a), Ok(None));
    let saved = temp.path().join("saved.json");
    std::fs::rename(store.document_path(), &saved).unwrap();
    symlink(&saved, store.document_path()).unwrap();
    assert!(other.inspect().is_err());
}

#[test]
fn failed_scoped_revocation_cannot_be_cleared_by_an_unrelated_edit() {
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let both = store.approve(first.revision, b.clone()).unwrap();
    let grant = store.capture(&a).unwrap().unwrap();
    let other = Store::new(temp.path().to_path_buf());
    assert_eq!(
        store.with_admission(&a, grant, || {
            assert_eq!(
                other.revoke(both.revision, &a.workspace, a.purpose),
                Err(Error::Unavailable)
            );
            assert!(other.locally_denied());
            1
        }),
        Ok(Some(1))
    );
    assert_eq!(
        other.approve(both.revision, b.clone()),
        Err(Error::Unavailable)
    );
    assert_eq!(other.capture(&a), Err(Error::Unavailable));
    other
        .revoke(both.revision, &a.workspace, a.purpose)
        .unwrap();
    assert_eq!(other.capture(&a), Ok(None));
    assert!(other.capture(&b).unwrap().is_some());
}

#[test]
fn malformed_state_has_revision_checked_deny_all_recovery() {
    let (_temp, store, a, _) = fixture();
    store.approve(None, a.clone()).unwrap();
    std::fs::write(store.document_path(), b"{bad").unwrap();
    let token = store.inspect_corruption().unwrap();
    std::fs::write(store.document_path(), b"{different").unwrap();
    assert_eq!(store.recover_corrupt(token), Err(Error::Conflict));
    let token = store.inspect_corruption().unwrap();
    let empty = store.recover_corrupt(token).unwrap();
    assert!(empty.grants.is_empty());
    assert_eq!(store.capture(&a), Ok(None));
    store.approve(empty.revision, a.clone()).unwrap();
    assert_eq!(store.recover_corrupt(token), Err(Error::Conflict));
    std::fs::write(store.root.join(PENDING), b"malformed marker").unwrap();
    assert!(store.capture(&a).is_err());
    let token = store.inspect_corruption().unwrap();
    assert!(store.recover_corrupt(token).unwrap().grants.is_empty());
}

#[test]
#[ignore = "child only: launched with a disposable authority root by cross_process_lock_and_recovery"]
fn cross_process_probe() {
    let root = std::env::var_os("ORKWORKS_PRIVACY_TEST_ROOT").expect("fixture root");
    let expected = std::env::var("ORKWORKS_PRIVACY_TEST_EXPECT").expect("fixture expectation");
    let store = Store::new(root.into());
    let binding = binding("a", Purpose::Peon);
    match expected.as_str() {
        "grant" => assert!(store.capture(&binding).unwrap().is_some()),
        "busy" => assert_eq!(store.capture(&binding), Err(Error::Unavailable)),
        "pending" => assert!(matches!(
            store.capture(&binding),
            Err(Error::RecoveryRequired(_))
        )),
        "empty" => assert_eq!(store.capture(&binding), Ok(None)),
        _ => panic!("unknown fixture expectation"),
    }
}

#[test]
fn brief_lock_overlap_waits_and_lasting_contention_is_refused() {
    use std::time::{Duration, Instant};
    let (_temp, store, a, _) = fixture();
    store.approve(None, a.clone()).unwrap();

    let held = store.owner().unwrap();
    let started = Instant::now();
    assert_eq!(store.capture(&a), Err(Error::Unavailable));
    assert!(
        started.elapsed() >= storage::LOCK_WAIT,
        "a contended check must wait before it is refused"
    );

    // The long limit keeps a slow machine from turning the overlap into a refusal.
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
        });
        assert!(storage::Owner::acquire_within(&store.root, Duration::from_secs(30)).is_ok());
    });
    assert!(store.capture(&a).unwrap().is_some());
}

#[test]
fn cross_process_lock_and_recovery() {
    let (temp, store, a, _) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let grant = store.capture(&a).unwrap().unwrap();
    let child = |expected: &str| {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "privacy_authority::tests::cross_process_probe",
                "--ignored",
            ])
            .env("ORKWORKS_PRIVACY_TEST_ROOT", temp.path())
            .env("ORKWORKS_PRIVACY_TEST_EXPECT", expected)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "child fixture failed: {}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
    };
    child("grant");
    assert_eq!(
        store.with_admission(&a, grant, || {
            child("busy");
            1
        }),
        Ok(Some(1))
    );
    let pending = Uuid::new_v4();
    store.simulate_pending(pending).unwrap();
    child("pending");
    let empty = store.recover_empty(pending).unwrap();
    assert_ne!(first.revision, empty.revision);
    child("empty");
}

#[test]
fn stale_revocation_keeps_local_denial_until_matching_retry() {
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let captured = store.capture(&a).unwrap().unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let changed = other.approve(first.revision, b.clone()).unwrap();
    assert_eq!(
        store.revoke(first.revision, &a.workspace, a.purpose),
        Err(Error::Conflict)
    );
    assert_eq!(
        store.with_admission(&a, captured, || panic!("unresolved denial")),
        Err(Error::Unavailable)
    );
    assert_eq!(
        store.approve(changed.revision, b.clone()),
        Err(Error::Unavailable)
    );
    store
        .revoke(changed.revision, &a.workspace, a.purpose)
        .unwrap();
    assert_eq!(store.capture(&a), Ok(None));
    assert!(store.capture(&b).unwrap().is_some());
}

#[test]
fn failed_global_denial_supersedes_earlier_scoped_failure() {
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let both = other.approve(first.revision, b.clone()).unwrap();
    assert_eq!(
        store.revoke(first.revision, &a.workspace, a.purpose),
        Err(Error::Conflict)
    );
    assert_eq!(store.revoke_all(first.revision), Err(Error::Conflict));
    assert_eq!(
        store.revoke(both.revision, &a.workspace, a.purpose),
        Err(Error::Unavailable)
    );
    assert_eq!(store.capture(&b), Err(Error::Unavailable));
    store.revoke_all(both.revision).unwrap();
    assert_eq!(store.capture(&a), Ok(None));
    assert_eq!(store.capture(&b), Ok(None));
}

#[test]
fn multiple_failed_scoped_denials_require_explicit_global_retry() {
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let both = other.approve(first.revision, b.clone()).unwrap();
    assert_eq!(
        store.revoke(first.revision, &a.workspace, a.purpose),
        Err(Error::Conflict)
    );
    assert_eq!(
        store.revoke(both.revision, &b.workspace, b.purpose),
        Err(Error::Unavailable)
    );
    assert_eq!(
        store.revoke(both.revision, &a.workspace, a.purpose),
        Err(Error::Unavailable)
    );
    assert_eq!(store.capture(&b), Err(Error::Unavailable));
    store.revoke_all(both.revision).unwrap();
    assert_eq!(store.capture(&a), Ok(None));
    assert_eq!(store.capture(&b), Ok(None));
}

#[test]
fn failed_explicit_recovery_supersedes_scoped_failure() {
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let both = other.approve(first.revision, b.clone()).unwrap();
    assert_eq!(
        store.revoke(first.revision, &a.workspace, a.purpose),
        Err(Error::Conflict)
    );
    assert_eq!(store.recover_empty(Uuid::new_v4()), Err(Error::Conflict));
    assert_eq!(
        store.revoke(both.revision, &a.workspace, a.purpose),
        Err(Error::Unavailable)
    );
    store.revoke_all(both.revision).unwrap();
    assert_eq!(store.capture(&b), Ok(None));
}

#[tokio::test]
async fn management_route_requires_desktop_and_removes_exact_grant() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::{json, Value};
    use std::sync::Arc;
    use tower::ServiceExt;
    let _token = crate::test_support::open_plan_token::set("privacy-test-token").await;
    let (temp, store, a, b) = fixture();
    let first = store.approve(None, a.clone()).unwrap();
    let both = store.approve(first.revision, b.clone()).unwrap();
    let store = Arc::new(store);
    let mut state = crate::test_support::test_app_state_with_workspace(temp.path());
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());
    let router = crate::build_router_with_access(
        state,
        crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
    );
    let send =
        |method: &'static str, credential: Option<(&'static str, &'static str)>, body: Value| {
            let router = router.clone();
            async move {
                let mut req = Request::builder()
                    .method(method)
                    .uri("/settings/privacy/authority");
                if let Some((name, value)) = credential {
                    req = req.header(name, value);
                }
                let response = router
                    .oneshot(req.body(Body::from(body.to_string())).unwrap())
                    .await
                    .unwrap();
                let status = response.status();
                let bytes = to_bytes(response.into_body(), MAX_BYTES * 2).await.unwrap();
                (
                    status,
                    serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
                )
            }
        };
    let desktop = Some(("x-orkworks-open-plan-token", "privacy-test-token"));
    let renderer = Some(("x-orkworks-renderer-token", "renderer-token"));
    let request = json!({"action":"revokeGrant", "expectedRevision":both.revision, "grantRevision":both.grants[0].revision});
    let session = "privacy-management-test-session";
    crate::runtime::terminal_runtime::set_workflow_report_token(
        session,
        "privacy-management-report-token".into(),
    );
    for credential in [
        None,
        renderer,
        Some(("authorization", "Bearer privacy-management-report-token")),
    ] {
        assert_eq!(
            send("GET", credential, Value::Null).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            send("POST", credential, request.clone()).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    crate::runtime::terminal_runtime::clear_workflow_report_token(session);
    for method in ["GET", "POST"] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/settings/privacy/authority")
                    .header("x-orkworks-open-plan-token", "privacy-test-token")
                    .header("origin", "https://foreign.example")
                    .body(Body::from(request.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    let cache_response = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/settings/privacy/authority")
                .header("x-orkworks-open-plan-token", "privacy-test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cache_response.headers()["cache-control"], "no-store");
    assert_eq!(store.inspect().unwrap(), both);
    let independent = Store::new(temp.path().to_path_buf());
    assert!(independent.capture(&a).unwrap().is_some());
    let (status, view) = send("GET", desktop, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["dispatchIntegration"], "active");
    assert_eq!(view["grants"].as_array().unwrap().len(), 2);
    assert!(!view.to_string().contains("fingerprint"));
    assert!(!view.to_string().contains(&"a".repeat(64)));
    assert_eq!(
        send("POST", desktop, json!({"action":"approve"})).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send("POST", desktop, json!({"action":"revokeAll"})).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut wrong = request.clone();
    wrong["workspace"] = json!("/arbitrary");
    assert_eq!(
        send("POST", desktop, wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, revised) = send("POST", desktop, request.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revised["grants"].as_array().unwrap().len(), 1);
    assert_eq!(store.capture(&a), Ok(None));
    assert!(store.capture(&b).unwrap().is_some());
    assert_eq!(independent.capture(&a), Ok(None));
    assert!(independent.capture(&b).unwrap().is_some());
    assert_eq!(send("POST", desktop, request).await.0, StatusCode::CONFLICT);
    assert_eq!(store.capture(&b), Err(Error::Unavailable));
    assert_eq!(
        send("GET", desktop, Value::Null).await.1["locallyDenied"],
        true
    );
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"revokeAll","expectedRevision":revised["revision"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(store.capture(&b), Ok(None));
    let empty = store.inspect().unwrap();
    let one = store.approve(empty.revision, a.clone()).unwrap();
    let both = store.approve(one.revision, b.clone()).unwrap();
    let request = json!({"action":"revokePeon","expectedRevision":both.revision});
    assert_eq!(
        send("POST", renderer, request.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send("POST", desktop, json!({"action":"revokePeon"}))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(send("POST", desktop, json!({"action":"revokePeon","expectedRevision":both.revision,"purpose":"taskmaster_manual"})).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"revokePeon","expectedRevision":one.revision})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert!(store.locally_denied());
    assert_eq!(send("POST", desktop, request).await.0, StatusCode::OK);
    assert_eq!(independent.capture(&a), Ok(None));
    assert!(independent.capture(&b).unwrap().is_some());
    let pending = Uuid::new_v4();
    store.simulate_pending(pending).unwrap();
    let (status, view) = send("GET", desktop, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["state"], "recovery-required");
    assert_eq!(view["pendingId"], pending.to_string());
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"recoverPending","pendingId":Uuid::new_v4().to_string()})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"recoverPending","pendingId":view["pendingId"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    std::fs::write(store.document_path(), b"{malformed").unwrap();
    let (status, view) = send("GET", desktop, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["state"], "corrupt");
    assert!(!view.to_string().contains("malformed"));
    std::fs::write(store.document_path(), b"{other").unwrap();
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"recoverCorrupt","recoveryToken":view["recoveryToken"]})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (_, fresh) = send("GET", desktop, Value::Null).await;
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"recoverCorrupt","recoveryToken":fresh["recoveryToken"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(store.inspect().unwrap().grants.is_empty());

    // A bounded malformed marker is recoverable even when longer than a UUID.
    std::fs::write(store.root.join(PENDING), [b'x'; 37]).unwrap();
    let (status, view) = send("GET", desktop, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["state"], "corrupt");
    assert_eq!(
        send(
            "POST",
            desktop,
            json!({"action":"recoverCorrupt","recoveryToken":view["recoveryToken"]})
        )
        .await
        .0,
        StatusCode::OK
    );
    std::fs::write(store.root.join(PENDING), vec![b'x'; MAX_BYTES + 1]).unwrap();
    let (status, view) = send("GET", desktop, Value::Null).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(view.get("recoveryToken").is_none());
}

const PRIVACY_CHILD_HOME_PREFIX: &str = "orkworks-privacy-home-";
const PRIVACY_CHILD_HOME_RESTORED: &str = "privacy authority child home restored";

fn privacy_child_synthetic_home(gate_env: &str) -> PathBuf {
    assert_eq!(std::env::var(gate_env).as_deref(), Ok("1"));
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
    assert!(home
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(PRIVACY_CHILD_HOME_PREFIX));
    // Poison only this dedicated child's guard to prove the fixture neither
    // reacquires FakeHome nor relies on mutating a shared test-runner HOME.
    let unrelated = tempfile::tempdir().unwrap();
    let failure = std::panic::catch_unwind(|| {
        let _home = crate::test_support::FakeHome::set(unrelated.path());
        panic!("intentional unrelated privacy authority fixture failure");
    });
    assert_eq!(
        failure.unwrap_err().downcast_ref::<&str>().copied(),
        Some("intentional unrelated privacy authority fixture failure")
    );
    assert_eq!(std::env::var_os("HOME").as_deref(), Some(home.as_os_str()));
    println!("{PRIVACY_CHILD_HOME_RESTORED}");
    home
}

fn run_privacy_authority_child(child_test: &str, gate_env: &str, label: &str) {
    let home = tempfile::Builder::new()
        .prefix(PRIVACY_CHILD_HOME_PREFIX)
        .tempdir()
        .unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", child_test, "--ignored", "--nocapture"]);
    for key in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ] {
        child.env_remove(key);
    }
    child.env("HOME", home.path()).env(gate_env, "1");
    #[cfg(windows)]
    child
        .env("USERPROFILE", home.path())
        .env("APPDATA", home.path().join("appdata"))
        .env("LOCALAPPDATA", home.path().join("localappdata"))
        .env_remove("HOMEDRIVE")
        .env_remove("HOMEPATH");
    let result = child.output().unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        result.status.success(),
        "{label} failed: stdout={stdout} stderr={stderr}",
    );
    assert!(stdout.contains("1 passed"), "{label} missing pass marker");
    assert!(
        stdout.contains(PRIVACY_CHILD_HOME_RESTORED),
        "{label} missing home-restore negative control"
    );
    assert!(
        !stderr.contains("PoisonError"),
        "{label} observed FakeHome lock poison cascade: {stderr}"
    );
}

#[test]
#[ignore = "child only: synthetic home and proxy-free no-send route construction"]
fn adopted_peon_route_child() {
    let home = privacy_child_synthetic_home("ORKWORKS_PEON_ROUTE_TEST");
    use crate::providers::{
        PeonAppliedState, PeonSelection, ProviderCapacityState, ProviderSettingsEntry,
        ProviderSettingsPayload,
    };
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    {
        let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
        let store = std::sync::Arc::new(Store::new(home.clone()));
        std::sync::Arc::get_mut(&mut state)
            .unwrap()
            .providers
            .set_privacy_authority_for_tests(store.clone());
        let selection = PeonSelection {
            provider: "ollama".into(),
            model: "synthetic-model".into(),
            reasoning_effort: None,
            ollama_base_url: Some("http://127.0.0.1:11434".into()),
        };
        let mut settings = ProviderSettingsPayload {
            revision: 7,
            peon_selection: Some(selection.clone()),
            ..Default::default()
        };
        state.providers.apply_settings(settings.clone());
        let applied = PeonAppliedState {
            provider: Some(selection.provider.clone()),
            model: Some(selection.model.clone()),
            ollama_base_url: selection.ollama_base_url.clone(),
            connection_revision: 3,
            ..Default::default()
        };
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());
        assert!(matches!(
            peon_route::PreparedPeonRoute::capture(&state),
            Err(Error::Unavailable)
        ));
        let adopt = |path: &Path| {
            #[cfg(unix)]
            crate::session_application::SessionApplication::new(state.clone())
                .open_workspace(path.to_path_buf(), &home.join(".orkworks/workspaces"))
                .unwrap();
            #[cfg(windows)]
            {
                // Windows dirs::home_dir uses a known-folder API, not HOME.
                // Retain the exact native object with a separate fixture-only
                // metadata root, never the actual profile or a root inside
                // the directory that we intentionally replace below.
                let identity = std::sync::Arc::new(WorkspaceIdentity::resolve(path).unwrap());
                let canonical = identity.canonical_path().to_path_buf();
                let metadata_root = home.join(Uuid::new_v4().to_string());
                std::fs::create_dir(&metadata_root).unwrap();
                crate::workspace_runtime::write_origin_file_if_absent(&metadata_root, &canonical);
                *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
                    adopted_identity: Some(identity),
                    evaluation_revocation: None,
                    path: canonical,
                    metadata: crate::metadata::MetadataStore::new(&metadata_root),
                    workflow_observations:
                        crate::workflow_observations::WorkflowObservationStore::open(
                            metadata_root.clone(),
                        )
                        .unwrap(),
                    recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                        metadata_root,
                    )
                    .unwrap(),
                    lease: None,
                });
            }
        };
        adopt(&workspace);
        let route = peon_route::PreparedPeonRoute::capture(&state).unwrap();
        assert_eq!(
            route.workspace_scope().canonical_path(),
            std::fs::canonicalize(&workspace).unwrap().to_str().unwrap()
        );
        assert_eq!(route.model(), "synthetic-model");
        assert_eq!(route.endpoint(), Some("http://127.0.0.1:11434"));
        assert_eq!(route.execution(), Execution::Unknown);
        assert_eq!(route.transport_fingerprint().len(), 64);
        assert_eq!(route.revalidate(&state), Ok(()));
        // The preview is a read-only, fixed desktop-main API. The in-process
        // router exercises the actual authorization layer without any socket
        // or provider call.
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
            use axum::{body::{Body, to_bytes}, http::{Request, StatusCode}};
            use tower::ServiceExt;
            let _token = crate::test_support::open_plan_token::set("peon-disclosure-test-token").await;
            let router = crate::build_router_with_access(state.clone(), crate::http::api_auth::ApiAccess::enforced("renderer-token".into()));
            let session = "peon-disclosure-test-session";
            crate::runtime::terminal_runtime::set_workflow_report_token(session, "peon-disclosure-report-token".into());
            for credential in [None, Some(("x-orkworks-renderer-token", "renderer-token")), Some(("authorization", "Bearer peon-disclosure-report-token"))] {
                let mut request = Request::builder().uri("/settings/privacy/peon-disclosure");
                if let Some((name,value)) = credential { request = request.header(name,value); }
                assert_eq!(router.clone().oneshot(request.body(Body::empty()).unwrap()).await.unwrap().status(), StatusCode::UNAUTHORIZED);
            }
            crate::runtime::terminal_runtime::clear_workflow_report_token(session);
            let request = |origin: Option<&str>| {
                let mut request = Request::builder().uri("/settings/privacy/peon-disclosure").header("x-orkworks-open-plan-token", "peon-disclosure-test-token");
                if let Some(origin) = origin { request = request.header("origin", origin); }
                request.body(Body::empty()).unwrap()
            };
            assert_eq!(router.clone().oneshot(request(Some("https://foreign.example"))).await.unwrap().status(), StatusCode::FORBIDDEN);
            let rejected = router.clone().oneshot(Request::builder().method("POST").uri("/settings/privacy/peon-disclosure").header("x-orkworks-open-plan-token", "peon-disclosure-test-token").body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(rejected.status(), StatusCode::METHOD_NOT_ALLOWED);
            let response = router.clone().oneshot(request(None)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let bytes = to_bytes(response.into_body(), 16 * 1024).await.unwrap();
            let preview: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(preview["state"], "preview-only");
            assert_eq!(preview["dispatchIntegration"], "active");
            assert_eq!(preview["workspace"], route.workspace_scope().canonical_path());
            assert_eq!(preview["model"], "synthetic-model");
            assert_eq!(preview["endpoint"], "http://127.0.0.1:11434");
            assert_eq!(preview["execution"], "unknown");
            assert_eq!(preview["purpose"], "peon");
            assert_eq!(preview["context"], "peon_terminal");
            assert_eq!(preview["automatic"], true);
            assert_eq!(preview["disclosureVersion"], 1);
            assert_eq!(preview["contextLimits"], serde_json::json!({"outputPrefixMaxScalars":4096,"titleInstructionPrefixMaxScalars":4096,"titleRecentOutputSuffixMaxScalars":4096,"derivedPrReferenceMaxCount":32,"derivedPrReferenceMaxDigits":20,"derivedPrReferenceSource":{"outputAndFinalScan":"full-available-terminal-output","title":"full-user-instruction"},"titleIncludesContextualRefinementFlag":true}));
            assert_eq!(preview["terminalMayContainPrivateContent"], true);
            assert!(preview.get("grantRevision").is_none() && preview.get("approvalToken").is_none());
            assert!(!preview.to_string().contains("fingerprint"));
            let fields = preview.as_object().unwrap().keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>();
            assert_eq!(preview["authorization"], "missing");
            assert_eq!(fields, std::collections::BTreeSet::from(["authorization", "state", "dispatchIntegration", "workspace", "purpose", "provider", "model", "endpoint", "execution", "automatic", "context", "disclosureVersion", "terminalMayContainPrivateContent", "contextLimits"]));
            state.providers.set_peon_applied_for_privacy_tests(PeonAppliedState::default());
            let unavailable = router.oneshot(request(None)).await.unwrap();
            assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
            state.providers.set_peon_applied_for_privacy_tests(applied.clone());
        });
        assert!(store.inspect().unwrap().grants.is_empty());
        let mut changed = applied.clone();
        changed.model = Some("another-model".into());
        changed.connection_revision += 1;
        state.providers.set_peon_applied_for_privacy_tests(changed);
        assert!(route.revalidate(&state).is_err());
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());
        let mut absent = applied.clone();
        absent.ollama_base_url = None;
        state.providers.set_peon_applied_for_privacy_tests(absent);
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());
        let mut changed_origin = applied.clone();
        changed_origin.ollama_base_url = Some("http://127.0.0.1:11435".into());
        state
            .providers
            .set_peon_applied_for_privacy_tests(changed_origin);
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        let mut zero_revision = applied.clone();
        zero_revision.connection_revision = 0;
        state
            .providers
            .set_peon_applied_for_privacy_tests(zero_revision);
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        let mut effort = applied.clone();
        effort.reasoning_effort = Some("unsupported".into());
        let mut effort_settings = settings.clone();
        effort_settings
            .peon_selection
            .as_mut()
            .unwrap()
            .reasoning_effort = effort.reasoning_effort.clone();
        state.providers.apply_settings(effort_settings);
        state.providers.set_peon_applied_for_privacy_tests(effort);
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());
        for (enabled, capacity) in [
            (false, ProviderCapacityState::Healthy),
            (true, ProviderCapacityState::Capped),
        ] {
            let mut disabled = settings.clone();
            disabled.providers = vec![ProviderSettingsEntry {
                id: "ollama".into(),
                enabled,
                fallback_order: 0,
                model: None,
                default_state: capacity,
                override_state: None,
            }];
            state.providers.apply_settings(disabled);
            assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        }
        let mut cleared = settings.clone();
        cleared.peon_selection = None;
        state.providers.apply_settings(cleared);
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        settings.revision += 1;
        state.providers.apply_settings(settings.clone());
        assert_eq!(route.revalidate(&state), Err(Error::Conflict));
        let route = peon_route::PreparedPeonRoute::capture(&state).unwrap();
        adopt(&workspace);
        assert_eq!(route.revalidate(&state), Err(Error::Conflict));
        let route = peon_route::PreparedPeonRoute::capture(&state).unwrap();
        let other = temp.path().join("other-workspace");
        std::fs::create_dir(&other).unwrap();
        adopt(&other);
        assert_eq!(route.revalidate(&state), Err(Error::Conflict));
        adopt(&workspace);
        let route = peon_route::PreparedPeonRoute::capture(&state).unwrap();
        let moved = temp.path().join("retired-workspace");
        std::fs::rename(&workspace, &moved).unwrap();
        std::fs::create_dir(&workspace).unwrap();
        assert!(route.revalidate(&state).is_err());
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        adopt(&workspace);
        let replacement = peon_route::PreparedPeonRoute::capture(&state).unwrap();
        assert_ne!(route.workspace_scope(), replacement.workspace_scope());
        let origin = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .root_path()
            .join("origin.json");
        std::fs::write(
            &origin,
            serde_json::to_vec(&crate::workspace_runtime::WorkspaceOrigin {
                canonical_path: moved,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(replacement.revalidate(&state).is_err());
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
        std::fs::remove_file(origin).unwrap();
        assert!(replacement.revalidate(&state).is_err());
        assert!(peon_route::PreparedPeonRoute::capture(&state).is_err());
    }
}

#[test]
fn adopted_peon_route_revalidates_workspace_and_applied_selection() {
    run_privacy_authority_child(
        "privacy_authority::tests::adopted_peon_route_child",
        "ORKWORKS_PEON_ROUTE_TEST",
        "synthetic adopted-route child",
    );
}

#[test]
fn purpose_wide_revocation_preserves_other_purposes_and_cannot_revive_old_attempts() {
    let (temp, store, a, b) = fixture();
    let second_peon = binding("b", Purpose::Peon);
    let background = binding("a", Purpose::TaskmasterBackground);
    let one = store.approve(None, a.clone()).unwrap();
    let two = store.approve(one.revision, second_peon.clone()).unwrap();
    let three = store.approve(two.revision, b.clone()).unwrap();
    let four = store.approve(three.revision, background.clone()).unwrap();
    let old = store.capture(&a).unwrap().unwrap();
    let manual = store.capture(&b).unwrap().unwrap();
    let auto = store.capture(&background).unwrap().unwrap();
    let revised = store.revoke_purpose(four.revision, Purpose::Peon).unwrap();
    assert_ne!(revised.revision, four.revision);
    assert_eq!(revised.grants.len(), 2);
    let other = Store::new(temp.path().to_path_buf());
    assert_eq!(other.capture(&a), Ok(None));
    assert_eq!(other.capture(&second_peon), Ok(None));
    assert_eq!(other.capture(&b), Ok(Some(manual)));
    assert_eq!(other.capture(&background), Ok(Some(auto)));
    store.approve(revised.revision, a.clone()).unwrap();
    assert_ne!(other.capture(&a).unwrap().unwrap(), old);
    assert_eq!(
        other.with_admission(&a, old, || panic!("stale Peon attempt")),
        Ok(None::<()>)
    );
}

#[test]
fn failed_purpose_revocation_requires_matching_retry_or_global_denial() {
    let (temp, store, a, b) = fixture();
    let one = store.approve(None, a.clone()).unwrap();
    let other = Store::new(temp.path().to_path_buf());
    let both = other.approve(one.revision, b.clone()).unwrap();
    assert_eq!(
        store.revoke_purpose(one.revision, Purpose::Peon),
        Err(Error::Conflict)
    );
    assert!(store.locally_denied());
    assert_eq!(store.capture(&a), Err(Error::Unavailable));
    assert_eq!(
        store.approve(both.revision, b.clone()),
        Err(Error::Unavailable)
    );
    let revised = store.revoke_purpose(both.revision, Purpose::Peon).unwrap();
    assert_eq!(store.capture(&a), Ok(None));
    assert!(store.capture(&b).unwrap().is_some());
    let restored = store.approve(revised.revision, a.clone()).unwrap();
    assert_eq!(
        store.revoke_purpose(revised.revision, Purpose::Peon),
        Err(Error::Conflict)
    );
    assert_eq!(
        store.revoke_purpose(restored.revision, Purpose::TaskmasterManual),
        Err(Error::Unavailable)
    );
    assert_eq!(
        store.revoke_purpose(restored.revision, Purpose::Peon),
        Err(Error::Unavailable)
    );
    store.revoke_all(restored.revision).unwrap();
    assert_eq!(other.capture(&a), Ok(None));
    assert_eq!(other.capture(&b), Ok(None));
}

#[test]
fn purpose_revocation_on_missing_store_publishes_empty_revision() {
    let (_temp, store, a, _) = fixture();
    let empty = store.revoke_purpose(None, Purpose::Peon).unwrap();
    assert!(empty.revision.is_some());
    assert!(empty.grants.is_empty());
    assert_eq!(store.capture(&a), Ok(None));
    assert_eq!(store.approve(None, a), Err(Error::Conflict));
}

#[test]
fn changed_saved_peon_selection_revokes_before_publication() {
    use crate::providers::{
        PeonSelection, ProviderCapacityState, ProviderManager, ProviderSettingsEntry,
        ProviderSettingsPayload,
    };
    let (temp, store, peon, manual) = fixture();
    let first = store.approve(None, peon.clone()).unwrap();
    let both = store.approve(first.revision, manual.clone()).unwrap();
    let store = std::sync::Arc::new(store);
    let mut manager = ProviderManager::new();
    manager.set_privacy_authority_for_tests(store.clone());
    let mut settings = ProviderSettingsPayload {
        revision: 1,
        peon_selection: Some(PeonSelection {
            provider: "ollama".into(),
            model: "synthetic-model".into(),
            reasoning_effort: None,
            ollama_base_url: peon.endpoint.clone(),
        }),
        ..Default::default()
    };
    // Initial restore and unchanged preference must not revoke existing grants.
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    settings.revision = 2;
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    assert_eq!(store.inspect().unwrap(), both);

    settings.revision = 3;
    settings.peon_selection.as_mut().unwrap().model = "other-synthetic-model".into();
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    let other = Store::new(temp.path().to_path_buf());
    assert_eq!(other.capture(&peon), Ok(None));
    assert!(other.capture(&manual).unwrap().is_some());
    let committed = other.inspect().unwrap();
    assert_ne!(committed.revision, both.revision);

    settings.revision = 4;
    settings.peon_selection.as_mut().unwrap().model = peon.model.clone();
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    assert_eq!(other.capture(&peon), Ok(None));

    // A change in availability alone also invalidates Peon authority.
    let current = store.inspect().unwrap();
    store.approve(current.revision, peon.clone()).unwrap();
    settings.providers = vec![ProviderSettingsEntry {
        id: "ollama".into(),
        enabled: false,
        fallback_order: 0,
        model: None,
        default_state: ProviderCapacityState::Healthy,
        override_state: None,
    }];
    settings.revision = 5;
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    assert_eq!(other.capture(&peon), Ok(None));
    assert!(other.capture(&manual).unwrap().is_some());

    // A failed durable revoke cannot publish the requested setting revision.
    std::fs::write(store.document_path(), b"malformed").unwrap();
    settings.revision = 6;
    settings.peon_selection = None;
    let status = manager.apply_settings(settings.clone());
    assert!(status.last_apply_error.is_some());
    assert_eq!(status.applied_revision, Some(5));
    assert!(store.locally_denied());
    // Explicit reviewed deny-all recovery, then matching preference retry.
    let corrupt = store.inspect_corruption().unwrap();
    store.recover_corrupt(corrupt).unwrap();
    let retry = manager.apply_settings(settings);
    assert!(retry.last_apply_error.is_none());
    assert_eq!(retry.applied_revision, Some(6));
    assert!(!store.locally_denied());
    assert_eq!(other.capture(&peon), Ok(None));
}

#[test]
fn peon_review_queue_enforces_single_use_ttl_and_capacity() {
    use std::time::{Duration, Instant};

    let base = Instant::now();
    let mut queue = peon_route::PendingReviews::default();
    let mut tokens = Vec::new();
    for index in 0..(peon_route::MAX_PENDING_REVIEWS + 1) {
        let token = peon_route::PeonReviewToken::generate().unwrap();
        assert_eq!(format!("{token:?}"), "PeonReviewToken([redacted])");
        queue.insert_for_tests(token, base + Duration::from_secs(index as u64), index);
        tokens.push(token);
    }

    // Oldest entry was evicted when capacity was exceeded.
    assert!(queue
        .take_for_tests(tokens[0], base + Duration::from_secs(10))
        .is_none());

    // A non-matching token leaves valid unexpired entries intact.
    let unknown = peon_route::PeonReviewToken::generate().unwrap();
    assert!(queue
        .take_for_tests(unknown, base + Duration::from_secs(10))
        .is_none());

    // Remaining entries are single-use.
    let taken = queue.take_for_tests(tokens[1], base + Duration::from_secs(10));
    assert_eq!(taken, Some(1));
    assert!(queue
        .take_for_tests(tokens[1], base + Duration::from_secs(10))
        .is_none());

    // Entries past TTL expire and cannot be taken.
    assert!(queue
        .take_for_tests(
            tokens[2],
            base + peon_route::REVIEW_CHALLENGE_TTL + Duration::from_secs(10)
        )
        .is_none());

    // Clear removes all remaining pending tokens.
    queue.clear();
    assert!(queue
        .take_for_tests(tokens[peon_route::MAX_PENDING_REVIEWS], base)
        .is_none());
}

#[test]
#[ignore = "child only: synthetic home and proxy-free Peon consent approval"]
fn peon_consent_approval_child() {
    let home = privacy_child_synthetic_home("ORKWORKS_PEON_CONSENT_TEST");
    use crate::providers::{
        PeonAppliedState, PeonSelection, ProviderCapacityState, ProviderSettingsEntry,
        ProviderSettingsPayload,
    };
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use serde_json::{json, Value};
    use std::sync::Arc;
    use tower::ServiceExt;

    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().join("workspace");
    let other_workspace = temp.path().join("other-workspace");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&other_workspace).unwrap();

    {
        let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
        let store = Arc::new(Store::new(home.clone()));
        Arc::get_mut(&mut state)
            .unwrap()
            .providers
            .set_privacy_authority_for_tests(store.clone());

        let selection = PeonSelection {
            provider: "ollama".into(),
            model: "synthetic-model".into(),
            reasoning_effort: None,
            ollama_base_url: Some("http://127.0.0.1:11434".into()),
        };
        let mut settings = ProviderSettingsPayload {
            revision: 1,
            peon_selection: Some(selection.clone()),
            ..Default::default()
        };
        state.providers.apply_settings(settings.clone());
        let applied = PeonAppliedState {
            provider: Some(selection.provider.clone()),
            model: Some(selection.model.clone()),
            ollama_base_url: selection.ollama_base_url.clone(),
            connection_revision: 1,
            ..Default::default()
        };
        state
            .providers
            .set_peon_applied_for_privacy_tests(applied.clone());

        let adopt = |path: &Path| {
            #[cfg(unix)]
            crate::session_application::SessionApplication::new(state.clone())
                .open_workspace(path.to_path_buf(), &home.join(".orkworks/workspaces"))
                .unwrap();
            #[cfg(windows)]
            {
                let identity = Arc::new(WorkspaceIdentity::resolve(path).unwrap());
                let canonical = identity.canonical_path().to_path_buf();
                let metadata_root = home.join(Uuid::new_v4().to_string());
                std::fs::create_dir(&metadata_root).unwrap();
                crate::workspace_runtime::write_origin_file_if_absent(&metadata_root, &canonical);
                *state.workspace.lock().unwrap() = Some(crate::WorkspaceState {
                    adopted_identity: Some(identity),
                    evaluation_revocation: None,
                    path: canonical,
                    metadata: crate::metadata::MetadataStore::new(&metadata_root),
                    workflow_observations:
                        crate::workflow_observations::WorkflowObservationStore::open(
                            metadata_root.clone(),
                        )
                        .unwrap(),
                    recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                        metadata_root,
                    )
                    .unwrap(),
                    lease: None,
                });
            }
        };
        adopt(&workspace);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let _token = crate::test_support::open_plan_token::set("peon-consent-test-token").await;
            let router = crate::build_router_with_access(
                state.clone(),
                crate::http::api_auth::ApiAccess::enforced("renderer-token".into()),
            );
            let desktop = Some(("x-orkworks-open-plan-token", "peon-consent-test-token"));
            let renderer = Some(("x-orkworks-renderer-token", "renderer-token"));

            let call = |method: &'static str,
                        uri: &'static str,
                        credential: Option<(&'static str, &'static str)>,
                        origin: Option<&'static str>,
                        body: Option<String>| {
                let router = router.clone();
                async move {
                    let mut req = Request::builder().method(method).uri(uri);
                    if let Some((k, v)) = credential {
                        req = req.header(k, v);
                    }
                    if let Some(o) = origin {
                        req = req.header("origin", o);
                    }
                    let response = router
                        .oneshot(
                            req.body(body.map(Body::from).unwrap_or_else(Body::empty))
                                .unwrap(),
                        )
                        .await
                        .unwrap();
                    let status = response.status();
                    let cache_control = response
                        .headers()
                        .get("cache-control")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    let bytes = to_bytes(response.into_body(), MAX_BYTES * 2).await.unwrap();
                    let json = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
                    (status, cache_control, json)
                }
            };

            // 1. Auth, origin, method, and strict-body enforcement.
            let session = "peon-consent-report-session";
            crate::runtime::terminal_runtime::set_workflow_report_token(
                session,
                "peon-consent-report-token".into(),
            );
            let report_auth = Some(("authorization", "Bearer peon-consent-report-token"));
            for cred in [None, renderer, report_auth] {
                assert_eq!(
                    call(
                        "POST",
                        "/settings/privacy/peon-disclosure/review",
                        cred,
                        None,
                        None
                    )
                    .await
                    .0,
                    StatusCode::UNAUTHORIZED
                );
                assert_eq!(
                    call(
                        "POST",
                        "/settings/privacy/authority",
                        cred,
                        None,
                        Some(
                            json!({
                                "action": "approvePeon",
                                "expectedRevision": Value::Null,
                                "reviewToken": vec![1u8; 32],
                            })
                            .to_string()
                        )
                    )
                    .await
                    .0,
                    StatusCode::UNAUTHORIZED
                );
            }
            crate::runtime::terminal_runtime::clear_workflow_report_token(session);

            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    Some("https://foreign.example"),
                    None
                )
                .await
                .0,
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                call(
                    "GET",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    None,
                    None
                )
                .await
                .0,
                StatusCode::METHOD_NOT_ALLOWED
            );
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    None,
                    Some(json!({"workspace": "/evil", "model": "other"}).to_string())
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );

            // 2. Prepare review and verify disclosure matches preview, with no fingerprints or grants created.
            let (preview_status, _, preview) = call(
                "GET",
                "/settings/privacy/peon-disclosure",
                desktop,
                None,
                None,
            )
            .await;
            assert_eq!(preview_status, StatusCode::OK);
            assert_eq!(preview["state"], "preview-only");
            assert!(preview.get("reviewToken").is_none());

            let (review_status, review_cc, review) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                Some("{}".into()),
            )
            .await;
            assert_eq!(review_status, StatusCode::OK);
            assert_eq!(review_cc.as_deref(), Some("no-store"));
            assert_eq!(review["state"], "review-ready");
            assert_eq!(review["dispatchIntegration"], "active");
            assert_eq!(review["expectedRevision"], Value::Null);
            assert_eq!(review["reviewToken"].as_array().unwrap().len(), 32);
            for field in [
                "workspace",
                "purpose",
                "provider",
                "model",
                "endpoint",
                "execution",
                "automatic",
                "context",
                "disclosureVersion",
                "terminalMayContainPrivateContent",
                "contextLimits",
            ] {
                assert_eq!(review[field], preview[field], "mismatch on {field}");
            }
            let route_now = peon_route::PreparedPeonRoute::capture(&state).unwrap();
            assert!(!review.to_string().contains("fingerprint"));
            assert!(!review
                .to_string()
                .contains(route_now.transport_fingerprint()));
            assert!(store.inspect().unwrap().grants.is_empty());

            // 3. Reject malformed approvePeon payloads without consuming the valid token.
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "reviewToken": review["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": Value::Null,
                            "reviewToken": review["reviewToken"],
                            "workspace": "/injected",
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::UNPROCESSABLE_ENTITY
            );

            // Unauthorized caller cannot consume the valid token either.
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    renderer,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": Value::Null,
                            "reviewToken": review["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::UNAUTHORIZED
            );

            // 4. Approve reviewed disclosure atomically and verify independent persistence.
            let (approve_status, approve_cc, approved) = call(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                Some(
                    json!({
                        "action": "approvePeon",
                        "expectedRevision": review["expectedRevision"],
                        "reviewToken": review["reviewToken"],
                    })
                    .to_string(),
                ),
            )
            .await;
            assert_eq!(approve_status, StatusCode::OK);
            assert_eq!(approve_cc.as_deref(), Some("no-store"));
            assert_eq!(approved["state"], "stored");
            assert_eq!(approved["dispatchIntegration"], "active");
            assert_eq!(approved["locallyDenied"], false);
            assert!(approved["revision"].is_array());
            let grants = approved["grants"].as_array().unwrap();
            assert_eq!(grants.len(), 1);
            assert_eq!(grants[0]["purpose"], "peon");
            assert_eq!(grants[0]["provider"], "ollama");
            assert_eq!(grants[0]["model"], "synthetic-model");
            assert_eq!(grants[0]["endpoint"], "http://127.0.0.1:11434");
            assert_eq!(grants[0]["execution"], "unknown");
            assert_eq!(grants[0]["context"], "peon_terminal");
            assert_eq!(grants[0]["exclusions"], json!([]));
            assert_eq!(grants[0]["disclosureVersion"], 1);
            let first_grant_rev = grants[0]["grantRevision"].clone();

            let expected_binding = route_now.binding().unwrap();
            let independent = Store::new(home.clone());
            assert!(independent.capture(&expected_binding).unwrap().is_some());

            // 5. Replaying the same reviewToken fails with 409 Conflict.
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": approved["revision"],
                            "reviewToken": review["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );

            // 6. Re-approval preserves unrelated Taskmaster and other-workspace grants and rotates grantRevision.
            let manual_grant = Binding {
                workspace: route_now.workspace_scope().clone(),
                purpose: Purpose::TaskmasterManual,
                provider: "ollama".into(),
                transport_fingerprint: route_now.transport_fingerprint().into(),
                model: "synthetic-model".into(),
                endpoint: Some("http://127.0.0.1:11434".into()),
                execution: Execution::Unknown,
                context: Context::SessionObservations,
                exclusions: vec!["secrets/**".into()],
                disclosure_version: 1,
            };
            let other_peon = binding("other-ws", Purpose::Peon);
            let s1 = store
                .approve(store.inspect().unwrap().revision, manual_grant.clone())
                .unwrap();
            let s2 = store.approve(s1.revision, other_peon.clone()).unwrap();

            let (r2_status, _, r2) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            assert_eq!(r2_status, StatusCode::OK);
            assert_eq!(r2["expectedRevision"], json!(s2.revision));

            let (a2_status, _, a2) = call(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                Some(
                    json!({
                        "action": "approvePeon",
                        "expectedRevision": r2["expectedRevision"],
                        "reviewToken": r2["reviewToken"],
                    })
                    .to_string(),
                ),
            )
            .await;
            assert_eq!(a2_status, StatusCode::OK);
            assert_eq!(a2["grants"].as_array().unwrap().len(), 3);
            let current_peon_grant = a2["grants"]
                .as_array()
                .unwrap()
                .iter()
                .find(|g| {
                    g["purpose"] == "peon"
                        && g["workspace"] == route_now.workspace_scope().canonical_path()
                })
                .unwrap();
            assert_ne!(current_peon_grant["grantRevision"], first_grant_rev);
            assert!(independent.capture(&manual_grant).unwrap().is_some());
            assert!(independent.capture(&other_peon).unwrap().is_some());

            // 7. Store revocation clears pending reviews and rejects stale revisions.
            let (_, _, r_stale) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            let (rev_status, _, revoked) = call(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                Some(
                    json!({
                        "action": "revokePeon",
                        "expectedRevision": r_stale["expectedRevision"],
                    })
                    .to_string(),
                ),
            )
            .await;
            assert_eq!(rev_status, StatusCode::OK);
            for rev in [
                r_stale["expectedRevision"].clone(),
                revoked["revision"].clone(),
            ] {
                assert_eq!(
                    call(
                        "POST",
                        "/settings/privacy/authority",
                        desktop,
                        None,
                        Some(
                            json!({
                                "action": "approvePeon",
                                "expectedRevision": rev,
                                "reviewToken": r_stale["reviewToken"],
                            })
                            .to_string()
                        )
                    )
                    .await
                    .0,
                    StatusCode::CONFLICT
                );
            }
            assert_eq!(independent.capture(&expected_binding), Ok(None));

            // 8. Applied model change rejects approval and consumes the token so reverting does not revive it.
            let (_, _, r_drift) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            let mut drifted = applied.clone();
            drifted.model = Some("drifted-model".into());
            drifted.connection_revision += 1;
            state.providers.set_peon_applied_for_privacy_tests(drifted);
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_drift["expectedRevision"],
                            "reviewToken": r_drift["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            state
                .providers
                .set_peon_applied_for_privacy_tests(applied.clone());
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_drift["expectedRevision"],
                            "reviewToken": r_drift["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );

            // 9. Disabling Ollama rejects approval fail-closed.
            let (_, _, r_disable) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            let mut disabled = settings.clone();
            disabled.revision += 1;
            disabled.providers = vec![ProviderSettingsEntry {
                id: "ollama".into(),
                enabled: false,
                fallback_order: 0,
                model: None,
                default_state: ProviderCapacityState::Healthy,
                override_state: None,
            }];
            state.providers.apply_settings(disabled);
            assert!(matches!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_disable["expectedRevision"],
                            "reviewToken": r_disable["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE
            ));
            settings.revision += 2;
            state.providers.apply_settings(settings.clone());

            // 10. Workspace reopen, switch, and directory replacement reject approval fail-closed.
            let (_, _, r_reopen) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            adopt(&workspace);
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_reopen["expectedRevision"],
                            "reviewToken": r_reopen["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );

            let (_, _, r_switch) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            adopt(&other_workspace);
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_switch["expectedRevision"],
                            "reviewToken": r_switch["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );

            adopt(&workspace);
            // 10b. Workspace-adoption fence (`projection_lock`) serializes
            // approval through the authority commit so a concurrent workspace
            // replacement cannot let approval publish for a retired instance.
            let (fenced_status, _, r_fenced_ws) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            assert_eq!(fenced_status, StatusCode::OK);
            let fenced_rev: Option<Revision> =
                serde_json::from_value(r_fenced_ws["expectedRevision"].clone()).unwrap();
            let fenced_tok: peon_route::PeonReviewToken =
                serde_json::from_value(r_fenced_ws["reviewToken"].clone()).unwrap();
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            let fence = state.projection_lock.lock().unwrap();
            let approve_state = state.clone();
            let approve_handle = std::thread::spawn(move || {
                entered_tx.send(()).unwrap();
                let res = peon_route::approve_peon_review(&approve_state, fenced_rev, fenced_tok);
                done_tx.send(res).unwrap();
            });
            entered_rx.recv().unwrap();
            // Approval must wait on `projection_lock` while workspace adoption
            // is in progress.
            assert!(done_rx
                .recv_timeout(std::time::Duration::from_millis(50))
                .is_err());
            // Retire the adopted workspace under the adoption fence, as
            // `SessionApplication::open_workspace_inner` does.
            let retired_ws = state.workspace.lock().unwrap().take();
            drop(fence);
            let fenced_result = done_rx.recv().unwrap();
            approve_handle.join().unwrap();
            assert_eq!(fenced_result, Err(Error::Conflict));
            assert_eq!(independent.capture(&expected_binding), Ok(None));
            *state.workspace.lock().unwrap() = retired_ws;
            adopt(&workspace);

            let (_, _, r_replace) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            let retired = temp.path().join("retired-consent-workspace");
            std::fs::rename(&workspace, &retired).unwrap();
            std::fs::create_dir(&workspace).unwrap();
            let replace_status = call(
                "POST",
                "/settings/privacy/authority",
                desktop,
                None,
                Some(
                    json!({
                        "action": "approvePeon",
                        "expectedRevision": r_replace["expectedRevision"],
                        "reviewToken": r_replace["reviewToken"],
                    })
                    .to_string(),
                ),
            )
            .await
            .0;
            assert!(matches!(
                replace_status,
                StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE
            ));
            assert_eq!(independent.capture(&expected_binding), Ok(None));
            adopt(&workspace);

            // 11. Corrupt store, pending marker, and local denial fence block review and approval.
            let (_, _, r_corrupt) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            std::fs::write(store.document_path(), b"malformed").unwrap();
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    None,
                    None
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_corrupt["expectedRevision"],
                            "reviewToken": r_corrupt["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            assert!(!store.locally_denied());
            let corrupt_token = store.inspect_corruption().unwrap();
            store.recover_corrupt(corrupt_token).unwrap();

            let (_, _, r_pending) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            let pending_id = Uuid::new_v4();
            store.simulate_pending(pending_id).unwrap();
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    None,
                    None
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_pending["expectedRevision"],
                            "reviewToken": r_pending["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::CONFLICT
            );
            assert!(!store.locally_denied());
            store.recover_empty(pending_id).unwrap();

            // Local denial fence from failed revoke blocks review and approval until cleared.
            let (_, _, r_fenced) = call(
                "POST",
                "/settings/privacy/peon-disclosure/review",
                desktop,
                None,
                None,
            )
            .await;
            assert_eq!(store.revoke_all(None), Err(Error::Conflict));
            assert!(store.locally_denied());
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/peon-disclosure/review",
                    desktop,
                    None,
                    None
                )
                .await
                .0,
                StatusCode::SERVICE_UNAVAILABLE
            );
            assert_eq!(
                call(
                    "POST",
                    "/settings/privacy/authority",
                    desktop,
                    None,
                    Some(
                        json!({
                            "action": "approvePeon",
                            "expectedRevision": r_fenced["expectedRevision"],
                            "reviewToken": r_fenced["reviewToken"],
                        })
                        .to_string()
                    )
                )
                .await
                .0,
                StatusCode::SERVICE_UNAVAILABLE
            );
        });
    }
}

#[test]
fn peon_reviewed_disclosure_approval_enforces_auth_revalidation_and_atomicity() {
    run_privacy_authority_child(
        "privacy_authority::tests::peon_consent_approval_child",
        "ORKWORKS_PEON_CONSENT_TEST",
        "synthetic Peon consent approval child",
    );
}

#[test]
fn peon_locked_approval_and_preference_change_serialize_without_stale_grant() {
    use crate::providers::{
        PeonAppliedState, PeonSelection, ProviderManager, ProviderSettingsPayload,
    };
    use std::sync::{Arc, Barrier};

    let (temp, store, peon, manual) = fixture();
    let store = Arc::new(store);
    let initial = store.approve(None, manual.clone()).unwrap();
    let mut manager = ProviderManager::new();
    manager.set_privacy_authority_for_tests(store.clone());

    let mut settings = ProviderSettingsPayload {
        revision: 1,
        peon_selection: Some(PeonSelection {
            provider: "ollama".into(),
            model: peon.model.clone(),
            reasoning_effort: None,
            ollama_base_url: peon.endpoint.clone(),
        }),
        ..Default::default()
    };
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    manager.set_peon_applied_for_privacy_tests(PeonAppliedState {
        provider: Some("ollama".into()),
        model: Some(peon.model.clone()),
        ollama_base_url: peon.endpoint.clone(),
        connection_revision: 1,
        ..Default::default()
    });
    let expected_selection = manager.privacy_peon_selection().unwrap();

    // Deterministic ordering 1: approval commits first, then changed preference revokes it.
    let approved = manager
        .with_peon_privacy_selection_locked(&expected_selection, || {
            store.approve(initial.revision, peon.clone())
        })
        .unwrap();
    let independent = Store::new(temp.path().to_path_buf());
    assert!(independent.capture(&peon).unwrap().is_some());
    settings.revision = 2;
    settings.peon_selection.as_mut().unwrap().model = "deterministic-changed-model".into();
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    assert_eq!(independent.capture(&peon), Ok(None));
    assert!(independent.capture(&manual).unwrap().is_some());

    // Deterministic ordering 2: changed preference commits first, then stale locked approval fails with Conflict.
    assert_eq!(
        manager.with_peon_privacy_selection_locked(&expected_selection, || {
            store.approve(approved.revision, peon.clone())
        }),
        Err(Error::Conflict)
    );
    assert_eq!(independent.capture(&peon), Ok(None));

    // Reset to original model for concurrent barrier race test.
    settings.revision = 3;
    settings.peon_selection.as_mut().unwrap().model = peon.model.clone();
    assert!(manager
        .apply_settings(settings.clone())
        .last_apply_error
        .is_none());
    let race_selection = manager.privacy_peon_selection().unwrap();
    let race_rev = store.inspect().unwrap().revision;

    // Race a locked Peon approval against a saved preference model change.
    let barrier = Arc::new(Barrier::new(2));
    let m1 = manager.clone();
    let s1 = store.clone();
    let p1 = peon.clone();
    let b1 = barrier.clone();
    let sel1 = race_selection.clone();
    let approve_thread = std::thread::spawn(move || {
        b1.wait();
        m1.with_peon_privacy_selection_locked(&sel1, || s1.approve(race_rev, p1.clone()))
    });

    settings.revision = 4;
    settings.peon_selection.as_mut().unwrap().model = "changed-model".into();
    barrier.wait();
    let apply_status = manager.apply_settings(settings);
    let approve_result = approve_thread.join().unwrap();

    assert!(apply_status.last_apply_error.is_none());
    assert!(matches!(approve_result, Ok(_) | Err(Error::Conflict)));
    // Regardless of which thread acquired the lock first, a committed
    // preference change must never leave a stale Peon grant for the old
    // model, and unrelated Taskmaster grants remain intact.
    assert_eq!(independent.capture(&peon), Ok(None));
    assert!(independent.capture(&manual).unwrap().is_some());
}

#[test]
fn fresh_install_creates_missing_immediate_orkworks_root_and_rejects_deep_or_symlink_parent() {
    let temp = tempfile::tempdir().unwrap();
    let fresh_user_data = temp.path().join(".orkworks");
    assert!(!fresh_user_data.exists());

    let store = Store::new(fresh_user_data.clone());
    let initial = store
        .inspect()
        .expect("fresh install with missing ~/.orkworks should initialize empty authority");
    assert_eq!(initial.revision, None);
    assert!(initial.grants.is_empty());

    let peon = binding("fresh-install-workspace", Purpose::Peon);
    let approved = store
        .approve(None, peon.clone())
        .expect("fresh install approve should succeed");
    assert_eq!(approved.grants.len(), 1);
    assert_eq!(store.capture(&peon).unwrap().is_some(), true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let privacy_dir = fresh_user_data.join("privacy");
        let mode = std::fs::symlink_metadata(&privacy_dir).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o700, "privacy directory must be owner-only 0700");
        let doc_mode = std::fs::symlink_metadata(privacy_dir.join(DOCUMENT))
            .unwrap()
            .mode()
            & 0o777;
        assert_eq!(
            doc_mode, 0o600,
            "authority document must be owner-only 0600"
        );
    }

    // Missing grandparent must still fail closed (never recursively mkdir arbitrary trees).
    let deep_missing = Store::new(temp.path().join("missing-parent").join(".orkworks"));
    assert_eq!(deep_missing.inspect(), Err(Error::Unavailable));

    // Regular file at ~/.orkworks must fail closed.
    let file_parent = temp.path().join("file-parent");
    std::fs::write(&file_parent, b"not-a-directory").unwrap();
    assert_eq!(Store::new(file_parent).inspect(), Err(Error::Unavailable));

    // Symlink at ~/.orkworks must fail closed on Unix.
    #[cfg(unix)]
    {
        let target = temp.path().join("symlink-target");
        std::fs::create_dir(&target).unwrap();
        let link = temp.path().join("symlink-parent");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(Store::new(link).inspect(), Err(Error::Unavailable));
    }
}

#[test]
fn preview_status_compares_private_transport_and_workspace_identity() {
    let (_temp, store, mut route, other) = fixture();
    let status = |route: &Binding| super::preview_status(Some(&store), route);
    assert_eq!(status(&route), "missing");
    store.approve(None, route.clone()).unwrap();
    assert_eq!(status(&route), "authorized");
    assert_eq!(status(&other), "missing");
    route.transport_fingerprint = "f".repeat(64);
    assert_eq!(status(&route), "changed");
    route.workspace.directory_fingerprint = "e".repeat(64);
    assert_eq!(status(&route), "missing");
    assert_eq!(super::preview_status(None, &route), "unavailable");
}
