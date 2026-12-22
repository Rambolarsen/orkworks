use super::super::agent_patch::AgentPatchEnvelope;
use super::super::session_transactions::{SessionTransactionError, WriteScope};
use super::super::*;
use super::{JsonSessionsRefused, SessionStorage};
use crate::session_archive::{ManagedWorktreeCleanupStatus, ManagedWorktreeRecord, SessionState};
use crate::test_support::test_session_metadata;
use std::{collections::BTreeMap, io, path::Path};

const ID: &str = "stored";
const CREATED: &str = "2026-12-22T10:00:00Z";

type Tree = BTreeMap<PathBuf, Option<(Vec<u8>, std::time::SystemTime)>>;

fn tree(root: &Path) -> Tree {
    fn walk(root: &Path, dir: &Path, found: &mut Tree) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                found.insert(name, None);
                walk(root, &path, found);
            } else {
                let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
                found.insert(name, Some((std::fs::read(&path).unwrap(), modified)));
            }
        }
    }
    let mut found = Tree::new();
    walk(root, root, &mut found);
    found
}

fn legacy_only(tree: Tree) -> Tree {
    tree.into_iter()
        .filter(|(path, _)| path.starts_with("sessions") || path.starts_with("session-state"))
        .collect()
}

fn is_refusal(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        && error
            .get_ref()
            .is_some_and(|inner| inner.is::<JsonSessionsRefused>())
}

fn io_refused<T>(result: io::Result<T>) -> bool {
    result.is_err_and(|error| is_refusal(&error))
}

fn transaction_refused<T>(result: Result<T, SessionTransactionError>) -> bool {
    matches!(result, Err(SessionTransactionError::Io(error)) if is_refusal(&error))
}

fn worktree() -> ManagedWorktreeRecord {
    ManagedWorktreeRecord {
        root: "/tmp/managed".into(),
        common_dir: "/tmp/repo/.git".into(),
        branch: "topic".into(),
        base_ref: "main".into(),
        cleanup_status: ManagedWorktreeCleanupStatus::Active,
        cleanup_note: None,
        hook_note: None,
        managed_hook_files: Vec::new(),
    }
}

/// A populated legacy tree, including a corrupt record that an ungated read
/// would quarantine by renaming it.
fn populated(root: &Path) -> (MetadataStore, SessionMetadata) {
    let legacy = MetadataStore::new(root);
    let mut meta = test_session_metadata(ID, "test", "/tmp", "running", CREATED, CREATED);
    meta.lifecycle = "alive".into();
    meta.lifecycle_phase = "active".into();
    meta.summary = Some("current work".into());
    legacy.try_write_session(&meta).unwrap();
    std::fs::write(legacy.sessions_dir().join("corrupt.json"), "{").unwrap();
    legacy
        .organization
        .write(ID, CREATED, SessionState::Closed)
        .unwrap();
    legacy
        .organization
        .set_managed_worktree(ID, CREATED, worktree())
        .unwrap();
    legacy.write_terminal_size(ID, 80, 24);
    (legacy, meta)
}

