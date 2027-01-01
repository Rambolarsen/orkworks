//! First-report input and run effects for one retained-file task.
//! The reader supplies the resolved original assignment, scope, runtime
//! references and rows at H. These two changes alone cannot prove the
//! insert was absent, the history was complete or the report committed.
use super::super::{prepared, proof};
use super::{canonical, commit, domain, json, Binding, Value};
use crate::taskmaster::{
    child_sources::wire::identity,
    root_bootstrap::{
        self,
        wire::{digest, exact, id, list, number, sealed, sorted, tags, text},
    },
};
use std::collections::BTreeSet;

#[path = "history.rs"]
pub(in super::super) mod history;

pub(in super::super) struct Before<'a> {
    pub(in super::super) header: &'a Value,
    pub(in super::super) root: &'a Value,
    pub(in super::super) assignment: &'a Value,
    pub(in super::super) scope: &'a Value,
    pub(in super::super) parent: &'a Value,
    pub(in super::super) child: &'a Value,
    pub(in super::super) assessment: &'a Value,
    pub(in super::super) run: &'a Value,
}

const INPUT: &str = "research_control_inputs";
const RUN: &str = "research_run_controls";
const INPUT_DOMAIN: &str = "orkworks.preparation-input.v1";

impl Binding {
    // Resolve the report's own H and C even if the live header has advanced.
    pub(in super::super) fn input_changes(
        &self,
        before: &Before<'_>,
        inserted: &Value,
        updated: &Value,
    ) -> Option<[Value; 2]> {
        let next = &self.origin;
        if sequence(before.header)?.checked_add(1)? != sequence(next)?
            || before.header["storageEpoch"] != next["storageEpoch"]
        {
            return None;
        }
        let run_link = &before.run["value"]["lastCommit"];
        let input_link = &before.assessment["value"]["lastCommit"];
        retained_at(run_link, before.header)?;
        retained_at(input_link, run_link)?;

        let report = &self.source["reportIdentity"];
        let (old, new) = before.inputs(&self.source)?;
        let key = json!({"workspaceId":report["workspaceId"],"runId":report["runId"]});
        let run = before.run_body(report)?;
        if run["currentInput"] != pointer(&old.key, &old.value) {
            return None;
        }
        let advanced = advance_run(run, &new.key, &new.value)?;
        let prior = json!({"schemaVersion":1,"body":run});
        let final_run = json!({"schemaVersion":1,"body":advanced});

        check_row(before.assessment, INPUT, &old.key, &old.value, input_link)?;
        check_row(before.run, RUN, &key, &prior, run_link)?;
        check_row(inserted, INPUT, &new.key, &new.value, next)?;
        check_row(updated, RUN, &key, &final_run, next)?;
        Some([
            proof::insertion(INPUT, &new.key, new.value)?,
            prepared::replace(RUN, &key, prior, final_run)?,
        ])
    }
}

fn sequence(link: &Value) -> Option<u64> {
    commit(link).ok()?;
    link["commitSequence"].as_str()?.parse().ok()
}

fn retained_at(link: &Value, at: &Value) -> Option<()> {
    (link["storageEpoch"] == at["storageEpoch"] && (link == at || sequence(link)? < sequence(at)?))
        .then_some(())
}

// Only the outer link is excluded from a format-7 commitment. The full
// key and value, including that link, still have to fit their family limit.
fn check_row(row: &Value, table: &str, key: &Value, projected: &Value, link: &Value) -> Option<()> {
    exact(row, "table key value").ok()?;
    let mut value = projected.clone();
    value["lastCommit"] = link.clone();
    if row["table"] != table || row["key"] != *key || row["value"] != value {
        return None;
    }
    let max = if table == INPUT {
        64 * 1024
    } else {
        1024 * 1024
    };
    (canonical(&json!({"key":key,"value":value})).ok()?.len() <= max).then_some(())
}

struct Input {
    key: Value,
    value: Value,
}

fn pointer(key: &Value, value: &Value) -> Value {
    let mut pointer = key.clone();
    pointer["inputDigest"] = value["body"]["inputDigest"].clone();
    pointer
}

pub(in super::super) fn advance_run(run: &Value, key: &Value, value: &Value) -> Option<Value> {
    let mut advanced = run.clone();
    advanced["currentInput"] = pointer(key, value);
    advanced["runVersion"] = prepared::advance(&run["runVersion"])?;
    Some(advanced)
}

