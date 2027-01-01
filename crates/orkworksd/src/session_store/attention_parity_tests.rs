//! Every attention and input rule must leave the same record in both stores.
use super::worker::SessionStore;
use crate::metadata::attention_mutations::{
    AgentAttention, AttentionMutation, CommittedInputEvidence, OverrideChange, PromptStatus,
    SeenSummary,
};
use crate::metadata::internal_mutations::{Disposition, InternalMutation};
use crate::metadata::{MetadataStore, PlanPathUpdate, SessionMetadata};
use crate::session_application::ManualAttention;
use serde_json::{json, Value};

const CREATED: &str = "2026-01-01T00:00:00Z";
const ALERT_AT: &str = "2026-01-02T00:00:00Z";

fn record(id: &str, source: &str, status: &str) -> Value {
    let mut record = super::tests::document(id);
    record.as_object_mut().unwrap().remove("futureExtension");
    for (field, value) in [
        ("status", json!("running")),
        ("lifecycle", json!("alive")),
        ("lifecyclePhase", json!("active")),
        ("observedStatus", json!(status)),
        (
            "attention",
            json!(crate::metadata::canonical_attention(Some(status))),
        ),
        ("attentionSource", json!(source)),
        ("attentionOrigin", json!(source)),
        ("attentionConfidence", json!(0.8)),
        ("attentionUpdatedAt", json!(ALERT_AT)),
        ("needsUserInput", json!(true)),
        ("detectedQuestion", json!("Continue?")),
        ("suggestedOptions", json!(["Yes", "No"])),
        ("summary", json!("Earlier work")),
        ("summarySource", json!("peon")),
        ("summaryConfidence", json!(0.7)),
        ("summaryObservedAt", json!(CREATED)),
    ] {
        record[field] = value;
    }
    record
}

fn agent(source: &str, status: &str, message: Option<&str>) -> AgentAttention {
    AgentAttention {
        status: status.into(),
        message: message.map(str::to_owned),
        plan_path: PlanPathUpdate::Unchanged,
        timestamp: "2026-01-03T00:00:00Z".into(),
        source: source.into(),
        confidence: 1.0,
        activate_work_hook: false,
    }
}

fn mutations(seen: Option<SeenSummary>) -> Vec<AttentionMutation> {
    let input = |codex_permission_owned, harness_permission_owned, is_elicitation| {
        AttentionMutation::CommittedInput(CommittedInputEvidence {
            codex_permission_owned,
            harness_permission_owned,
            is_elicitation,
            active_work_hook: true,
            observed_status: Some("waiting_for_input".into()),
            attention: Some("needs_you".into()),
        })
    };
    let label = |from_initial_prompt| AttentionMutation::PeonInputLabel {
        label: "Fix the parser".into(),
        from_initial_prompt,
        contextual: true,
    };
    let topic = |label_worthy, summary| AttentionMutation::UserInputTopic {
        line: "fix the failing parser test".into(),
        label_worthy,
        summary,
    };
    let replaced = seen.clone().map(|_| {
        let mut other = record("other", "peon", "working");
        other["summary"] = json!("Another summary");
        SeenSummary::read(&serde_json::from_value(other).unwrap()).unwrap()
    });
    vec![
        AttentionMutation::Agent(agent("agent", "waiting_for_input", Some("Need a decision"))),
        AttentionMutation::Agent(AgentAttention {
            plan_path: PlanPathUpdate::Set("docs/plan.md".into()),
            activate_work_hook: true,
            ..agent("codex_hook", "working", None)
        }),
        AttentionMutation::Agent(AgentAttention {
            plan_path: PlanPathUpdate::Clear,
            ..agent("opencode_hook", "idle", None)
        }),
        AttentionMutation::Agent(agent("antigravity_hook", "blocked", None)),
        AttentionMutation::Agent(agent("debug", "failed", None)),
        AttentionMutation::Prompt(PromptStatus::Wait),
        AttentionMutation::Prompt(PromptStatus::Work),
        AttentionMutation::Prompt(PromptStatus::Idle),
        AttentionMutation::ClearPrompt,
        AttentionMutation::RetirePromptIdentity,
        input(false, false, false),
        input(true, false, true),
        input(false, true, true),
        label(false),
        label(true),
        topic(true, seen.clone()),
        topic(false, replaced),
        AttentionMutation::ResetTopic {
            summary: seen,
            keep_label: false,
        },
        AttentionMutation::ResetTopic {
            summary: None,
            keep_label: false,
        },
        AttentionMutation::ResetTopic {
            summary: None,
            keep_label: true,
        },
        AttentionMutation::IdleTimeout,
        AttentionMutation::CommittedWorking,
        AttentionMutation::TerminalStatus {
            observed: Some("waiting_for_input"),
            origin: "codex_terminal",
        },
        AttentionMutation::TerminalStatus {
            observed: None,
            origin: "process",
        },
        AttentionMutation::Override(OverrideChange::Set(ManualAttention::Blocked)),
        AttentionMutation::Override(OverrideChange::Automatic),
        AttentionMutation::Override(OverrideChange::DismissPeon {
            attention_updated_at: ALERT_AT.into(),
        }),
        AttentionMutation::ClaudeDisarmResume {
            bound: "native-1".into(),
        },
        AttentionMutation::ClaudeRetireIdentity {
            retired: "native-1".into(),
        },
    ]
}