#[test]
fn every_json_session_method_refuses_without_touching_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let (legacy, meta) = populated(dir.path());
    let token = legacy.try_write_session_owned(&meta).unwrap().unwrap();
    let revision = legacy
        .try_read_revisioned_session(ID)
        .unwrap()
        .unwrap()
        .revision;
    let staged = super::super::session_transactions::StagedOutputRecency::prepare(
        &legacy.sessions_dir().join("stored.json"),
        ID,
        "2026-12-22T11:00:00Z",
    )
    .unwrap()
    .unwrap();
    let envelope: AgentPatchEnvelope = serde_json::from_value(serde_json::json!({
        "metadataRevision": "0",
        "patch": {"agentMetadata": {"summary": "patched"}},
    }))
    .unwrap();
    let report = HarnessSessionReport {
        harness_session_id: "native".into(),
        source: "codex_hook".into(),
        confidence: 1.0,
    };
    let inference: crate::peon::PeonInference =
        serde_json::from_value(serde_json::json!({"confidence": 0.9, "summary": "seen"})).unwrap();
    let provider = crate::providers::ProviderObservation {
        provider_id: "p".into(),
        provider_label: "P".into(),
        provider_model: None,
        provider_state: "active".into(),
    };
    #[cfg(unix)]
    let lease = crate::workspace_runtime::WorkspaceLease::acquire(dir.path()).unwrap();
    let before = tree(dir.path());

    let store = MetadataStore::with_storage(dir.path(), SessionStorage::ActivatedSql);
    let org = &store.organization;
    let persist_failed = |result| matches!(result, AttentionMergeResult::PersistFailed);
    let cases: Vec<(&str, Box<dyn Fn() -> bool + '_>)> = vec![
        // Session records: reads.
        (
            "read_all_sessions",
            Box::new(|| io_refused(store.read_all_sessions())),
        ),
        (
            "read_all_sessions corrupt",
            Box::new(|| io_refused(store.session_reader().try_read("corrupt"))),
        ),
        (
            "try_read",
            Box::new(|| io_refused(store.session_reader().try_read(ID))),
        ),
        (
            "read_session",
            Box::new(|| store.read_session(ID).is_none()),
        ),
        (
            "session_file_exists",
            Box::new(|| io_refused(store.session_file_exists(ID))),
        ),
        (
            "try_read_revisioned_session",
            Box::new(|| io_refused(store.try_read_revisioned_session(ID))),
        ),
        (
            "read_owned_attention",
            Box::new(|| io_refused(store.read_owned_attention(ID))),
        ),
        (
            "capture_summary_write_position",
            Box::new(|| io_refused(store.capture_summary_write_position(ID))),
        ),
        // Session records: writes.
        (
            "try_write_session",
            Box::new(|| io_refused(store.try_write_session(&meta))),
        ),
        (
            "try_write_session_owned",
            Box::new(|| io_refused(store.try_write_session_owned(&meta))),
        ),
        (
            "try_mutate_session_owned",
            Box::new(|| io_refused(store.try_mutate_session_owned(ID, |_| Ok(true)))),
        ),
        (
            "mutate_owned_attention",
            Box::new(|| io_refused(store.mutate_owned_attention(ID, &token, |_| Ok(true)))),
        ),
        (
            "try_write_session_if_owned_when",
            Box::new(|| io_refused(store.try_write_session_if_owned_when(&meta, &token, || true))),
        ),
        (
            "mutate_session",
            Box::new(|| transaction_refused(store.mutate_session(ID, WriteScope::ALL, |_| Ok(())))),
        ),
        (
            "mutate_session_optional",
            Box::new(|| {
                transaction_refused(
                    store.mutate_session_optional(ID, WriteScope::ALL, |_| Ok(true)),
                )
            }),
        ),
        (
            "mutate_session_decided",
            Box::new(|| {
                transaction_refused(store.mutate_session_decided(ID, |_| Ok(Some(WriteScope::ALL))))
            }),
        ),
        (
            "mutate_session_decided_before_replace",
            Box::new(|| {
                transaction_refused(store.mutate_session_decided_before_replace(
                    ID,
                    |_| Ok(Some(WriteScope::ALL)),
                    |_| Ok(()),
                ))
            }),
        ),
        (
            "try_update_session_scoped",
            Box::new(|| {
                transaction_refused(store.try_update_session_scoped(
                    ID,
                    &revision,
                    WriteScope::ALL,
                    |_| Ok(()),
                ))
            }),
        ),
        (
            "publish_output_recency",
            Box::new(|| transaction_refused(store.publish_output_recency(ID, &staged))),
        ),
        // Opens the record directory by descriptor rather than by path.
        #[cfg(unix)]
        (
            "try_publish_plain_last_input",
            Box::new(|| {
                transaction_refused(
                    store.try_publish_plain_last_input(ID, "typed", &lease, |_| true),
                )
            }),
        ),
        (
            "validate_agent_patch",
            Box::new(
                || matches!(store.validate_agent_patch(ID, &revision, &envelope.patch), Err(super::super::agent_patch::AgentPatchError::Io(error)) if is_refusal(&error)),
            ),
        ),
        (
            "apply_agent_patch",
            Box::new(
                || matches!(store.apply_agent_patch(ID, &revision, &envelope.patch), Err(super::super::agent_patch::AgentPatchError::Io(error)) if is_refusal(&error)),
            ),
        ),
        (
            "delete_session",
            Box::new(|| io_refused(store.delete_session(ID))),
        ),
        (
            "delete_session_using",
            Box::new(|| {
                io_refused(
                    store.delete_session_using(ID, |_| panic!("file removal must not start")),
                )
            }),
        ),
        // Merges report through their own result types; none may say accepted
        // or missing, and none may append its follow-up event.
        (
            "persist_provider_context",
            Box::new(|| {
                store.persist_provider_context(ID, &provider);
                true
            }),
        ),
        (
            "merge_harness_session_identity",
            Box::new(|| {
                matches!(
                    store
                        .merge_harness_session_identity(ID, &report, CREATED, false)
                        .result,
                    HarnessSessionMergeResult::PersistFailed
                )
            }),
        ),
        (
            "merge_agent_attention_with_plan_effect",
            Box::new(|| {
                persist_failed(
                    store
                        .merge_agent_attention_with_plan_effect(
                            ID,
                            "working",
                            Some("m"),
                            &PlanPathUpdate::Clear,
                            CREATED,
                            "agent",
                            1.0,
                            false,
                        )
                        .0,
                )
            }),
        ),
        (
            "merge_prompt_authority_wait",
            Box::new(|| persist_failed(store.merge_prompt_authority_wait(ID))),
        ),
        (
            "merge_prompt_authority_work_record",
            Box::new(|| {
                store
                    .merge_prompt_authority_work_record(ID)
                    .is_err_and(persist_failed)
            }),
        ),
        (
            "merge_prompt_authority_idle_record",
            Box::new(|| {
                store
                    .merge_prompt_authority_idle_record(ID)
                    .is_err_and(persist_failed)
            }),
        ),
        (
            "clear_prompt_authority_tuple",
            Box::new(|| persist_failed(store.clear_prompt_authority_tuple(ID))),
        ),
        (
            "retire_prompt_authority_native_id",
            Box::new(|| persist_failed(store.retire_prompt_authority_native_id(ID))),
        ),
        (
            "merge_peon_inference_with_history_policy_scoped",
            Box::new(|| {
                store
                    .merge_peon_inference_with_history_policy_scoped(
                        ID,
                        &inference,
                        CREATED,
                        None,
                        Some("seen"),
                        PeonAttentionPolicy::Infer,
                    )
                    .is_err()
            }),
        ),
        // Organization records.
        (
            "organization.read",
            Box::new(|| io_refused(org.read(ID, CREATED))),
        ),
        (
            "organization.read_details",
            Box::new(|| io_refused(org.read_details(ID, CREATED, true, false))),
        ),
        (
            "organization.state",
            Box::new(|| io_refused(org.state(ID, CREATED, true, false))),
        ),
        (
            "organization.write",
            Box::new(|| io_refused(org.write(ID, CREATED, SessionState::Archived))),
        ),
        (
            "organization.write_with_managed_worktree_at",
            Box::new(|| {
                io_refused(org.write_with_managed_worktree_at(
                    ID,
                    CREATED,
                    SessionState::Archived,
                    CREATED,
                    None,
                ))
            }),
        ),
        (
            "organization.set_managed_worktree",
            Box::new(|| io_refused(org.set_managed_worktree(ID, CREATED, worktree()))),
        ),
        (
            "organization.update_managed_worktree_cleanup",
            Box::new(|| {
                io_refused(org.update_managed_worktree_cleanup(
                    ID,
                    CREATED,
                    ManagedWorktreeCleanupStatus::Removed,
                    None,
                ))
            }),
        ),
        (
            "organization.has_active_managed_worktree",
            Box::new(|| io_refused(org.has_active_managed_worktree(ID, CREATED))),
        ),
        (
            "organization.removed_managed_worktree",
            Box::new(|| io_refused(org.removed_managed_worktree(ID, CREATED))),
        ),
        (
            "organization.set_favorited",
            Box::new(|| io_refused(org.set_favorited(ID, CREATED, true))),
        ),
        (
            "organization.remove",
            Box::new(|| io_refused(org.remove(ID))),
        ),
        (
            "organization.project",
            Box::new(|| {
                org.project(ID, CREATED, true, false, "")
                    .session_state_error
                    .is_some()
            }),
        ),
        (
            "organization.project absent record",
            Box::new(|| {
                let snapshot = org.snapshot_directory();
                org.project_with_snapshot("absent", CREATED, true, false, "", Some(&snapshot), None)
                    .session_state_error
                    .is_some()
            }),
        ),
        (
            "organization.project_with_deferred_token",
            Box::new(|| {
                let snapshot = org.snapshot_directory();
                org.project_with_deferred_token(
                    "absent",
                    CREATED,
                    true,
                    false,
                    "",
                    Some(&snapshot),
                    None,
                )
                .0
                .session_state_error
                .is_some()
            }),
        ),
    ];
    let mut accepted = Vec::new();
    let mut changed = Vec::new();
    let mut current = before.clone();
    for (name, refused) in cases {
        if !refused() {
            accepted.push(name);
        }
        let after = tree(dir.path());
        if after != current {
            changed.push(name);
        }
        current = after;
    }
    assert!(
        accepted.is_empty() && changed.is_empty(),
        "did not report the refusal: {accepted:?}; changed the legacy tree: {changed:?}"
    );
    assert!(current == before);
}

