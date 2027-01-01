//! The qualified reader supplies two complete projections across all retained
//! families at H. It validates source codecs, original links, row exclusions
//! and run ownership before projecting. The index must be independent of the
//! committed rows being counted. These are private logical ranges, not SQL.
use super::{
    accounting::Pool,
    discovery::{traverse, Budget, Inventory, Page, View},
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
pub(super) struct Balances {
    pub(super) source: Pool,
    pub(super) control: Pool,
    pub(super) preparation: Pool,
    pub(super) report: Pool,
}

pub(super) fn preparation_table(table: &str) -> bool {
    matches!(
        table,
        "root_drafts"
            | "root_preparations"
            | "run_states"
            | "parent_attachments"
            | "preparation_artifacts"
    )
}

pub(super) fn control_table(table: &str) -> bool {
    matches!(
        table,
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
            | "research_clarification_answers"
    )
}

impl Balances {
    fn pool(&mut self, row: &Row) -> Option<&mut Pool> {
        match row.table {
            table if preparation_table(table) => Some(&mut self.preparation),
            "report_heads" | "report_receipts" => Some(&mut self.report),
            "objects" if row.key["kind"] == "research-report" => Some(&mut self.report),
            _ if row.source_table() => Some(&mut self.source),
            table if control_table(table) => Some(&mut self.control),
            _ => None,
        }
    }
}

impl Row {
    pub(super) fn source_table(&self) -> bool {
        match self.table {
            "research_objects" => matches!(
                self.key["kind"].as_str(),
                Some(
                    "research-source-capture"
                        | "research-source-scope"
                        | "research-source-configuration"
                        | "research-source-plan"
                        | "research-source-evidence"
                        | "research-assignment-source"
                        | "research-review-input"
                        | "research-execution-plan"
                        | "research-execution-assignment-source"
                )
            ),
            "ordinary_child_lineage"
            | "research_plan_approvals"
            | "research_reservations"
            | "research_allocations"
            | "research_attachments"
            | "research_preparation_authorizations"
            | "research_execution_plan_approvals"
            | "research_execution_reservations" => true,
            _ => false,
        }
    }

    fn check_registry_owner(&self) -> Option<()> {
        let owner = match self.table {
            "objects" => &self.key["identity"],
            "report_heads" => &self.key,
            "report_receipts" => &self.key["stream"],
            _ => return None,
        };
        self.check_run(owner)
    }

    fn check_run(&self, owner: &Value) -> Option<()> {
        (owner["workspaceId"] == self.run["workspaceId"] && owner["runId"] == self.run["runId"])
            .then_some(())
    }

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
            "preparation_artifacts" => key,
            "report_heads" | "report_receipts" | "objects" => return self.check_registry_owner(),
            _ => return Some(()),
        };
        self.check_run(owner)
    }
}

impl Pool {
    fn record_occurrence(&mut self, local: bool, key_len: usize, body: &Value) -> Option<()> {
        let bytes = (key_len as u64).checked_add(canonical(body).ok()?.len() as u64)?;
        self.workspace = self.workspace.checked_add(bytes)?;
        if local {
            self.run = self.run.checked_add(bytes)?;
        }
        Some(())
    }
}

impl Retained {
    // Both projections must end at the same snapshot, with exactly one
    // independently indexed owner and commitment per occurrence.
    fn paired(
        &self,
        view: &View,
        budget: &mut Budget,
        mut visit: impl FnMut(&Row, Vec<u8>, &str) -> Option<()>,
    ) -> Option<()> {
        let mut index = BTreeMap::new();
        traverse(&self.index, view, budget, |entry, b| {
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
        traverse(&self.rows, view, budget, |row, b| {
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
            if digest != entry.digest {
                return None;
            }
            visit(row, key, &digest)
        })?;
        index.is_empty().then_some(())
    }

    // Pair the complete ranges before selecting report charges. Other runs
    // contribute to the workspace even if this run has no earlier reports.
    pub(super) fn publication_pools(
        &self,
        view: &View,
        run_id: &Value,
        inserts: &[Value],
        budget: &mut Budget,
        mut inspect: impl FnMut(&Row, Vec<u8>, &str) -> Option<()>,
    ) -> Option<Balances> {
        let mut sums = Balances::default();
        self.paired(view, budget, |row, key, digest| {
            let local = row.run["runId"] == *run_id;
            if preparation_table(row.table) {
                return sums
                    .preparation
                    .record_occurrence(local, key.len(), &row.committed);
            }
            if row.source_table() {
                return sums
                    .source
                    .record_occurrence(local, key.len(), &row.committed);
            }
            if control_table(row.table) {
                sums.control
                    .record_occurrence(local, key.len(), &row.committed)?;
                return inspect(row, key, digest);
            }
            match row.table {
                "objects" if row.key["kind"].as_str()? == "research-report" => (),
                "report_heads" | "report_receipts" => (),
                // Shared records need their own commitments. Only reports
                // contribute to the report byte balance.
                "objects" | "heads" => return inspect(row, key, digest),
                _ => return Some(()),
            }
            row.check_registry_owner()?;
            if inserts
                .iter()
                .any(|change| change["table"] == row.table && change["key"] == row.key)
            {
                return None;
            }
            sums.report
                .record_occurrence(local, key.len(), &row.committed)?;
            inspect(row, key, digest)
        })?;
        Some(sums)
    }
}

impl ResearchPreparation {
    pub(super) fn check_retained(&self, inventory: &Inventory, budget: &mut Budget) -> Option<()> {
        let view = &inventory.view;
        let retained = &inventory.retained;
        let usage = self.retained_usage.as_ref()?;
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
        retained.paired(view, budget, |row, key, _| {
            let local = row.run["runId"] == self.frozen["runId"];
            if self.fresh_row(row) {
                return None;
            }
            row.check_owner(local, &self.frozen["parentSessionId"])?;
            if local {
                roots.remove(row.table);
            }
            let pool = sums.pool(row)?;
            pool.record_occurrence(local, key.len(), &row.committed)?;
            if let Some(body) = required.remove(&(row.table, key)) {
                if !local || row.committed != body {
                    return None;
                }
            }
            Some(())
        })?;
        (required.is_empty()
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
