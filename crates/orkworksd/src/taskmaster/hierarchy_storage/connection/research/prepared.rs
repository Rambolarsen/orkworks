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

pub(super) const RUN_FIELDS: &str = "schemaVersion profile workspaceId runId parentSessionId runDefinitionDigest bootstrapConfigurationDigest repositoryBindingDigest sourceWorktreeBindingDigest runVersion state currentInput planReferences currentPlan pendingPlan parentRuntime blockers stageContinueRequired pendingClarification pauseReason resumeTarget";

pub(super) const COUNT: &str = "summary-row-count";
pub(super) const ROWS: &str = "summary-row-bytes";
pub(super) const LINEAGE: &str = "summary-lineage-bytes";

pub(super) fn summary_cap(resource: &str) -> Option<u64> {
    match resource {
        COUNT => Some(4096),
        ROWS => Some(256 * 1024 * 1024),
        LINEAGE => Some(64 * 1024 * 1024),
        _ => None,
    }
}

pub(super) fn replace(table: &str, key: &Value, before: Value, after: Value) -> Option<Value> {
    let mut change = insertion(table, key, after)?;
    change["beforeDigest"] =
        json!(domain(ROW_DOMAIN, &json!({"table":table,"key":key,"body":before})).ok()?);
    Some(change)
}

// The same projected bodies feed both the attachment proof and the
// subsequent child start. Only the session is a new control at attachment.
pub(super) struct PreparedControl<'a> {
    pub(super) table: &'static str,
    pub(super) key: &'a Value,
    original: Option<Value>,
    pub(super) prepared: Value,
}

impl ResearchPreparation {
    pub(super) fn prepared_changes(
        &self,
        charge: &mut super::accounting::Charge,
    ) -> Option<Vec<Value>> {
        let mut changes = Vec::new();
        for row in self.prepared_controls(charge)? {
            changes.push(match row.original {
                Some(old) => replace(row.table, row.key, old, row.prepared)?,
                None => insertion(row.table, row.key, row.prepared)?,
            });
        }
        self.append_summary(&mut changes)?;
        Some(changes)
    }

    pub(super) fn prepared_controls(
        &self,
        charge: &mut super::accounting::Charge,
    ) -> Option<Vec<PreparedControl<'_>>> {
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
        let mut rows = Vec::with_capacity(4);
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
                "run"=>(RUN_FIELDS,1024),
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
            let original = wrapper(body);
            if name == "plan" {
                number(&body["planVersion"], 1, 2_147_483_647).ok()?;
                if body["plan"] != *key || body["status"] != "active" || body["task"] != *task {
                    return None;
                }
                // The unchanged plan is part of the retained control floor.
                charge.record(key, Some(&original), &original)?;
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
            let next = wrapper(&next);
            charge.record(key, Some(&original), &next)?;
            rows.push(PreparedControl {
                table,
                key: &snapshot["key"],
                original: Some(original),
                prepared: next,
            });
        }
        let session = json!({
            "schemaVersion":1,"task":task,"reservation":reservation,
            "assignmentIdentity":self.frozen,"attachmentId":self.attachment["attachmentId"],
            "sessionId":self.frozen["childSessionId"],"producerRevision":"1",
            "state":"prepared","runtime":null
        });
        let session = wrapper(&session);
        charge.record(task, None, &session)?;
        rows.push(PreparedControl {
            table: "research_session_states",
            key: task,
            original: None,
            prepared: session,
        });
        Some(rows)
    }

    fn append_summary(&self, changes: &mut Vec<Value>) -> Option<()> {
        let usage = &self.summary_usage;
        if usage.predecessor != self.authorization["body"]["intent"]["expectedCommit"] {
            return None;
        }
        usage.append_initial(
            &self.frozen,
            &self.source["criteria"],
            &self.source["rubric"],
            changes,
        )
    }
}

impl SummaryUsage {
    // Both root and child admissions compare the original M0 with the
    // three counters at their own predecessor, never a later summary.
    pub(super) fn append_initial(
        &self,
        identity: &Value,
        criteria: &Value,
        rubric: &Value,
        changes: &mut Vec<Value>,
    ) -> Option<()> {
        let material = initial_material(identity, criteria, rubric)?;
        let row = json!({"schemaVersion":1,"assignmentIdentity":identity,"summaryRevision":"1",
            "state":{"kind":"current","material":material}});
        let resources = [
            (COUNT, self.count, 1),
            (ROWS, self.row_bytes, canonical(&row).ok()?.len() as u64),
            (
                LINEAGE,
                self.lineage_bytes,
                canonical(&material).ok()?.len() as u64,
            ),
        ];
        let mut fits = true;
        for (resource, used, delta) in resources {
            let cap = summary_cap(resource)?;
            if used > cap {
                return None;
            }
            fits &= used.checked_add(delta)? <= cap;
        }
        let summary = if fits {
            for (resource, used, delta) in resources {
                let key = json!({"owner":{"kind":"workspace","workspaceId":identity["workspaceId"]},"resource":resource});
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
        changes.push(insertion("summary_state", identity, summary)?);
        Some(())
    }
}

// Admission and retained reviews bind the same immutable snapshots.
pub(super) fn snapshot_digests(source: &Value, rubric: &Value) -> Option<(String, String)> {
    validate_rubric(rubric).ok()?;
    let mut snapshot = source.clone();
    criteria(&snapshot, false).ok()?;
    snapshot
        .as_array_mut()?
        .sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Some((
        domain("orkworks.criteria-snapshot.v1", &snapshot).ok()?,
        domain("orkworks.rubric-snapshot.v1", rubric).ok()?,
    ))
}

pub(in crate::taskmaster) fn initial_material(
    identity: &Value,
    source: &Value,
    rubric: &Value,
) -> Option<Value> {
    let (criteria_digest, rubric_digest) = snapshot_digests(source, rubric)?;
    let mut outcomes = BTreeMap::new();
    let mut add = |target: Value| {
        outcomes.insert(
            canonical(&target).ok()?,
            json!({"target":target,"disposition":"unassessed"}),
        );
        Some(())
    };
    for c in source.as_array()? {
        if c["requirement"] == "required" {
            add(json!({"kind":"criterion","id":c["id"]}))?;
        }
    }
    for d in rubric["dimensions"].as_array()? {
        add(json!({"kind":"quality-dimension","id":d["id"]}))?;
    }
    add(json!({"kind":"rating"}))?;
    Some(json!({
        "schemaVersion":1,"assignmentIdentity":identity,"accepted":{"kind":"none"},
        "criteriaSnapshotDigest":criteria_digest,
        "rubricSnapshotDigest":rubric_digest,
        "overall":"unassessed","requiredOutcomes":outcomes.into_values().collect::<Vec<_>>(),"requiredFindings":[]
    }))
}

fn wrapper(body: &Value) -> Value {
    json!({"schemaVersion":1,"body":body})
}

pub(super) fn advance(version: &Value) -> Option<Value> {
    Some(json!(number(version, 1, 2_147_483_646).ok()? + 1))
}