/// The callers that act on absence must see an error, not an empty workspace.
#[test]
fn workspace_owners_fail_closed_instead_of_seeing_no_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_support::test_app_state_with_workspace(dir.path());
    let root = {
        let mut guard = state.workspace.lock().unwrap();
        let ws = guard.as_mut().unwrap();
        let root = ws.metadata.root_path();
        // Only readable records, so nothing but the refusal can fail a listing.
        let (legacy, _) = populated(&root);
        std::fs::remove_file(legacy.sessions_dir().join("corrupt.json")).unwrap();
        std::fs::write(root.join("events/stored.ndjson"), "{}\n").unwrap();
        ws.metadata = MetadataStore::with_storage(&root, SessionStorage::ActivatedSql);
        root
    };
    let before = tree(&root);

    let listing =
        crate::session_projection::SessionProjection::new(state.clone()).stream_projection(false);
    assert!(
        matches!(
            listing,
            Err(crate::session_projection::ProjectionError::Io(error)) if is_refusal(&error)
        ),
        "the listing must report the refusal"
    );
    {
        let guard = state.workspace.lock().unwrap();
        let ws = guard.as_ref().unwrap();
        assert!(ws.metadata.must_preserve_attention(ID));
        assert!(!MetadataStore::new(&root).must_preserve_attention(ID));
        let error = crate::runtime::retention::delete_session_evidence(ws, ID, |_| {
            panic!("recommendation cleanup must not start")
        })
        .unwrap_err();
        assert!(!error.record_removed);
    }

    assert!(
        tree(&root) == before,
        "a refused owner changed the workspace"
    );
}

