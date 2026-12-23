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
        AttentionMutation::ResetTopic { summary: seen },
        AttentionMutation::ResetTopic { summary: None },
        AttentionMutation::IdleTimeout,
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
