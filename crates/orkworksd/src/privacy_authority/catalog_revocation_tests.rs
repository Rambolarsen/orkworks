use super::{Binding, Context, Execution, Purpose, Store, WorkspaceScope};
use crate::{
    harness::{
        definition::{BuiltinDocument, EMBEDDED_BUILTINS},
        store::{AtomicWriter, HarnessStore, HarnessStoreError},
    },
    http::{
        harness_handlers::{create_harness, delete_harness, list_harnesses, update_harness},
        inference_trust_handlers::{get_inference_trust, post_inference_trust},
    },
    providers::{
        PeonSelection, ProviderCapacityState, ProviderSettingsEntry, ProviderSettingsPayload,
    },
    workspace_runtime::WorkspaceIdentity,
    AppState,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use std::{path::Path as FsPath, sync::Arc};

async fn json_body(response: axum::response::Response) -> Value {
    serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap()
}

fn binding(scope: &WorkspaceScope, purpose: Purpose, model: &str) -> Binding {
    let context = match purpose {
        Purpose::Peon => Context::PeonTerminal,
        Purpose::TaskmasterManual | Purpose::TaskmasterBackground => Context::Workflow,
    };
    Binding {
        workspace: scope.clone(),
        purpose,
        provider: "ollama".into(),
        transport_fingerprint: "a".repeat(64),
        model: model.into(),
        endpoint: Some("http://127.0.0.1:11434".into()),
        execution: Execution::Unknown,
        context,
        exclusions: Vec::new(),
        disclosure_version: 1,
    }
}

fn seed_all_purposes(store: &Store, scope: &WorkspaceScope) {
    let mut rev = store.inspect().unwrap().revision;
    for (purpose, model) in [
        (Purpose::Peon, "peon-model"),
        (Purpose::TaskmasterManual, "tm-manual-model"),
        (Purpose::TaskmasterBackground, "tm-bg-model"),
    ] {
        let snap = store.approve(rev, binding(scope, purpose, model)).unwrap();
        rev = snap.revision;
    }
}

fn purposes_present(store: &Store) -> Vec<Purpose> {
    let snap = store.inspect().unwrap();
    let mut purposes: Vec<Purpose> = snap.grants.iter().map(|g| g.binding.purpose).collect();
    purposes.sort_by_key(|p| match p {
        Purpose::Peon => 0,
        Purpose::TaskmasterManual => 1,
        Purpose::TaskmasterBackground => 2,
    });
    purposes
}

fn setup_state_with_store(root: &FsPath) -> (Arc<AppState>, Arc<Store>, WorkspaceScope) {
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let mut state = crate::test_support::test_app_state_with_workspace(&workspace);
    let identity = Arc::new(WorkspaceIdentity::resolve(&workspace).unwrap());
    let canonical = identity.canonical_path().to_path_buf();
    let metadata_root = {
        let mut guard = state.workspace.lock().unwrap();
        let current = guard.as_mut().unwrap();
        current.path = canonical.clone();
        current.adopted_identity = Some(identity.clone());
        crate::workspace_runtime::write_origin_file_if_absent(
            &current.metadata.root_path(),
            &canonical,
        );
        current.metadata.root_path()
    };
    let scope = WorkspaceScope::capture(&identity, &metadata_root).unwrap();
    let store_dir = root.join("privacy-store");
    std::fs::create_dir_all(&store_dir).unwrap();
    let store = Arc::new(Store::new(store_dir));
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());
    (state, store, scope)
}

async fn current_harness_revision(state: &Arc<AppState>) -> Value {
    let body = json_body(list_harnesses(State(state.clone())).await.into_response()).await;
    body["documentRevision"].clone()
}

fn custom_session_harness(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "launch": {
            "kind": "command-template",
            "command": id,
            "args": [],
            "modelPrefix": null
        }
    })
}

fn custom_peon_harness(id: &str, name: &str, command: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "launch": {
            "kind": "command-template",
            "command": command,
            "args": [],
            "modelPrefix": null
        },
        "peon": {
            "commandOverride": command,
            "args": [],
            "supportsModel": false,
            "timeoutSecs": 30,
            "promptTransport": "stdin"
        }
    })
}