#[test]
fn a_same_workspace_reopen_keeps_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let store = MetadataStore::with_storage(dir.path(), SessionStorage::ActivatedSql);
    let reopened = store.reopen_with_shared_workspace_memory();
    assert_eq!(reopened.session_storage(), SessionStorage::ActivatedSql);
    assert!(io_refused(reopened.read_all_sessions()));
}

#[test]
fn external_file_methods_keep_working_beside_refused_records() {
    let dir = tempfile::tempdir().unwrap();
    populated(dir.path());
    let before = legacy_only(tree(dir.path()));
    let store = MetadataStore::with_storage(dir.path(), SessionStorage::ActivatedSql);

    let event: Event = serde_json::from_value(serde_json::json!({
        "type": "session.started", "timestamp": CREATED, "status": "running",
    }))
    .unwrap();
    store.try_append_event(ID, &event).unwrap();
    assert_eq!(store.read_events(ID).len(), 1);
    assert_eq!(store.read_terminal_size(ID), Some((80, 24)));
    let memory = WorkspaceMemory {
        last_active_session_id: Some(ID.into()),
        ..Default::default()
    };
    store.write_workspace_memory(&memory);
    store.clear_last_active_session_if_matches(ID).unwrap();
    assert_eq!(
        store
            .read_workspace_memory()
            .unwrap()
            .last_active_session_id,
        None
    );
    store.delete_events(ID).unwrap();
    assert!(store.read_events(ID).is_empty());
    assert_eq!(store.read_terminal_size(ID), None);

    assert_eq!(legacy_only(tree(dir.path())), before);
}