fn fixtures() -> Vec<Value> {
    let mut all = Vec::new();
    for source in ["user", "agent", "peon", "process", "unknown"] {
        for status in ["waiting_for_input", "working"] {
            all.push(record("session", source, status));
        }
    }
    let resume = |state: &str, latest: bool| {
        json!({"state": state, "preferredStrategy": "exact",
               "harnessSessionId": "native-1", "latestFallback": latest})
    };
    let mut armed = record("session", "process", "waiting_for_input");
    armed["harnessId"] = json!("claude-code");
    armed["resume"] = resume("available", true);
    let mut disarmed = armed.clone();
    disarmed["resume"] = resume("unavailable", false);
    let mut placeholder = record("session", "peon", "working");
    placeholder["label"] = json!(crate::session_types::placeholder_label("session"));
    placeholder["labelSource"] = json!("placeholder");
    let mut bootstrap = placeholder.clone();
    bootstrap["label"] = json!("Bootstrap prompt");
    bootstrap["labelSource"] = json!("initial_prompt");
    bootstrap["labelFromInitialPrompt"] = json!(true);
    let mut named = record("session", "agent", "idle");
    named["label"] = json!("My title");
    named["labelSource"] = json!("user");
    let mut opencode = record("session", "agent", "waiting_for_input");
    opencode["harnessId"] = json!("opencode");
    opencode["summary"] = json!("OpenCode is asking for an answer");
    opencode["summarySource"] = json!("agent");
    opencode["planPath"] = json!({"relativePath": "old.md", "source": "hook_reported"});
    let mut ended = record("session", "peon", "waiting_for_input");
    ended["status"] = json!("ended");
    ended["lifecycle"] = json!("dead");
    ended["lifecyclePhase"] = json!("ended");
    all.extend([
        armed,
        disarmed,
        placeholder,
        bootstrap,
        named,
        opencode,
        ended,
    ]);
    all
}

fn without_clocks(mut record: Value) -> Value {
    for clock in ["attentionUpdatedAt", "workMetadataUpdatedAt"] {
        record.as_object_mut().unwrap().remove(clock);
    }
    record
}

