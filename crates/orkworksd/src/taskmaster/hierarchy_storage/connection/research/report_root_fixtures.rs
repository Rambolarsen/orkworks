//! The published join and admission examples provide independent source,
//! draft, receipt and artifact bytes. Only the excluded commit links change
//! when those records enter the synthetic format-7 proof timeline.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::sync::OnceLock;

pub(super) const SUBJECT: &str =
    "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-1";

pub(super) struct Root {
    pub(super) source: Value,
    pub(super) draft: Value,
    pub(super) draft_at: u64,
    pub(super) pending: bool,
    pub(super) summary_before: Option<[u64; 3]>,
    pub(super) artifacts: Vec<Row>,
    pub(super) reserved: Value,
    pub(super) parents: Vec<(u64, Value)>,
}

fn parse(s: &Value) -> Value {
    serde_json::from_str(s.as_str().unwrap()).unwrap()
}

pub(super) fn example_row(state: &str, table: &str, run: &str) -> Value {
    static EXAMPLES: OnceLock<Value> = OnceLock::new();
    let examples = EXAMPLES.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/root-preparation-effects.json"
        )))
        .unwrap()
    });
    let snapshot = examples["states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == state)
        .unwrap();
    let row = snapshot["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| {
            r["table"] == table
                && (table == "root_drafts" || parse(&r["keyCanonical"])["runId"] == run)
        })
        .unwrap();
    parse(&row["valueCanonical"])
}

fn original(run: &str) -> (Value, Value) {
    if matches!(run, custody::owners::PEER | SUBJECT) {
        let state = if run == SUBJECT {
            "other-draft"
        } else {
            "target-draft"
        };
        return (
            example_row("target-admitted", "root_preparations", run),
            example_row(state, "root_drafts", run),
        );
    }
    static JOIN: OnceLock<Value> = OnceLock::new();
    let vectors = &JOIN.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/root-preparation-join-vectors.json"
        )))
        .unwrap()
    })["vectors"];
    let value = |kind: &str| {
        parse(
            &vectors
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["kind"] == kind)
                .unwrap()["canonical"],
        )
    };
    (value("source-row"), value("draft-row"))
}

pub(super) fn source(run: &str) -> Value {
    original(run).0
}

fn retained(table: &'static str, key: Value, run: &Value, committed: Value) -> Row {
    Row {
        table,
        key,
        run: run.clone(),
        committed,
    }
}

pub(super) fn effect(r: &Row) -> Value {
    insert(&json!({"table":r.table, "key":r.key, "value":r.committed}))
}

impl Root {
    pub(super) fn new(seed: &Row, runtime: Option<(u64, Value)>) -> Self {
        // A damaged run ID may still have the intact peer's source.
        let id = seed.key["runId"].as_str().unwrap();
        let owner = if runtime.is_some() || id == SUBJECT {
            id
        } else {
            custody::owners::PEER
        };
        let (mut source, mut draft) = original(owner);
        for v in [&mut source, &mut draft] {
            v.as_object_mut().unwrap().remove("lastCommit").unwrap();
        }
        source["receipt"]
            .as_object_mut()
            .unwrap()
            .remove("commit")
            .unwrap();
        let d = &draft["draft"];
        let reserved = json!({"schemaVersion":1, "attachment":{
            "schemaVersion":1,"kind":"reserved","workspaceId":d["workspaceId"],
            "runId":d["runId"],"parentSessionId":d["parentSessionId"],
            "rootAssignmentId":d["rootAssignmentId"],
            "bootstrapConfigurationDigest":d["runDefinition"]["bootstrapConfigurationDigest"]
        }});
        Self {
            artifacts: Self::artifacts(&source["bootstrap"]),
            source,
            draft,
            draft_at: match owner {
                custody::owners::PEER => PEER_DRAFT,
                SUBJECT => SUBJECT_DRAFT,
                _ => DRAFT,
            },
            pending: false,
            summary_before: None,
            reserved,
            parents: runtime.into_iter().collect(),
        }
    }