impl Input {
    fn derive(
        root: &Value,
        revision: u64,
        decision: &Value,
        mut records: Vec<Value>,
        producer: &Value,
    ) -> Option<Self> {
        let key = json!({
            "workspaceId":root["workspaceId"], "runId":root["runId"],
            "preparationRevision":revision, "inputRevision":revision,
        });
        let mut body = key.clone();
        body["schemaVersion"] = json!(1);
        body["goalDigest"] = root["goalDigest"].clone();
        body["bootstrapConfigurationDigest"] = root["bootstrapConfigurationDigest"].clone();
        body["decision"] = decision.clone();
        // Scope sorts last, after the optional report.
        records.push(json!({"kind":"research-scope","reference":decision["scope"]}));
        body["records"] = Value::Array(records);
        body["inputDigest"] = json!(domain(INPUT_DOMAIN, &body).ok()?);
        if canonical(&body).ok()?.len() > 32 * 1024 {
            return None;
        }
        Some(Self {
            key,
            value: json!({"schemaVersion":1,"body":body,"producer":producer}),
        })
    }
}

// Validate the retained lists without changing their order. Resolving each
// entry to a unique source in the history still belongs to the reader.
fn plans(run: &Value) -> Option<()> {
    let refs = list(&run["planReferences"], 16 * 64, 1).ok()?;
    let mut plans = BTreeSet::new();
    let mut revisions = BTreeSet::new();
    for p in refs {
        exact(
            p,
            "workspaceId runId planId planRevision planDefinitionDigest",
        )
        .ok()?;
        let plan = id(&p["planId"]).ok()?;
        let revision = number(&p["planRevision"], 1, 64).ok()?;
        digest(&p["planDefinitionDigest"]).ok()?;
        plans.insert(plan);
        if p["workspaceId"] != run["workspaceId"]
            || p["runId"] != run["runId"]
            || plans.len() > 16
            || !revisions.insert((plan, revision))
        {
            return None;
        }
    }
    (refs.contains(&run["currentPlan"])
        && (run["pendingPlan"].is_null() || refs.contains(&run["pendingPlan"])))
    .then_some(())
}

fn gates(run: &Value) -> Option<()> {
    run["stageContinueRequired"].as_bool()?;
    if !run["pendingClarification"].is_null() {
        return None;
    }
    if run["state"] == "paused" {
        tags(
            &run["pauseReason"],
            &[
                "stage_cancelled",
                "parent_ended",
                "workspace_changed",
                "sidecar_replaced",
            ],
        )
        .ok()?;
        tags(
            &run["resumeTarget"],
            &[
                "assessing",
                "awaiting_research_approval",
                "researching",
                "synthesizing",
                "awaiting_execution_approval",
            ],
        )
        .ok()?;
    } else if !run["pauseReason"].is_null() || !run["resumeTarget"].is_null() {
        return None;
    }
    let blockers = list(&run["blockers"], 16, 0).ok()?;
    sorted(blockers, Some("id")).ok()?;
    for b in blockers {
        exact(b, "id kind task detail").ok()?;
        id(&b["id"]).ok()?;
        tags(
            &b["kind"],
            &[
                "launch-interrupted",
                "source-changed",
                "capacity-exceeded",
                "profile-exit-required",
                "control-exhausted",
                "native-unavailable",
                "coordination-failure",
                "recovery-approval-required",
            ],
        )
        .ok()?;
        text(&b["detail"], 2048, 1).ok()?;
        let task = &b["task"];
        if !task.is_null() {
            exact(task, "workspaceId runId planId planRevision taskId").ok()?;
            id(&task["taskId"]).ok()?;
            if !run["planReferences"].as_array()?.iter().any(|plan| {
                ["workspaceId", "runId", "planId", "planRevision"]
                    .iter()
                    .all(|&k| task[k] == plan[k])
            }) {
                return None;
            }
        }
    }
    Some(())
}