#[tokio::test]
async fn every_attention_rule_leaves_the_same_record_in_both_stores() {
    let dir = tempfile::tempdir().unwrap();
    let mut accepted = std::collections::BTreeSet::new();
    let mut case = 0;
    let sql = SessionStore::initialize(dir.path().join("sql"), "/workspace".into())
        .await
        .unwrap();
    let files = MetadataStore::new(&dir.path().join("files"));
    for fixture in fixtures() {
        let meta: SessionMetadata = serde_json::from_value(fixture.clone()).unwrap();
        for (rule, intent) in mutations(SeenSummary::read(&meta)).into_iter().enumerate() {
            case += 1;
            let id = format!("session-{case}");
            let mut start = fixture.clone();
            if start["label"] == json!(crate::session_types::placeholder_label("session")) {
                start["label"] = json!(crate::session_types::placeholder_label(&id));
            }
            start["id"] = json!(id);
            files
                .try_write_session(&serde_json::from_value(start.clone()).unwrap())
                .unwrap();
            sql.create(start).await.unwrap();
            let context = format!("{intent:?} on {fixture}");

            let (saved, effect) = files.apply_attention(&id, || intent.clone()).unwrap();
            let outcome = sql
                .mutate_internal(
                    id.clone(),
                    CREATED.into(),
                    None,
                    InternalMutation::Attention(intent),
                )
                .await
                .unwrap();

            let Disposition::Attention(sql_effect) = outcome.decision.disposition else {
                panic!("wrong disposition for {context}");
            };
            assert_eq!(sql_effect, effect, "{context}");
            assert_eq!(outcome.document.is_some(), saved.is_some(), "{context}");
            if saved.is_some() {
                accepted.insert(rule);
            }
            let json: Value = serde_json::from_slice(
                &std::fs::read(files.sessions_dir().join(format!("{id}.json"))).unwrap(),
            )
            .unwrap();
            let stored = sql.get(id).await.unwrap().unwrap();
            if saved.is_some() {
                assert_eq!(without_clocks(stored), without_clocks(json), "{context}");
            }
        }
    }
    // A rule nothing accepts would pass above without being compared.
    assert_eq!(accepted.len(), mutations(None).len());
    sql.close().await.unwrap();
}

#[tokio::test]
async fn a_replaced_session_and_a_non_finite_confidence_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let sql = SessionStore::initialize(dir.path().into(), "/workspace".into())
        .await
        .unwrap();
    sql.create(record("session", "peon", "working"))
        .await
        .unwrap();
    let before = sql.get("session".into()).await.unwrap().unwrap();
    let apply = |created: &str, intent| {
        sql.mutate_internal(
            "session".into(),
            created.into(),
            None,
            InternalMutation::Attention(intent),
        )
    };

    let replaced = apply("2026-01-09T00:00:00Z", AttentionMutation::ClearPrompt).await;
    assert!(matches!(replaced, Err(super::StoreError::Conflict)));
    let mut report = agent("agent", "idle", None);
    report.confidence = f64::NAN;
    let invalid = apply(CREATED, AttentionMutation::Agent(report)).await;
    assert!(matches!(invalid, Err(super::StoreError::Invalid(_))));

    assert_eq!(sql.get("session".into()).await.unwrap().unwrap(), before);
    sql.close().await.unwrap();
}

