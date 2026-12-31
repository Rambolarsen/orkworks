//! Resolve retained ownership at H. A historical seed says nothing about
//! current run version, tracking slots or visible snapshot changes.
use super::super::super::super::{
    ledger::sequence,
    retained::{preparation_table, Row},
};
use super::{domain, exact, json, Budget, ControlInputs, CustodyRow, HashMap, HashSet, Value};
use crate::taskmaster::root_bootstrap::wire::{digest, id};

#[path = "root_artifacts.rs"]
mod artifacts;

pub(super) struct Seeds<'a>(HashMap<&'a Value, &'a Value>);

impl<'a> Seeds<'a> {
    // The retained rows have already been paired with their indexes. Require
    // exactly these physical occurrences, even for another producer or an
    // uncited root. An immutable record predating child preparation also
    // belongs to its original checkpoint.
    pub(super) fn check(
        rows: impl Iterator<Item = &'a Row> + Clone,
        stored: &[CustodyRow],
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<Self> {
        let checkpoint = local.preparation.inventory.as_ref()?;
        let through = sequence(&checkpoint.view.predecessor)?;
        let prior = checkpoint.retained.rows.iter().flat_map(|p| &p.entries);
        let mut artifacts = artifacts::Artifacts::collect(rows.clone())?;
        let immutable = |r: &Row| {
            matches!(
                r.table,
                "run_states" | "root_preparations" | "preparation_artifacts"
            ) || (r.table == "research_runtime_attachments" && r.key["kind"] == "parent")
        };
        let mut earlier: HashMap<_, _> = prior
            .filter(|r| immutable(r))
            .map(|r| ((r.table, &r.key), &r.committed))
            .collect();
        let owner =
            |table: &str| preparation_table(table) || table == "research_runtime_attachments";
        let mut physical: HashMap<_, _> = stored
            .iter()
            .filter(|r| owner(r.table))
            .map(|r| ((r.table, &r.key), r))
            .collect();
        let mut sources = HashMap::new();
        let mut seeds = Vec::new();
        for row in rows.filter(|r| owner(r.table)) {
            let key = (row.table, &row.key);
            let original = physical.remove(&key)?;
            if row.committed != original.committed || !owns(row) {
                return None;
            }
            let existed = sequence(&original.origin)? <= through;
            if immutable(row) && earlier.remove(&key) != existed.then_some(&row.committed) {
                return None;
            }
            if row.table == "run_states" {
                seeds.push((row, &original.origin));
            } else if row.table == "root_preparations" {
                artifacts.check(row, budget)?;
                sources.insert(&row.key, (row, &original.origin));
            } else if row.table == "root_drafts" {
                artifacts.check(row, budget)?;
            }
        }
        if !earlier.is_empty() || !physical.is_empty() || !artifacts.is_empty() {
            return None;
        }
        let mut parents = HashSet::new();
        let mut assignments = HashMap::new();
        for (row, origin) in seeds {
            let key = &row.key;
            let (source, admission) = sources.remove(key)?;
            let root = &source.committed["runDefinition"];
            let state = initial_state(row)?;
            let assignment = &source.committed["receipt"]["rootAssignmentIdentity"];
            if origin != admission
                || !parents.insert(&state["parentSessionId"])
                || row.committed["initialInput"]["goalDigest"] != root["goalDigest"]
                || [
                    "workspaceId",
                    "runId",
                    "parentSessionId",
                    "runDefinitionDigest",
                    "bootstrapConfigurationDigest",
                ]
                .iter()
                .any(|&field| state[field] != root[field])
            {
                return None;
            }
            if key == &local.selection.before.run["key"]
                && (root != local.selection.before.root
                    || assignment["rootAssignmentId"] != local.evidence.history.root_assignment)
            {
                return None;
            }
            assignments.insert(key, assignment);
        }
        if !sources.is_empty() || !assignments.contains_key(&local.selection.before.run["key"]) {
            return None;
        }
        Some(Self(assignments))
    }

    pub(super) fn check_assignment(&self, evaluation: &Row) -> Option<()> {
        let root = *self.0.get(&evaluation.run)?;
        let assignment = &evaluation.committed["body"]["assignmentIdentity"];
        (assignment["parentSessionId"] == root["parentSessionId"]
            && (assignment["kind"] != "root" || assignment == root))
            .then_some(())
    }
}

fn owns(row: &Row) -> bool {
    let owner = match row.table {
        "parent_attachments" => &row.committed["attachment"],
        "root_drafts" => &row.committed["draft"],
        "research_runtime_attachments" | "preparation_artifacts" => &row.key,
        _ => return row.run == row.key,
    };
    owner["workspaceId"] == row.run["workspaceId"] && owner["runId"] == row.run["runId"]
}

fn initial_state(row: &Row) -> Option<&Value> {
    let body = &row.committed;
    exact(body, "schemaVersion initialInput state").ok()?;
    let input = &body["initialInput"];
    let state = &body["state"];
    let workspace = &row.run["workspaceId"];
    let run = &row.run["runId"];
    let bootstrap = digest(&state["bootstrapConfigurationDigest"]).ok()?;
    let goal = digest(&input["goalDigest"]).ok()?;
    let parent = id(&state["parentSessionId"]).ok()?;
    let definition = digest(&state["runDefinitionDigest"]).ok()?;
    if body["schemaVersion"] != 1
        || input
            != &json!({
                "schemaVersion":1,"workspaceId":workspace,"runId":run,"preparationRevision":1,
                "inputRevision":1,"goalDigest":goal,"bootstrapConfigurationDigest":bootstrap,
                "decision":null,"records":[]
            })
    {
        return None;
    }
    let hash = domain("orkworks.preparation-input.v1", input).ok()?;
    (state
        == &json!({
            "schemaVersion":1,"workspaceId":workspace,"runId":run,"parentSessionId":parent,
            "runDefinitionDigest":definition,"bootstrapConfigurationDigest":bootstrap,
            "runVersion":1,"state":"assessing","preparationRevision":1,"inputRevision":1,
            "inputDigest":hash,"planReferences":[],"currentPlan":null,"parentRuntime":null,
            "blockers":[],"stageContinueRequired":false,"pendingClarification":null,
            "pauseReason":null,"resumeTarget":null
        }))
        .then_some(state)
}