    pub(super) fn start_peer(&mut self, at: u64, sidecar: &str, launch: &str) {
        let mut current = self.reserved.clone();
        let parent = &mut current["attachment"];
        parent["kind"] = json!("attached");
        parent["sidecarGeneration"] = json!(sidecar.repeat(64));
        parent["launchGeneration"] = json!(launch.repeat(64));
        self.parents.push((at, current));
    }

    pub(super) fn peer_runtime(key: &Value, current: &Value) -> Row {
        let parent = &current["attachment"];
        let runtime = json!({"kind":"parent","workspaceId":key["workspaceId"],"runId":key["runId"],
            "sessionId":parent["parentSessionId"],"sidecarGeneration":parent["sidecarGeneration"],
            "launchGeneration":parent["launchGeneration"]});
        let body = json!({"schemaVersion":1,"kind":"parent","parent":parent});
        let digest = domain("orkworks.research-source-runtime-attachment.v1", &body).unwrap();
        retained(
            "research_runtime_attachments",
            runtime,
            key,
            json!({"schemaVersion":1,"body":body,"digest":digest}),
        )
    }

    pub(super) fn parent_at(&self, run: &Value, through: u64) -> Row {
        let current = self
            .parents
            .iter()
            .rev()
            .find(|(seq, _)| *seq <= through)
            .map_or(&self.reserved, |(_, body)| body);
        retained(
            "parent_attachments",
            self.source["bootstrap"]["parentSessionId"].clone(),
            run,
            current.clone(),
        )
    }

    pub(super) fn source_row(&self) -> Row {
        let b = &self.source["bootstrap"];
        let run = json!({"workspaceId":b["workspaceId"],"runId":b["runId"]});
        retained("root_preparations", run.clone(), &run, self.source.clone())
    }

    fn artifacts(b: &Value) -> Vec<Row> {
        let run = json!({"workspaceId":b["workspaceId"],"runId":b["runId"]});
        let mut rows = vec![];
        static ARTIFACTS: OnceLock<Value> = OnceLock::new();
        let artifacts = &ARTIFACTS.get_or_init(|| {
            serde_json::from_str(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/validation/root-bootstrap-vectors.json"
            )))
            .unwrap()
        })["retainedArtifacts"];
        for r in b["capabilityEvidence"]["references"].as_array().unwrap() {
            let artifact = artifacts
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["contentDigest"] == r["contentDigest"])
                .unwrap();
            let bytes = artifact["content"].as_str().unwrap().as_bytes();
            let mut key = run.clone();
            key["referenceId"] = r["id"].clone();
            rows.push(retained(
                "preparation_artifacts",
                key,
                &run,
                json!({
                    "schemaVersion":1,"contentDigest":artifact["contentDigest"],
                    "sizeBytes":bytes.len().to_string(),"contentBase64":STANDARD.encode(bytes)
                }),
            ));
        }
        rows
    }

    pub(super) fn pending_row(&self) -> Row {
        let d = &self.draft["draft"];
        retained(
            "root_drafts",
            d["workspaceId"].clone(),
            &json!({"workspaceId":d["workspaceId"],"runId":d["runId"]}),
            self.draft.clone(),
        )
    }

    pub(super) fn admission(&self, seed: &Row) -> [Value; 4] {
        let b = &self.source["bootstrap"];
        let mut consume =
            insert(&json!({"table":"root_drafts","key":b["workspaceId"],"value":self.draft}));
        consume["beforeDigest"] = consume["afterDigest"].take();
        [
            consume,
            effect(seed),
            insert(&json!({"table":"root_preparations","key":seed.key,"value":self.source})),
            self.parent_insert(&self.reserved),
        ]
    }

    fn parent_insert(&self, body: &Value) -> Value {
        insert(
            &json!({"table":"parent_attachments","key":self.source["bootstrap"]["parentSessionId"],"value":body}),
        )
    }

    pub(super) fn replacement(&self, seq: u64) -> Option<Value> {
        let i = self.parents.iter().position(|(at, _)| *at == seq)?;
        let previous = self.parents[..i].last().map_or(&self.reserved, |(_, v)| v);
        let mut replacement = self.parent_insert(&self.parents[i].1);
        replacement["beforeDigest"] = self.parent_insert(previous)["afterDigest"].take();
        Some(replacement)
    }
}