/// The descriptive and running-session writers, through the owners production uses for JSON.
#[tokio::test]
async fn descriptive_and_runtime_writes_leave_the_same_record_in_both_stores() {
    use crate::metadata::agent_patch::AgentPatchEnvelope;
    use crate::metadata::internal_mutations::{apply_user_title, PeonPolicy};
    use crate::metadata::session_transactions::{
        RevisionedSession, StagedOutputRecency, WriteScope,
    };
    use crate::metadata::{PlanReference, PlanSource};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = git2::Repository::init(&root).unwrap();
    let sig = git2::Signature::now("test", "test@example.com").unwrap();
    let tree = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree).unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
        .unwrap();
    std::fs::create_dir(root.join("specs")).unwrap();
    std::fs::write(root.join("specs/plan.md"), "# Plan\n").unwrap();
    let sql = SessionStore::initialize(dir.path().join("sql"), "/workspace".into())
        .await
        .unwrap();
    let files = MetadataStore::new(&dir.path().join("files"));
    let provider = crate::providers::ProviderObservation {
        provider_id: "local".into(),
        provider_label: "Local".into(),
        provider_model: Some("small".into()),
        provider_state: "healthy".into(),
    };
    let plan = PlanReference {
        worktree_root: Some("/workspace".into()),
        relative_path: "specs/plan.md".into(),
        source: PlanSource::UserSelected,
    };
    let work = json!({"task": "Move the port", "nextAction": null, "workPhase": "debugging",
        "blockerDescription": "Port taken", "failedCommand": "make", "failedTest": null});
    let patches = [
        json!({"attentionState": {"observedStatus": "waiting_for_input", "needsUserInput": true,
            "detectedQuestion": "Which port?", "suggestedOptions": ["80"]}}),
        json!({"attentionState": {"observedStatus": null, "needsUserInput": null,
            "detectedQuestion": null, "suggestedOptions": null}}),
        json!({"agentMetadata": {"workFields": work, "summary": "Port is taken"}}),
        json!({"agentMetadata": {"summary": null, "planPath": "specs/plan.md"}}),
        json!({"agentMetadata": {"planPath": null}}),
    ];
    let simple = [
        InternalMutation::UserTitle {
            title: Some("My title".into()),
        },
        InternalMutation::UserTitle { title: None },
        InternalMutation::ProviderContext(provider),
        InternalMutation::PlanPath(plan),
        InternalMutation::OutputRecency("2026-01-03T00:00:00Z".into()),
        InternalMutation::HarnessReport {
            report: crate::metadata::HarnessSessionReport {
                harness_session_id: "native-one".into(),
                source: "claude_hook".into(),
                confidence: 0.98,
            },
            timestamp: CREATED.into(),
            allow_codex_identity_replacement: false,
        },
        InternalMutation::Peon {
            inference: crate::peon::parse_inference(
                r#"{"observedStatus":"waiting_for_input","needsUserInput":true,
                "detectedQuestion":"Which port?","workPhase":"debugging","confidence":0.8}"#,
            )
            .unwrap(),
            timestamp: "2026-01-03T00:00:00Z".into(),
            provider: None,
            history_summary: Some("Moved the port".into()),
            policy: PeonPolicy::Infer,
        },
    ];
    let (mut case, mut saved, mut refused) = (0, 0, 0);
    let mut accepted = std::collections::BTreeSet::new();
    for fixture in fixtures() {
        for rule in 0..simple.len() + patches.len() {
            case += 1;
            let id = format!("session-{case}");
            let mut start = fixture.clone();
            start["id"] = json!(id);
            start["cwd"] = json!(root);
            files
                .try_write_session(&serde_json::from_value(start.clone()).unwrap())
                .unwrap();
            sql.create(start).await.unwrap();
            let context = format!("rule {rule} on {fixture}");
            let before = sql.get(id.clone()).await.unwrap().unwrap();
            let (expected, intent, written) = if let Some(intent) = simple.get(rule) {
                let written = match intent {
                    InternalMutation::UserTitle { title } => files
                        .mutate_session(&id, WriteScope::NONE, |meta| {
                            apply_user_title(meta, title.as_deref()).map(|_| ())
                        })
                        .is_ok(),
                    InternalMutation::ProviderContext(provider) => {
                        files.persist_provider_context(&id, provider);
                        true
                    }
                    InternalMutation::PlanPath(plan) => files
                        .mutate_session(&id, WriteScope::NONE, |meta| {
                            meta.plan_path = Some(plan.clone());
                            Ok(())
                        })
                        .is_ok(),
                    InternalMutation::OutputRecency(timestamp) => {
                        let path = files.sessions_dir().join(format!("{id}.json"));
                        let staged = StagedOutputRecency::prepare(&path, &id, timestamp);
                        files
                            .publish_output_recency(&id, &staged.unwrap().unwrap())
                            .is_ok()
                    }
                    InternalMutation::HarnessReport {
                        report, timestamp, ..
                    } => files
                        .merge_harness_session_identity(&id, report, timestamp, false)
                        .identity
                        .is_some(),
                    InternalMutation::Peon {
                        inference,
                        timestamp,
                        history_summary,
                        policy,
                        ..
                    } => files
                        .merge_peon_inference_with_history_policy_scoped(
                            &id,
                            inference,
                            timestamp,
                            None,
                            history_summary.as_deref(),
                            policy.borrowed(),
                        )
                        .is_ok(),
                    _ => unreachable!(),
                };
                (None, Ok(intent.clone()), written)
            } else {
                let envelope = |revision: &Value| -> AgentPatchEnvelope {
                    let patch = &patches[rule - simple.len()];
                    serde_json::from_value(json!({"metadataRevision": revision, "patch": patch}))
                        .unwrap()
                };
                let current = files.try_read_revisioned_session(&id).unwrap().unwrap();
                let json = envelope(&json!(current.revision));
                let written = files
                    .apply_agent_patch(&id, &json.metadata_revision, &json.patch)
                    .is_ok();
                let AgentPatchEnvelope {
                    metadata_revision,
                    patch,
                } = envelope(&before["metadataRevision"]);
                let record: RevisionedSession = serde_json::from_value(before.clone()).unwrap();
                let documents = &files.branch_documents;
                let paths = patch.resolve(&record, &metadata_revision, || false, documents);
                let intent = paths.map(|paths| InternalMutation::AgentPatch {
                    patch: Box::new(patch),
                    paths,
                });
                (Some(metadata_revision), intent, written)
            };
            assert_eq!(intent.is_ok(), written, "{context}");
            let Ok(intent) = intent else {
                refused += 1;
                continue;
            };
            let outcome = sql.mutate_internal(id.clone(), CREATED.into(), expected, intent);
            assert!(outcome.await.unwrap().document.is_some(), "{context}");
            saved += 1;
            accepted.insert(rule);
            let json = std::fs::read(files.sessions_dir().join(format!("{id}.json"))).unwrap();
            let stored = sql.get(id).await.unwrap().unwrap();
            let comparable = |record: Value| {
                let mut record = without_clocks(record);
                let fields = record.as_object_mut().unwrap();
                // Set to the moment of each write, or counted by each store.
                for field in ["lastActivity", "summaryObservedAt", "metadataRevision"] {
                    fields.remove(field);
                }
                if let Some(checkpoint) = fields.get_mut("handoverCheckpoint") {
                    checkpoint.as_object_mut().unwrap().remove("observedAt");
                }
                record
            };
            assert_eq!(
                comparable(stored),
                comparable(serde_json::from_slice(&json).unwrap()),
                "{context}"
            );
        }
    }
    assert_eq!(accepted, (0..simple.len() + patches.len()).collect());
    assert!(saved > refused && refused > 0, "{saved} {refused}");
    sql.close().await.unwrap();
}

