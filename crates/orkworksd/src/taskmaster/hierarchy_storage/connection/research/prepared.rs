//! Reconstruct original attachment effects from the allocated prestate.
//! The qualified reader must still verify the captured control origins,
//! complete source configuration and workspace ledgers at that predecessor.
use super::{
    commit, domain, exact, number,
    proof::{insertion, ROW_DOMAIN},
    ResearchPreparation,
};
use crate::taskmaster::{
    child_sources::wire::criteria,
    root_bootstrap::{source::validate_rubric, wire::canonical},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) struct SummaryUsage {
    pub(super) predecessor: Value,
    pub(super) count: u64,
    pub(super) row_bytes: u64,
    pub(super) lineage_bytes: u64,
}

const COUNT: &str = "summary-row-count";
const ROWS: &str = "summary-row-bytes";
const LINEAGE: &str = "summary-lineage-bytes";

pub(super) fn owned(change: &Value) -> bool {
    match change["table"].as_str() {
        Some(
            "summary_state"
            | "pending_material"
            | "research_session_states"
            | "research_launch_controls"
            | "research_task_controls"
            | "research_run_controls"
            | "research_plan_controls"
            | "research_runtime_attachments",
        ) => true,
        Some("quota_usage") => matches!(
            change["key"]["resource"].as_str(),
            Some(COUNT | ROWS | LINEAGE | "summary-pending-count")
        ),
        _ => false,
    }
}

fn replace(table: &str, key: &Value, before: Value, after: Value) -> Option<Value> {
    let mut change = insertion(table, key, after)?;
    change["beforeDigest"] =
        json!(domain(ROW_DOMAIN, &json!({"table":table,"key":key,"body":before})).ok()?);
    Some(change)
}

impl ResearchPreparation {
    pub(super) fn prepared_changes(&self) -> Option<Vec<Value>> {
        let intent = &self.authorization["body"]["intent"];
        let controls = &intent["controls"];
        let reservation = &self.source["reservation"];
        let task = &reservation["task"];
        let run = json!({"workspaceId":self.workspace_id,"runId":self.frozen["runId"]});
        exact(controls, "run plan task launch").ok()?;
        let predecessor = &intent["expectedCommit"];
        commit(predecessor).ok()?;
        let latest = predecessor["commitSequence"]
            .as_str()?
            .parse::<u64>()
            .ok()?;
        let mut changes = Vec::new();
        for (name, table, key) in [
            ("run", "research_run_controls", &run),
            ("plan", "research_plan_controls", &self.source["plan"]),
            ("task", "research_task_controls", task),
            ("launch", "research_launch_controls", task),
        ] {
            let snapshot = &controls[name];
            let value = &snapshot["value"];
            exact(snapshot, "table key value").ok()?;
            exact(value, "schemaVersion body lastCommit").ok()?;
            let link = &value["lastCommit"];
            commit(link).ok()?;
            let seq = link["commitSequence"].as_str()?.parse::<u64>().ok()?;
            let (fields,kib)=match name {
                "run"=>("schemaVersion profile workspaceId runId parentSessionId runDefinitionDigest bootstrapConfigurationDigest repositoryBindingDigest sourceWorktreeBindingDigest runVersion state currentInput planReferences currentPlan pendingPlan parentRuntime blockers stageContinueRequired pendingClarification pauseReason resumeTarget",1024),
                "plan"=>("schemaVersion plan planVersion status latestApproval task replaces",16),
                "task"=>("schemaVersion task taskVersion status reservation coordinationResult",16),
                "launch"=>("schemaVersion task reservation admission phase allocation attachmentId spawnRuntime observedDirectories interruptedAt reasonCode",32),
                _=>return None,
            };
            exact(&value["body"], fields).ok()?;
            let body = &value["body"];
            if seq > latest
                || (seq == latest && link != predecessor)
                || canonical(snapshot).ok()?.len() > kib * 1024
                || snapshot["table"] != table
                || snapshot["key"] != *key
                || value["schemaVersion"] != 1
                || body["schemaVersion"] != 1
                || value["lastCommit"]["storageEpoch"] != intent["storageEpoch"]
            {
                return None;
            }
            if name == "plan" {
                number(&body["planVersion"], 1, 2_147_483_647).ok()?;
                if body["plan"] != *key || body["status"] != "active" || body["task"] != *task {
                    return None;
                }
                continue;
            }
            let mut next = body.clone();
            match name {
                "run" => {
                    if body["workspaceId"] != self.workspace_id
                        || body["runId"] != self.frozen["runId"]
                        || body["state"] != "researching"
                        || body["blockers"] != json!([])
                        || body["stageContinueRequired"] != false
                        || [
                            "pendingPlan",
                            "pendingClarification",
                            "pauseReason",
                            "resumeTarget",
                        ]
                        .iter()
                        .any(|&k| !body[k].is_null())
                        || body["parentSessionId"] != self.frozen["parentSessionId"]
                        || body["currentPlan"] != self.source["plan"]
                        || body["parentRuntime"] != intent["authority"]["parentRuntime"]
                    {
                        return None;
                    }
                    next["runVersion"] = advance(&body["runVersion"])?;
                }
                "task" => {
                    if body["task"] != *task
                        || body["reservation"] != *reservation
                        || body["status"] != "launching"
                        || body["coordinationResult"] != Value::Null
                    {
                        return None;
                    }
                    next["taskVersion"] = advance(&body["taskVersion"])?;
                }
                "launch" => {
                    // matches_authorization has already joined the allocated
                    // launch to the frozen reservation and allocation.
                    if [
                        "attachmentId",
                        "spawnRuntime",
                        "interruptedAt",
                        "reasonCode",
                    ]
                    .iter()
                    .any(|&k| body.get(k) != Some(&Value::Null))
                    {
                        return None;
                    }
                    next["phase"] = json!("prepared");
                    next["attachmentId"] = self.attachment["attachmentId"].clone();
                }
                _ => return None,
            }
            changes.push(replace(table, key, wrapper(body), wrapper(&next))?);
        }
        let session = json!({
            "schemaVersion":1,"task":task,"reservation":reservation,
            "assignmentIdentity":self.frozen,"attachmentId":self.attachment["attachmentId"],
            "sessionId":self.frozen["childSessionId"],"producerRevision":"1",
            "state":"prepared","runtime":null
        });
        changes.push(insertion(
            "research_session_states",
            task,
            wrapper(&session),
        )?);
        self.append_summary(&mut changes)?;
        Some(changes)
    }

