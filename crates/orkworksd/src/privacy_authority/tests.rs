use super::*;

fn fixture() -> (tempfile::TempDir, Store, Binding, Binding) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path().to_path_buf());
    let a = binding("a", Purpose::Peon);
    let b = binding("b", Purpose::TaskmasterManual);
    (temp, store, a, b)
}

fn binding(workspace: &str, purpose: Purpose) -> Binding {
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
    assert_eq!(view["dispatchIntegration"], "not-integrated");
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

#[test]
#[ignore = "child only: synthetic home and proxy-free no-send route construction"]
fn adopted_peon_route_child() {
    assert_eq!(
        std::env::var("ORKWORKS_PEON_ROUTE_TEST").as_deref(),
        Ok("1")
    );
    use crate::providers::{
        PeonAppliedState, PeonSelection, ProviderCapacityState, ProviderSettingsEntry,
        ProviderSettingsPayload,
    };
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&workspace).unwrap();
    crate::test_support::with_fake_home(&home, || {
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
                .open_workspace(path.to_path_buf())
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
        assert_eq!(route.endpoint(), "http://127.0.0.1:11434");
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
            assert_eq!(preview["dispatchIntegration"], "not-integrated");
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
            assert_eq!(fields, std::collections::BTreeSet::from(["state", "dispatchIntegration", "workspace", "purpose", "provider", "model", "endpoint", "execution", "automatic", "context", "disclosureVersion", "terminalMayContainPrivateContent", "contextLimits"]));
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
    });
}

#[test]
fn adopted_peon_route_revalidates_workspace_and_applied_selection() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([
        "--exact",
        "privacy_authority::tests::adopted_peon_route_child",
        "--ignored",
    ]);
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
    let result = child.env("ORKWORKS_PEON_ROUTE_TEST", "1").output().unwrap();
    assert!(
        result.status.success(),
        "synthetic adopted-route child failed: {}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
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