/// Starting, ending and resuming, through the owners production uses for JSON.
#[tokio::test]
async fn lifecycle_rules_leave_the_same_record_in_both_stores() {
    use crate::metadata::lifecycle_mutations::LifecycleMutation;
    use crate::metadata::session_transactions::WriteScope;
    use crate::startup_failure::{StartupFailure, StartupFailureCode, StartupOperation};
    let dir = tempfile::tempdir().unwrap();
    let sql = SessionStore::initialize(dir.path().join("sql"), "/workspace".into())
        .await
        .unwrap();
    let files = MetadataStore::new(&dir.path().join("files"));
    let failure = StartupFailure::new(
        StartupFailureCode::ProcessSpawnFailed,
        StartupOperation::Launch,
    );
    let transition = |status: &str, startup_failure| LifecycleMutation::Transition {
        status: status.into(),
        had_live_handle: true,
        already_ending: false,
        live_phase: Some(
            if status == "running" {
                "active"
            } else {
                "ending"
            }
            .into(),
        ),
        resume: None,
        resumed_from: None,
        timestamp: ALERT_AT.into(),
        startup_failure,
    };
    let resume = |exact: bool| LifecycleMutation::Resume {
        exact,
        resume: Some(crate::harness::ResumeMemory {
            state: crate::harness::ResumeState::Available,
            preferred_strategy: crate::harness::ResumeStrategy::Exact,
            harness_session_id: exact.then(|| "native-one".into()),
            latest_fallback: false,
            last_seen_at: None,
        }),
        resume_options: vec![],
        resumed_from: Some("earlier".into()),
        timestamp: ALERT_AT.into(),
    };
    let rules = [
        transition("running", None),
        transition("ended", None),
        transition("error", Some(failure)),
        resume(true),
        resume(false),
    ];
    let mut accepted = [0; 5];
    for (number, fixture) in fixtures().into_iter().enumerate() {
        for (rule, intent) in rules.iter().enumerate() {
            let id = format!("session-{number}-{rule}");
            let context = format!("rule {rule} on {fixture}");
            let mut start = fixture.clone();
            start["id"] = json!(id);
            files
                .try_write_session(&serde_json::from_value(start.clone()).unwrap())
                .unwrap();
            sql.create(start).await.unwrap();
            let mut applied = false;
            let written = files.mutate_session_optional(&id, WriteScope::ATTENTION, |meta| {
                applied = intent.apply(meta).is_some();
                Ok(applied)
            });
            assert!(written.is_ok(), "{context}");
            let intent = InternalMutation::Lifecycle(intent.clone());
            let outcome = sql.mutate_internal(id.clone(), CREATED.into(), None, intent);
            let saved = outcome.await.unwrap().document.is_some();
            assert_eq!(saved, applied, "{context}");
            if !applied {
                continue;
            }
            accepted[rule] += 1;
            let json = std::fs::read(files.sessions_dir().join(format!("{id}.json"))).unwrap();
            let mut json: Value = serde_json::from_slice(&json).unwrap();
            let mut stored = sql.get(id).await.unwrap().unwrap();
            for record in [&mut json, &mut stored] {
                record.as_object_mut().unwrap().remove("metadataRevision");
            }
            assert_eq!(
                stored.get("startupFailure").is_some(),
                rule == 2,
                "{context}"
            );
            assert_eq!(without_clocks(stored), without_clocks(json), "{context}");
        }
    }
    assert!(accepted.iter().all(|count| *count > 0), "{accepted:?}");
    sql.close().await.unwrap();
}

