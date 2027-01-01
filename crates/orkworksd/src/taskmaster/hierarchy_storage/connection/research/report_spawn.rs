//! Reconstruct the original successful start from the prepared child.
//! Only the intent link is supplied separately. The ordinary bridge and
//! immutable runtime must both identify the reporter at the same commit.
use super::super::super::{
    accounting::Charge,
    ledger::sequence,
    prepared::{advance, replace},
};
use super::{
    attachment::byte_change, BTreeMap, Binding, Budget, CustodyRow, ResearchPreparation, Selection,
    Value,
};
use serde_json::json;

const RUN: &str = "research_run_controls";
const TASK: &str = "research_task_controls";
const LAUNCH: &str = "research_launch_controls";
const SESSION: &str = "research_session_states";
const CONTROL: &str = "child-control-retained-bytes";

// This prefix has no child restart before H. History::verify validates
// the full runtime body and input producer, and Evidence::verify checks
// the exact insertion against the same physical row.
fn runtime<'a>(
    p: &ResearchPreparation,
    child: &Value,
    rows: &'a [CustodyRow],
) -> Option<&'a CustodyRow> {
    // A replacement sidecar cannot inherit this preparation or its
    // authority. A resumed ordinary session needs separate evidence.
    if child["sidecarGeneration"] != p.authorization["body"]["permit"]["sidecarGeneration"] {
        return None;
    }
    let mut matching = rows.iter().filter(|row| {
        row.table == "research_runtime_attachments"
            && row.key["kind"] == "child"
            && (row.key["runId"] == p.frozen["runId"]
                || row.key["sessionId"] == p.frozen["childSessionId"])
    });
    let row = matching.next()?;
    let mut reference = row.key.clone();
    reference["attachmentDigest"] = row.committed["digest"].clone();
    (matching.next().is_none() && reference == *child).then_some(row)
}

#[derive(Default)]
struct Step {
    changes: Vec<Value>,
    charge: Charge,
}

impl Step {
    fn update(&mut self, table: &str, key: &Value, old: Value, new: &Value) -> Option<()> {
        self.charge.record(key, Some(&old), new)?;
        self.changes.push(replace(table, key, old, new.clone())?);
        Some(())
    }

    fn balance(&mut self, owner: &Value, old: u64, cap: u64, budget: &mut Budget) -> Option<u64> {
        let next = self.charge.apply(old, cap)?;
        if old != next {
            self.changes
                .push(byte_change(CONTROL, owner.clone(), old, next, budget)?);
        }
        Some(next)
    }
}

pub(super) fn require<'a>(
    p: &ResearchPreparation,
    report: &Binding,
    selection: &Selection<'_>,
    rows: &'a [CustodyRow],
    pending_at: u64,
    membership: &mut BTreeMap<u64, Vec<Value>>,
    budget: &mut Budget,
) -> Option<&'a CustodyRow> {
    let before = &selection.before;
    let child = before.child;
    let start = runtime(p, child, rows)?;
    let started_at = sequence(&start.origin)?;
    if sequence(&p.commit)? >= pending_at
        || pending_at >= started_at
        || before.run["value"]["lastCommit"] != start.origin
    {
        return None;
    }

    let mut prepared = Charge::default();
    let mut pending = Step::default();
    let mut started = Step::default();
    for row in p.prepared_controls(&mut prepared)? {
        let mut prior = row.prepared;
        if row.table != SESSION {
            let mut next = prior.clone();
            let body = &mut next["body"];
            match row.table {
                RUN => body["runVersion"] = advance(&body["runVersion"])?,
                TASK => body["taskVersion"] = advance(&body["taskVersion"])?,
                LAUNCH => {
                    body["phase"] = json!("spawn-pending");
                    body["spawnRuntime"] = json!({
                        "sidecarGeneration":child["sidecarGeneration"],
                        "launchGeneration":child["launchGeneration"]
                    });
                }
                _ => return None,
            }
            pending.update(row.table, row.key, prior, &next)?;
            prior = next;
        }
        let mut next = prior.clone();
        let body = &mut next["body"];
        match row.table {
            RUN => {
                body["runVersion"] = advance(&body["runVersion"])?;
                if *body != before.run["value"]["body"] {
                    return None;
                }
            }
            TASK => {
                body["taskVersion"] = advance(&body["taskVersion"])?;
                body["status"] = json!("running");
                if body["taskVersion"] != report.task_version {
                    return None;
                }
            }
            LAUNCH => body["phase"] = json!("running"),
            SESSION => {
                body["state"] = json!("nonterminal");
                body["producerRevision"] = json!("2");
                body["runtime"] = child.clone();
            }
            _ => return None,
        }
        started.update(row.table, row.key, prior, &next)?;
    }

    // Runtime is already a required immutable insertion. Charge it once,
    // at success only. Earlier peer costs remain in the workspace pool.
    started.charge.record(&start.key, None, &start.committed)?;
    let usage = &p.retained_usage.as_ref()?.control;
    let run = json!({"kind":"run","workspaceId":p.workspace_id,"runId":p.frozen["runId"]});
    let workspace = json!({"kind":"workspace","workspaceId":p.workspace_id});
    for (owner, old, cap) in [
        (run, usage.run, 8 * 1024 * 1024),
        (workspace, usage.workspace, 64 * 1024 * 1024),
    ] {
        let attached = prepared.apply(old, cap)?;
        let proposed = pending.balance(&owner, attached, cap, budget)?;
        started.balance(&owner, proposed, cap, budget)?;
    }
    membership
        .entry(pending_at)
        .or_default()
        .extend(pending.changes);
    membership
        .entry(started_at)
        .or_default()
        .extend(started.changes);
    Some(start)
}

// An unexpected write in a separate, otherwise required proof cannot
// insert a second launch or replace the original controls across a gap.
pub(super) fn unexpected(p: &ResearchPreparation, change: &Value, publishing: bool) -> bool {
    let key = &change["key"];
    let run = &p.frozen["runId"];
    match change["table"].as_str() {
        Some(TASK | LAUNCH | SESSION | "research_plan_controls") => key["runId"] == *run,
        Some(RUN) => !publishing && key["runId"] == *run,
        Some("quota_usage") => {
            !publishing && key["resource"] == CONTROL && key["owner"]["runId"] == *run
        }
        _ => false,
    }
}

#[test]
fn the_first_start_cannot_move_to_another_sidecar_or_choose_between_children() {
    let p = super::super::super::tests::fixture();
    let original = &p.authorization["body"]["permit"]["sidecarGeneration"];
    let row = |generation: &Value| CustodyRow {
        table: "research_runtime_attachments",
        key: json!({"kind":"child","workspaceId":p.workspace_id,"runId":p.frozen["runId"],
            "sessionId":p.frozen["childSessionId"],"sidecarGeneration":generation,
            "launchGeneration":"d".repeat(64)}),
        committed: json!({"digest":"a".repeat(64)}),
        origin: Value::Null,
    };
    for generation in [original, &json!("9".repeat(64))] {
        let mut reference = row(generation).key;
        reference["attachmentDigest"] = json!("a".repeat(64));
        assert_eq!(
            runtime(&p, &reference, &[row(generation)]).is_some(),
            generation == original
        );
        let mut other = row(generation);
        other.key["launchGeneration"] = json!("f".repeat(64));
        assert!(runtime(&p, &reference, &[row(generation), other]).is_none());
    }
}