/// `JsonRecordDir` keeps the paths private, so a method can bypass the refusal
/// only by spelling a record directory itself. Each production file that does
/// so is listed with the number of lines and why it needs no selection check.
#[test]
fn only_reviewed_production_code_spells_a_session_record_directory() {
    let reviewed: BTreeMap<&str, usize> = BTreeMap::from([
        // The gate itself.
        ("metadata/session_storage.rs", 2),
        // Checks the selection before opening by descriptor.
        ("session_projection/cold_decode.rs", 3),
        ("metadata/session_transactions/plain_input.rs", 1),
        // Directory creation at open; skipped unless JSON is selected.
        ("session_application.rs", 2),
        // Called only when JSON is selected.
        ("migration.rs", 2),
        // Runs only after cutover evidence is proven absent.
        ("runtime/workspace_gc.rs", 2),
        // Change notifications; reads no record.
        ("workspace_updates.rs", 6),
        // Windows deletion binding; Windows cannot select SQL.
        ("workspace_runtime/cleanup_namespace.rs", 3),
        ("image_context/storage/windows.rs", 2),
        // Unrelated: API routes, stream payloads and coding-tool directories.
        ("http/api_auth.rs", 2),
        ("workspace_updates/split.rs", 1),
        ("runtime/codex_native/launch/quota.rs", 1),
        ("privacy_authority/verified_claude.rs", 2),
    ]);
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = BTreeMap::new();
    let mut pending = vec![source.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let name = path
                .strip_prefix(&source)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            // The cutover, backup and recovery owners read the legacy tree by design.
            if !name.ends_with(".rs") || name.contains("test") || name.starts_with("session_store/")
            {
                continue;
            }
            let count = record_directory_lines(&std::fs::read_to_string(&path).unwrap());
            if count > 0 {
                found.insert(name, count);
            }
        }
    }
    let reviewed: BTreeMap<String, usize> = reviewed
        .into_iter()
        .map(|(name, count)| (name.to_owned(), count))
        .collect();
    assert_eq!(
        found, reviewed,
        "use MetadataStore/OrganizationStore, or review the new path and list it here"
    );
}

/// Lines outside `#[cfg(..test..)]` modules that name a record directory. A
/// module ends at the closing brace on its own indentation, as rustfmt writes it.
fn record_directory_lines(source: &str) -> usize {
    let mut test_module: Option<String> = None;
    let mut test_attribute = false;
    let mut count = 0;
    for line in source.lines() {
        if let Some(end) = &test_module {
            if line == end {
                test_module = None;
            }
            continue;
        }
        let code = line.trim_start();
        if code.starts_with("#[") {
            test_attribute |= code.starts_with("#[cfg(") && code.contains("test");
            continue;
        }
        if test_attribute && code.contains("mod ") && code.ends_with('{') {
            let indent = &line[..line.len() - code.len()];
            test_module = Some(format!("{indent}}}"));
        } else if [
            "\"sessions\"",
            "\"sessions/",
            "\"session-state\"",
            "\"session-state/",
        ]
        .iter()
        .any(|name| line.contains(name))
        {
            count += 1;
        }
        test_attribute = false;
    }
    count
}

#[test]
fn a_method_that_joins_the_record_directory_itself_is_counted() {
    let bypass =
        "impl S {\n    fn peek(&self) {\n        self.root.join(\"sessions\");\n    }\n}\n";
    assert_eq!(record_directory_lines(bypass), 1);
    let test_only =
        format!("#[cfg(test)]\nmod tests {{\n    fn f() {{ r.join(\"sessions\"); }}\n}}\n{bypass}");
    assert_eq!(record_directory_lines(&test_only), 1);
}