#[tokio::test]
async fn antigravity_hook_identity_retention_matches_across_stores() {
    use crate::metadata::{HarnessSessionMergeResult, HarnessSessionReport};

    let dir = tempfile::tempdir().unwrap();
    let sql = SessionStore::initialize(dir.path().join("sql"), "/workspace".into())
        .await
        .unwrap();
    let files = MetadataStore::new(&dir.path().join("files"));

    let id = "antigravity-parity-session";
    let mut start = record(id, "process", "idle");
    start["harnessId"] = json!("antigravity");
    files
        .try_write_session(&serde_json::from_value(start.clone()).unwrap())
        .unwrap();
    sql.create(start).await.unwrap();

    let reports = [
        (
            HarnessSessionReport {
                harness_session_id: "agy-root-1".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            CREATED,
            HarnessSessionMergeResult::Accepted,
        ),
        (
            HarnessSessionReport {
                harness_session_id: "agy-child-2".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            ALERT_AT,
            HarnessSessionMergeResult::IgnoredIdentityChange,
        ),
        (
            HarnessSessionReport {
                harness_session_id: "agy-root-1".into(),
                source: "antigravity_hook".into(),
                confidence: 0.98,
            },
            "2026-01-03T00:00:00Z",
            HarnessSessionMergeResult::IgnoredUnchanged,
        ),
    ];

    for (report, timestamp, expected) in reports {
        let json_outcome = files.merge_harness_session_identity(id, &report, timestamp, false);
        let sql_outcome = sql
            .mutate_internal(
                id.into(),
                CREATED.into(),
                None,
                InternalMutation::HarnessReport {
                    report: report.clone(),
                    timestamp: timestamp.into(),
                    allow_codex_identity_replacement: false,
                },
            )
            .await
            .unwrap();
        let Disposition::HarnessReport(sql_result) = sql_outcome.decision.disposition else {
            panic!("wrong disposition for Antigravity harness report");
        };
        assert_eq!(json_outcome.result, expected);
        assert_eq!(sql_result, expected);

        let mut json_doc: Value = serde_json::from_slice(
            &std::fs::read(files.sessions_dir().join(format!("{id}.json"))).unwrap(),
        )
        .unwrap();
        let mut sql_doc = sql.get(id.into()).await.unwrap().unwrap();
        for doc in [&mut json_doc, &mut sql_doc] {
            doc.as_object_mut().unwrap().remove("metadataRevision");
        }
        assert_eq!(without_clocks(sql_doc), without_clocks(json_doc));
    }

    sql.close().await.unwrap();
}
