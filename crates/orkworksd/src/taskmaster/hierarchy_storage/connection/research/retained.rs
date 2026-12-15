//! The qualified reader supplies two complete projections across all retained
//! families at H. It validates source codecs, original links, row exclusions
//! and run ownership before projecting. The index must be independent of the
//! committed rows being counted. These are private logical ranges, not SQL.
use super::{
    accounting::Pool,
    discovery::{traverse, Budget, Inventory, Page},
    domain, exact, id,
    proof::ROW_DOMAIN,
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Retained {
    pub(super) index: Vec<Page<Entry>>,
    pub(super) rows: Vec<Page<Row>>,
}

pub(super) struct Entry {
    pub(super) table: &'static str,
    pub(super) key: Vec<u8>,
    pub(super) run: Value,
    pub(super) digest: String,
}

pub(super) struct Row {
    pub(super) table: &'static str,
    pub(super) key: Value,
    pub(super) run: Value,
    pub(super) committed: Value,
}

#[derive(Default)]
struct Balances {
    source: Pool,
    control: Pool,
    preparation: Pool,
    report: Pool,
}

impl Balances {
    fn pool(&mut self, row: &Row) -> Option<&mut Pool> {
        match row.table {
            "root_drafts"
            | "root_preparations"
            | "run_states"
            | "parent_attachments"
            | "preparation_artifacts" => Some(&mut self.preparation),
            "report_heads" | "report_receipts" => Some(&mut self.report),
            "objects" if row.key["kind"] == "research-report" => Some(&mut self.report),
            "research_objects" => match row.key["kind"].as_str()? {
                "research-source-capture"
                | "research-source-scope"
                | "research-source-configuration"
                | "research-source-plan"
                | "research-source-evidence"
                | "research-assignment-source"
                | "research-review-input"
                | "research-execution-plan"
                | "research-execution-assignment-source" => Some(&mut self.source),
                _ => None,
            },
            "ordinary_child_lineage"
            | "research_plan_approvals"
            | "research_reservations"
            | "research_allocations"
            | "research_attachments"
            | "research_preparation_authorizations"
            | "research_execution_plan_approvals"
            | "research_execution_reservations" => Some(&mut self.source),
            "research_control_inputs"
            | "research_runtime_attachments"
            | "research_run_controls"
            | "research_plan_controls"
            | "research_task_controls"
            | "research_launch_controls"
            | "research_session_states"
            | "research_collections"
            | "research_expectations"
            | "research_turn_completions"
            | "research_coordination_receipts"
            | "research_recovery_decisions"
            | "research_lifecycle_state"
            | "research_summaries"
            | "research_lifecycle_records"
            | "research_reviews"
            | "research_clarification_requests"
            | "research_clarification_answers" => Some(&mut self.control),
            _ => None,
        }
    }
}

impl Row {
    // The qualified owner validates full source codecs, report histories,
    // artifact reference sets and links. Join their accounting owners here.
    fn check_owner(&self, local: bool, parent: &Value) -> Option<()> {
        let key = &self.key;
        let value = &self.committed;
        let owner = match self.table {
            "root_drafts" => {
                if local || key != &self.run["workspaceId"] {
                    return None;
                }
                &value["draft"]
            }
            "root_preparations" | "run_states" | "parent_attachments" => {
                let body = match self.table {
                    "root_preparations" => {
                        if value["receipt"].get("commit").is_some() {
                            return None;
                        }
                        &value["bootstrap"]
                    }
                    "run_states" => &value["state"],
                    _ => &value["attachment"],
                };
                if self.table == "parent_attachments" {
                    if key != &body["parentSessionId"] {
                        return None;
                    }
                } else if key != &self.run {
                    return None;
                }
                if local && &body["parentSessionId"] != parent {
                    return None;
                }
                body
            }
            "preparation_artifacts" | "report_heads" => key,
            "report_receipts" => &key["stream"],
            "objects" => &key["identity"],
            _ => return Some(()),
        };
        (owner["workspaceId"] == self.run["workspaceId"] && owner["runId"] == self.run["runId"])
            .then_some(())
    }
}

impl ResearchPreparation {
    pub(super) fn check_retained(&self, inventory: &Inventory, budget: &mut Budget) -> Option<()> {
        let view = &inventory.view;
        let retained = &inventory.retained;
        let usage = self.retained_usage.as_ref()?;
        let mut index = BTreeMap::new();
        traverse(&retained.index, view, budget, |entry, b| {
            b.charge(entry.table.len())?;
            b.charge(entry.key.len())?;
            // The lookup owns a second copy of each captured index key.
            b.charge(entry.key.len())?;
            b.charge(entry.digest.len())?;
            b.json(&entry.run)?;
            exact(&entry.run, "workspaceId runId").ok()?;
            id(&entry.run["runId"]).ok()?;
            if entry.run["workspaceId"] != view.workspace {
                return None;
            }
            index
                .insert((entry.table, entry.key.clone()), entry)
                .is_none()
                .then_some(())
        })?;
        let mut required = BTreeMap::new();
        for (table, key, body) in [
            (
                "research_reservations",
                &self.reservation_key,
                &self.reservation,
            ),
            (
                "research_allocations",
                &self.allocation_key,
                &self.allocation,
            ),
        ] {
            required.insert(
                (table, canonical(key).ok()?),
                json!({"schemaVersion":1,"body":body}),
            );
        }
        for (table, key, value) in self.approved.rows()? {
            required.insert((table, canonical(&key).ok()?), value);
        }
        let intent = &self.authorization["body"]["intent"];
        for name in ["run", "plan", "task", "launch"] {
            let c = &intent["controls"][name];
            required.insert(
                (c["table"].as_str()?, canonical(&c["key"]).ok()?),
                json!({"schemaVersion":1,"body":c["value"]["body"]}),
            );
        }
        let mut roots = std::collections::BTreeSet::from([
            "root_preparations",
            "run_states",
            "parent_attachments",
        ]);
        let mut sums = Balances::default();
        traverse(&retained.rows, view, budget, |row, b| {
            b.charge(row.table.len())?;
            b.json(&row.run)?;
            b.json(&row.key)?;
            b.json(&row.key)?;
            b.json(&row.committed)?;
            let key = canonical(&row.key).ok()?;
            let ((_, key), entry) = index.remove_entry(&(row.table, key))?;
            if row.run != entry.run
                || !row.committed.is_object()
                || row.committed.get("lastCommit").is_some()
            {
                return None;
            }
            // Compare explicit run keys as well as the owner resolved by
            // source validation for indirect identities (e.g. session IDs).
            for key in [
                &row.key,
                &row.key["task"],
                &row.key["plan"],
                &row.key["run"],
                &row.key["identity"],
            ] {
                for field in ["workspaceId", "runId"] {
                    if key.get(field).is_some_and(|v| v != &entry.run[field]) {
                        return None;
                    }
                }
            }
            let digest = domain(
                ROW_DOMAIN,
                &json!({"table":row.table,"key":row.key,"body":row.committed}),
            )
            .ok()?;
            let local = row.run["runId"] == self.frozen["runId"];
            if digest != entry.digest || self.fresh_row(row) {
                return None;
            }
            row.check_owner(local, &self.frozen["parentSessionId"])?;
            if local {
                roots.remove(row.table);
            }
            let pool = sums.pool(row)?;
            let bytes =
                (key.len() as u64).checked_add(canonical(&row.committed).ok()?.len() as u64)?;
            pool.workspace = pool.workspace.checked_add(bytes)?;
            if local {
                pool.run = pool.run.checked_add(bytes)?;
            }
            if let Some(body) = required.remove(&(row.table, key)) {
                if !local || row.committed != body {
                    return None;
                }
            }
            Some(())
        })?;
        (index.is_empty()
            && required.is_empty()
            && roots.is_empty()
            && usage.preparation == sums.preparation
            && usage.report == sums.report
            && usage.source == sums.source
            && usage.control == sums.control)
            .then_some(())
    }

    // Each of these is an insert at C, so none may already exist at H.
    fn fresh_row(&self, row: &Row) -> bool {
        match row.table {
            "ordinary_child_lineage" | "research_preparation_authorizations" => {
                row.key == self.frozen
            }
            "research_attachments" => row.key == self.frozen["childSessionId"],
            "research_objects" => {
                row.key == self.authorization["body"]["intent"]["producerSource"]["key"]
            }
            "research_session_states" => row.key == self.reservation_key,
            _ => false,
        }
    }
}