    fn append_summary(&self, changes: &mut Vec<Value>) -> Option<()> {
        let usage = &self.summary_usage;
        if usage.predecessor != self.authorization["body"]["intent"]["expectedCommit"] {
            return None;
        }
        let material = self.initial_material()?;
        let row = json!({"schemaVersion":1,"assignmentIdentity":self.frozen,"summaryRevision":"1",
            "state":{"kind":"current","material":material}});
        let resources = [
            (COUNT, usage.count, 1, 4096),
            (
                ROWS,
                usage.row_bytes,
                canonical(&row).ok()?.len() as u64,
                256 * 1024 * 1024,
            ),
            (
                LINEAGE,
                usage.lineage_bytes,
                canonical(&material).ok()?.len() as u64,
                64 * 1024 * 1024,
            ),
        ];
        let mut fits = true;
        for (_, used, delta, cap) in resources {
            if used > cap {
                return None;
            }
            fits &= used.checked_add(delta)? <= cap;
        }
        let summary = if fits {
            for (resource, used, delta, _) in resources {
                let key = json!({"owner":{"kind":"workspace","workspaceId":self.workspace_id},"resource":resource});
                let counters = |n: u64| json!({"used":n.to_string(),"reserved":"0"});
                changes.push(replace(
                    "quota_usage",
                    &key,
                    counters(used),
                    counters(used + delta),
                )?);
            }
            // checkpoint.applied and outer lastCommit are excluded from the
            // original row commitment. They are not copied from a later head.
            json!({"subjectRevision":"1","row":row,"checkpoint":{"summaryRevision":"1","material":material},"admission":"initialized"})
        } else {
            json!({"subjectRevision":"1","row":null,"checkpoint":null,"admission":"never-initialized"})
        };
        changes.push(insertion("summary_state", &self.frozen, summary)?);
        Some(())
    }

    fn initial_material(&self) -> Option<Value> {
        let rubric = &self.source["rubric"];
        validate_rubric(rubric).ok()?;
        let mut snapshot = self.source["criteria"].clone();
        criteria(&snapshot, false).ok()?;
        snapshot
            .as_array_mut()?
            .sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        let mut outcomes = BTreeMap::new();
        let mut add = |target: Value| {
            outcomes.insert(
                canonical(&target).ok()?,
                json!({"target":target,"disposition":"unassessed"}),
            );
            Some(())
        };
        for c in snapshot.as_array()? {
            if c["requirement"] == "required" {
                add(json!({"kind":"criterion","id":c["id"]}))?;
            }
        }
        for d in rubric["dimensions"].as_array()? {
            add(json!({"kind":"quality-dimension","id":d["id"]}))?;
        }
        add(json!({"kind":"rating"}))?;
        Some(json!({
            "schemaVersion":1,"assignmentIdentity":self.frozen,"accepted":{"kind":"none"},
            "criteriaSnapshotDigest":domain("orkworks.criteria-snapshot.v1",&snapshot).ok()?,
            "rubricSnapshotDigest":domain("orkworks.rubric-snapshot.v1",rubric).ok()?,
            "overall":"unassessed","requiredOutcomes":outcomes.into_values().collect::<Vec<_>>(),"requiredFindings":[]
        }))
    }
}

fn wrapper(body: &Value) -> Value {
    json!({"schemaVersion":1,"body":body})
}

fn advance(version: &Value) -> Option<Value> {
    Some(json!(number(version, 1, 2_147_483_646).ok()? + 1))
}