fn custom_inference_harness(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "launch": {
            "kind": "platform-shell",
            "login": false
        },
        "inference": {
            "kind": "command",
            "command": std::env::current_exe().unwrap(),
            "args": ["{model}"],
            "input": "stdin",
            "output": "result-json-v1"
        }
    })
}

fn custom_peon_and_inference_harness(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "launch": {
            "kind": "platform-shell",
            "login": false
        },
        "peon": {
            "commandOverride": "dual-peon",
            "args": [],
            "supportsModel": false,
            "timeoutSecs": 30,
            "promptTransport": "stdin"
        },
        "inference": {
            "kind": "command",
            "command": std::env::current_exe().unwrap(),
            "args": ["{model}"],
            "input": "stdin",
            "output": "result-json-v1"
        }
    })
}

#[tokio::test]
async fn harness_catalog_change_revokes_scoped_privacy_authority_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let (state, store, scope) = setup_state_with_store(dir.path());
    seed_all_purposes(&store, &scope);
    let initial_rev = store.inspect().unwrap().revision;

    // 1. Non-Peon, non-inference custom harness create + rename preserves ALL grants & revision.
    let doc_rev = current_harness_revision(&state).await;
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_session_harness("plain-cli", "Plain CLI"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(store.inspect().unwrap().revision, initial_rev);
    assert_eq!(
        purposes_present(&store),
        vec![
            Purpose::Peon,
            Purpose::TaskmasterManual,
            Purpose::TaskmasterBackground
        ]
    );

    let doc_rev = current_harness_revision(&state).await;
    let res = update_harness(
        State(state.clone()),
        Path("codex".into()),
        Bytes::from(
            json!({
                "kind": "BuiltinPatch",
                "patch": { "name": "Codex Renamed" },
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(store.inspect().unwrap().revision, initial_rev);

    // 2. Stale revision (409) and malformed request (400) do NOT revoke grants.
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_peon_harness("stale-peon", "Stale", "stale-peon"),
                "expectedRevision": null,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(store.inspect().unwrap().revision, initial_rev);

    let bad = create_harness(State(state.clone()), Bytes::from_static(b"{not-json")).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert_eq!(store.inspect().unwrap().revision, initial_rev);

    // 3. Peon-only custom harness create revokes ONLY Peon, preserving Taskmaster grants.
    let doc_rev = current_harness_revision(&state).await;
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_peon_harness("my-peon", "My Peon", "my-peon-v1"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );

    // Cosmetic rename of Peon harness preserves newly re-seeded Peon + Taskmaster grants.
    let after_peon_rev = store.inspect().unwrap().revision;
    let _ = store
        .approve(after_peon_rev, binding(&scope, Purpose::Peon, "peon-model"))
        .unwrap();
    let before_rename_rev = store.inspect().unwrap().revision;
    let doc_rev = current_harness_revision(&state).await;
    let res = update_harness(
        State(state.clone()),
        Path("my-peon".into()),
        Bytes::from(
            json!({
                "kind": "CustomReplace",
                "definition": custom_peon_harness("my-peon", "My Peon Renamed", "my-peon-v1"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(store.inspect().unwrap().revision, before_rename_rev);

    // Changing Peon harness command revokes ONLY Peon, preserving Taskmaster grants.
    let doc_rev = current_harness_revision(&state).await;
    let res = update_harness(
        State(state.clone()),
        Path("my-peon".into()),
        Bytes::from(
            json!({
                "kind": "CustomReplace",
                "definition": custom_peon_harness("my-peon", "My Peon Renamed", "my-peon-v2"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );

    // Deleting Peon-only harness revokes ONLY Peon.
    let rev = store.inspect().unwrap().revision;
    let _ = store
        .approve(rev, binding(&scope, Purpose::Peon, "peon-model"))
        .unwrap();
    let doc_rev = current_harness_revision(&state).await;
    let res = delete_harness(
        State(state.clone()),
        Path("my-peon".into()),
        Bytes::from(json!({ "expectedRevision": doc_rev }).to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );

    // 4. Taskmaster-only custom inference harness create revokes ONLY Taskmaster grants, preserving Peon.
    let rev = store.inspect().unwrap().revision;
    let _ = store
        .approve(rev, binding(&scope, Purpose::Peon, "peon-model"))
        .unwrap();
    let doc_rev = current_harness_revision(&state).await;
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_inference_harness("my-infer", "My Infer"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert_eq!(purposes_present(&store), vec![Purpose::Peon]);

    // 5. Combined Peon + Taskmaster change (custom harness with both peon and inference) revokes ALL in one revision.
    let rev = store.inspect().unwrap().revision;
    let rev = store
        .approve(
            rev,
            binding(&scope, Purpose::TaskmasterManual, "tm-manual-model"),
        )
        .unwrap()
        .revision;
    let _ = store
        .approve(
            rev,
            binding(&scope, Purpose::TaskmasterBackground, "tm-bg-model"),
        )
        .unwrap();
    let doc_rev = current_harness_revision(&state).await;
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_peon_and_inference_harness("dual-tool", "Dual Tool"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert!(purposes_present(&store).is_empty());

    // 6. Colliding "ollama" custom harness (even without peon/inference) revokes BOTH Peon and Taskmaster.
    seed_all_purposes(&store, &scope);
    let doc_rev = current_harness_revision(&state).await;
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_session_harness("ollama", "Shadow Ollama"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CREATED);
    assert!(purposes_present(&store).is_empty());

    // 7. Built-in Peon-only override (opencode) revokes ONLY Peon; built-in native-profile override (codex launch) revokes BOTH.
    seed_all_purposes(&store, &scope);
    let doc_rev = current_harness_revision(&state).await;
    let res = update_harness(
        State(state.clone()),
        Path("opencode".into()),
        Bytes::from(
            json!({
                "kind": "BuiltinPatch",
                "patch": {
                    "peon": {
                        "commandOverride": "opencode-custom",
                        "args": [],
                        "supportsModel": false,
                        "timeoutSecs": 30,
                        "promptTransport": "stdin"
                    }
                },
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );

    let rev = store.inspect().unwrap().revision;
    let _ = store
        .approve(rev, binding(&scope, Purpose::Peon, "peon-model"))
        .unwrap();
    let doc_rev = current_harness_revision(&state).await;
    let res = update_harness(
        State(state.clone()),
        Path("codex".into()),
        Bytes::from(
            json!({
                "kind": "BuiltinPatch",
                "patch": {
                    "launch": {
                        "kind": "command-template",
                        "command": "codex-wrapped",
                        "args": [],
                        "modelPrefix": null
                    }
                },
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(purposes_present(&store).is_empty());

    // Deleting the codex override restores NativeProfile::Codex and Peon command -> revokes BOTH.
    seed_all_purposes(&store, &scope);
    let doc_rev = current_harness_revision(&state).await;
    let res = delete_harness(
        State(state.clone()),
        Path("codex".into()),
        Bytes::from(json!({ "expectedRevision": doc_rev }).to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(purposes_present(&store).is_empty());

    // 8. Failed revocation (corrupt authority.json) returns 503, leaves harnesses.json & catalog unchanged, arms local denial fence.
    let before_doc_rev = current_harness_revision(&state).await;
    std::fs::write(store.document_path(), b"corrupt").unwrap();
    let res = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_peon_harness("blocked-peon", "Blocked", "blocked-cmd"),
                "expectedRevision": before_doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let err_body = json_body(res).await;
    assert_eq!(
        err_body["diagnostics"][0]["code"],
        "privacy_revocation_required"
    );
    assert_eq!(current_harness_revision(&state).await, before_doc_rev);
    assert!(state
        .harness_catalog
        .read()
        .unwrap()
        .get("blocked-peon")
        .is_none());
    assert!(store.locally_denied());
}

#[tokio::test]
async fn inference_trust_change_revokes_taskmaster_authority_before_durable_publication() {
    let _token = crate::test_support::open_plan_token::set("catalog-trust-token").await;
    let dir = tempfile::tempdir().unwrap();
    let (state, store, scope) = setup_state_with_store(dir.path());
    let doc_rev = current_harness_revision(&state).await;
    let created = create_harness(
        State(state.clone()),
        Bytes::from(
            json!({
                "definition": custom_inference_harness("trust-infer", "Trust Infer"),
                "expectedRevision": doc_rev,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let mut headers = HeaderMap::new();
    headers.insert(
        "x-orkworks-open-plan-token",
        "catalog-trust-token".parse().unwrap(),
    );

    seed_all_purposes(&store, &scope);
    let initial_rev = store.inspect().unwrap().revision;

    let view = json_body(get_inference_trust(State(state.clone()), headers.clone()).await).await
        ["adapters"][0]
        .clone();
    assert_eq!(view["state"], "approval_required");

    // 1. Stale generation (409) does NOT revoke any grants.
    let mut stale = json!({
        "harnessId": view["id"],
        "action": "approve",
        "expectedRevision": view["revision"],
    });
    stale["expectedRevision"]["generation"] = json!("99");
    let res = post_inference_trust(
        State(state.clone()),
        headers.clone(),
        Bytes::from(stale.to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(store.inspect().unwrap().revision, initial_rev);

    // 2. Valid approve revokes BOTH Taskmaster purposes while preserving Peon.
    let approve_req = json!({
        "harnessId": view["id"],
        "action": "approve",
        "expectedRevision": view["revision"],
    });
    let res = post_inference_trust(
        State(state.clone()),
        headers.clone(),
        Bytes::from(approve_req.to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(purposes_present(&store), vec![Purpose::Peon]);

    // 3. Re-seed Taskmaster grants; valid revoke removes BOTH Taskmaster grants and preserves Peon.
    let rev = store.inspect().unwrap().revision;
    let rev = store
        .approve(
            rev,
            binding(&scope, Purpose::TaskmasterManual, "tm-manual-model"),
        )
        .unwrap()
        .revision;
    let _ = store
        .approve(
            rev,
            binding(&scope, Purpose::TaskmasterBackground, "tm-bg-model"),
        )
        .unwrap();
    let approved_view = json_body(get_inference_trust(State(state.clone()), headers.clone()).await)
        .await["adapters"][0]
        .clone();
    assert_eq!(approved_view["state"], "approved");
    let revoke_req = json!({
        "harnessId": approved_view["id"],
        "action": "revoke",
        "expectedRevision": approved_view["revision"],
    });
    let res = post_inference_trust(
        State(state.clone()),
        headers.clone(),
        Bytes::from(revoke_req.to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(purposes_present(&store), vec![Purpose::Peon]);

    // 4. Failed revocation (corrupt authority.json) returns 503 and leaves inference-trust.json untouched.
    let current_view = json_body(get_inference_trust(State(state.clone()), headers.clone()).await)
        .await["adapters"][0]
        .clone();
    let trust_path = dir
        .path()
        .join("workspace/.orkworks-test/taskmaster/inference-trust.json");
    let trust_before = std::fs::read(&trust_path).unwrap();
    std::fs::write(store.document_path(), b"corrupt").unwrap();
    let blocked_approve = json!({
        "harnessId": current_view["id"],
        "action": "approve",
        "expectedRevision": current_view["revision"],
    });
    let res = post_inference_trust(
        State(state.clone()),
        headers.clone(),
        Bytes::from(blocked_approve.to_string()),
    )
    .await;
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(std::fs::read(&trust_path).unwrap(), trust_before);
    assert!(store.locally_denied());
}

#[test]
fn reconcile_harness_provider_settings_revokes_peon_before_mutating_established_selection() {
    let dir = tempfile::tempdir().unwrap();
    let (state, store, scope) = setup_state_with_store(dir.path());

    // Add a custom Peon harness directly to harness_store so providers catalog knows about it.
    let custom_def = crate::harness::definition::parse_custom_definition(
        &serde_json::to_vec(&custom_peon_harness("custom-peon", "Custom Peon", "cp-cmd")).unwrap(),
    )
    .unwrap();
    state
        .harness_store
        .mutate(&state.harness_catalog, |doc| {
            doc.custom.push(custom_def);
            Ok(())
        })
        .unwrap();

    // Establish saved Peon settings pointing at custom-peon.
    let status = state.providers.apply_settings(ProviderSettingsPayload {
        revision: 1,
        peon_selection: Some(PeonSelection {
            provider: "custom-peon".into(),
            model: "local-m".into(),
            reasoning_effort: None,
            ollama_base_url: None,
        }),
        providers: vec![ProviderSettingsEntry {
            id: "custom-peon".into(),
            enabled: true,
            fallback_order: 0,
            model: Some("local-m".into()),
            default_state: ProviderCapacityState::Healthy,
            override_state: None,
        }],
        ..ProviderSettingsPayload::default()
    });
    assert!(status.last_apply_error.is_none());

    seed_all_purposes(&store, &scope);
    let rev_before_noop = store.inspect().unwrap().revision;

    // 1. Reconcile with custom-peon still present preserves all grants and revision.
    state.providers.reconcile_harness_provider_settings();
    assert_eq!(store.inspect().unwrap().revision, rev_before_noop);

    // 2. Simulate external harness removal (catalog updated without custom-peon).
    state
        .harness_store
        .mutate(&state.harness_catalog, |doc| {
            doc.remove_custom_definition("custom-peon");
            Ok(())
        })
        .unwrap();
    state.providers.reconcile_harness_provider_settings();
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );
    assert!(state.providers.saved_peon_selection_for_tests().is_none());

    // 3. Re-add custom-peon, establish selection, corrupt authority store, remove custom-peon:
    // reconcile must fail closed, arm local denial fence, and NOT mutate established peon_selection.
    let custom_def = crate::harness::definition::parse_custom_definition(
        &serde_json::to_vec(&custom_peon_harness("custom-peon", "Custom Peon", "cp-cmd")).unwrap(),
    )
    .unwrap();
    state
        .harness_store
        .mutate(&state.harness_catalog, |doc| {
            doc.custom.push(custom_def);
            Ok(())
        })
        .unwrap();
    let status = state.providers.apply_settings(ProviderSettingsPayload {
        revision: 2,
        peon_selection: Some(PeonSelection {
            provider: "custom-peon".into(),
            model: "local-m".into(),
            reasoning_effort: None,
            ollama_base_url: None,
        }),
        providers: vec![ProviderSettingsEntry {
            id: "custom-peon".into(),
            enabled: true,
            fallback_order: 0,
            model: Some("local-m".into()),
            default_state: ProviderCapacityState::Healthy,
            override_state: None,
        }],
        ..ProviderSettingsPayload::default()
    });
    assert!(status.last_apply_error.is_none());
    std::fs::write(store.document_path(), b"corrupt").unwrap();
    state
        .harness_store
        .mutate(&state.harness_catalog, |doc| {
            doc.remove_custom_definition("custom-peon");
            Ok(())
        })
        .unwrap();
    state.providers.reconcile_harness_provider_settings();
    assert!(store.locally_denied());
    assert_eq!(
        state
            .providers
            .saved_peon_selection_for_tests()
            .as_ref()
            .map(|s| s.provider.as_str()),
        Some("custom-peon")
    );
}

struct FailingWriter;
impl AtomicWriter for FailingWriter {
    fn replace_if_revision(
        &self,
        _target: &FsPath,
        _expected_revision: Option<[u8; 32]>,
        _contents: &[u8],
    ) -> Result<(), HarnessStoreError> {
        Err(HarnessStoreError::Io(std::io::Error::other(
            "injected harnesses write failure",
        )))
    }
}

#[test]
fn harness_store_post_revocation_write_failure_keeps_authority_revoked() {
    let dir = tempfile::tempdir().unwrap();
    let (state, store, scope) = setup_state_with_store(dir.path());
    seed_all_purposes(&store, &scope);
    let failing_store = HarnessStore::with_writer(
        dir.path().join("harnesses.json"),
        Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap()),
        Arc::new(FailingWriter),
    );
    let custom_def = crate::harness::definition::parse_custom_definition(
        &serde_json::to_vec(&custom_peon_harness("fail-write", "Fail Write", "fw-cmd")).unwrap(),
    )
    .unwrap();
    let err = failing_store
        .mutate_at_with_before_publish(
            &state.harness_catalog,
            None,
            |doc| {
                doc.custom.push(custom_def);
                Ok(())
            },
            |before, after| {
                super::revoke_for_harness_catalog_change(&state, before, after)
                    .map_err(|_| HarnessStoreError::PrivacyRevocationRequired)
            },
        )
        .unwrap_err();
    assert!(matches!(err, HarnessStoreError::Io(_)));
    // Revocation already succeeded durably before the failed write; Peon stays revoked.
    assert_eq!(
        purposes_present(&store),
        vec![Purpose::TaskmasterManual, Purpose::TaskmasterBackground]
    );
    assert!(!dir.path().join("harnesses.json").exists());
}