impl Before<'_> {
    fn run_body(&self, report: &Value) -> Option<&Value> {
        let run = &self.run["value"]["body"];
        exact(run, prepared::RUN_FIELDS).ok()?;
        let plan = &self.assignment["plan"];
        plans(run)?;
        gates(run)?;
        if !run["parentRuntime"].is_null() {
            self.runtime(
                &run["parentRuntime"],
                "parent",
                &self.root["parentSessionId"],
            )?;
        }
        if run["schemaVersion"] != 1
            || run["profile"] != "single-task-retained-file-research-prefix-v1"
            || !matches!(
                run["state"].as_str()?,
                "researching" | "paused" | "blocked" | "awaiting_resume_approval"
            )
            || [
                "workspaceId",
                "runId",
                "parentSessionId",
                "runDefinitionDigest",
                "bootstrapConfigurationDigest",
                "repositoryBindingDigest",
                "sourceWorktreeBindingDigest",
            ]
            .iter()
            .any(|&k| run[k] != self.root[k])
            || ["workspaceId", "runId", "planId", "planRevision"]
                .iter()
                .any(|&k| plan[k] != report[k])
            || run["currentPlan"] != *plan
        {
            return None;
        }
        Some(run)
    }

    fn inputs(&self, source: &Value) -> Option<(Input, Input)> {
        root_bootstrap::run(self.root).ok()?;
        let report = &source["reportIdentity"];
        let frozen = &self.assignment["assignmentIdentity"];
        identity(frozen).ok()?;
        if ["workspaceId", "runId", "parentSessionId"]
            .iter()
            .any(|&k| frozen[k] != self.root[k])
            || [
                "workspaceId",
                "runId",
                "planId",
                "planRevision",
                "taskId",
                "reservationId",
                "configurationDigest",
                "childSessionId",
            ]
            .iter()
            .any(|&k| frozen[k] != report[k])
        {
            return None;
        }
        // The historical assessment can belong to an earlier parent generation.
        self.runtime(self.parent, "parent", &frozen["parentSessionId"])?;
        self.runtime(self.child, "child", &frozen["childSessionId"])?;
        if self.child["sidecarGeneration"] != report["sidecarGeneration"]
            || self.child["launchGeneration"] != report["launchGeneration"]
        {
            return None;
        }

        // Before the first selection this prefix has a fresh parent assessment
        // at k/k. In the new manifest the decision still names k, never k+1.
        let decision = &self.assessment["value"]["body"]["decision"];
        let k = Self::assessment_revision(decision, &self.assignment["scope"], 63)?;
        let mut records = self.records(frozen)?;
        let old = Input::derive(self.root, k, decision, records.clone(), self.parent)?;
        records.push(json!({"kind":"research-report","source":source}));
        let new = Input::derive(self.root, k + 1, decision, records, self.child)?;
        Some((old, new))
    }

    fn assessment_revision(decision: &Value, reference: &Value, max: u64) -> Option<u64> {
        exact(
            decision,
            "schemaVersion inputRevision clarificationNeeded researchNeeded reasons scope",
        )
        .ok()?;
        if decision["schemaVersion"] != 1
            || decision["clarificationNeeded"] != false
            || decision["researchNeeded"] != true
            || decision["scope"] != *reference
        {
            return None;
        }
        for reason in list(&decision["reasons"], 16, 1).ok()? {
            text(reason, 2048, 1).ok()?;
        }
        number(&decision["inputRevision"], 2, max).ok()
    }

    fn runtime(&self, reference: &Value, kind: &str, session: &Value) -> Option<()> {
        exact(
            reference,
            "kind workspaceId runId sessionId sidecarGeneration launchGeneration attachmentDigest",
        )
        .ok()?;
        for field in ["sidecarGeneration", "launchGeneration", "attachmentDigest"] {
            digest(&reference[field]).ok()?;
        }
        (reference["kind"] == kind
            && reference["sessionId"] == *session
            && reference["workspaceId"] == self.root["workspaceId"]
            && reference["runId"] == self.root["runId"])
            .then_some(())
    }

    fn records(&self, frozen: &Value) -> Option<Vec<Value>> {
        let task = &self.scope["task"];
        let config = &self.assignment["configuration"];
        if task
            .as_object()?
            .iter()
            .any(|(key, value)| frozen[key] != *value)
            || *config
                != json!({
                    "task":task, "configurationId":frozen["configurationId"],
                    "configurationDigest":frozen["configurationDigest"]
                })
        {
            return None;
        }
        self.scope_records(self.scope, &self.assignment["scope"], config)
    }

    fn scope_records(
        &self,
        scope: &Value,
        reference: &Value,
        config: &Value,
    ) -> Option<Vec<Value>> {
        exact(
            scope,
            "schemaVersion task repositoryBindingDigest sourceWorktreeBindingDigest captures questions excerpts scopeDigest",
        ).ok()?;
        let task = &scope["task"];
        exact(task, "workspaceId runId planId planRevision taskId").ok()?;
        if scope["schemaVersion"] != 1
            || canonical(scope).ok()?.len() > 32768
            || config["task"] != *task
            || scope["repositoryBindingDigest"] != self.root["repositoryBindingDigest"]
            || scope["sourceWorktreeBindingDigest"] != self.root["sourceWorktreeBindingDigest"]
            || *reference != json!({"task":task,"scopeDigest":scope["scopeDigest"]})
        {
            return None;
        }
        sealed(scope, "scopeDigest", "orkworks.research-task-scope.v1").ok()?;
        let captures = list(&scope["captures"], 16, 1).ok()?;
        sorted(captures, Some("sourceId")).ok()?;
        let mut ordered = Vec::new();
        for capture in captures {
            exact(capture, "task sourceId captureDigest").ok()?;
            id(&capture["sourceId"]).ok()?;
            digest(&capture["captureDigest"]).ok()?;
            if capture["task"] != *task {
                return None;
            }
            let record = json!({"kind":"research-capture","reference":capture});
            ordered.push((canonical(&record).ok()?, record));
        }
        // Scope order is by source ID. Input records of the same kind use
        // canonical record bytes, which can give a different order.
        ordered.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut records = vec![json!({"kind":"configuration","reference":config})];
        records.extend(ordered.into_iter().map(|(_, record)| record));
        Some(records)
    }
}
