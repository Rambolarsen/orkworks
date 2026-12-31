//! Resolve retained ownership at H. A historical seed says nothing about
//! current run version, tracking slots or visible snapshot changes.
use super::super::super::super::{ledger::sequence, retained::Row};
use super::{domain, exact, json, ControlInputs, CustodyRow, HashMap, HashSet, Value};
use crate::taskmaster::root_bootstrap::wire::{digest, id};

pub(super) struct Seeds<'a>(HashMap<&'a Value, &'a Value>);

impl<'a> Seeds<'a> {
    // Both retained ranges have already been paired with their indexes
    // and charged to this read. Compare each immutable body at H and, if
    // already created then, at the checkpoint before child preparation.
    pub(super) fn check(
        rows: impl Iterator<Item = &'a Row>,
        stored: &[CustodyRow],
        local: &ControlInputs<'_>,
    ) -> Option<Self> {
        let checkpoint = local.preparation.inventory.as_ref()?;
        let through = sequence(&checkpoint.view.predecessor)?;
        let mut earlier: HashMap<_, _> = checkpoint
            .retained
            .rows
            .iter()
            .flat_map(|p| &p.entries)
            .filter(|r| r.table == "run_states")
            .map(|r| (&r.key, &r.committed))
            .collect();
        let mut physical: HashMap<_, _> = stored
            .iter()
            .filter(|r| r.table == "run_states")
            .map(|r| (&r.key, r))
            .collect();
        let root = local.selection.before.root;
        let mut parents = HashSet::new();
        let mut states = HashMap::new();
        for row in rows.filter(|r| r.table == "run_states") {
            let original = physical.remove(&row.key)?;
            let at_checkpoint = sequence(&original.origin)? <= through;
            if row.run != row.key
                || row.committed != original.committed
                || earlier.remove(&row.key) != at_checkpoint.then_some(&row.committed)
            {
                return None;
            }
            let state = initial_state(row)?;
            if !parents.insert(&state["parentSessionId"]) {
                return None;
            }
            if state["runId"] == root["runId"]
                && (row.committed["initialInput"]["goalDigest"] != root["goalDigest"]
                    || [
                        "workspaceId",
                        "parentSessionId",
                        "runDefinitionDigest",
                        "bootstrapConfigurationDigest",
                    ]
                    .iter()
                    .any(|&field| state[field] != root[field]))
            {
                return None;
            }
            states.insert(&row.key, state);
        }
        if !earlier.is_empty()
            || !physical.is_empty()
            || !states.contains_key(&local.selection.before.run["key"])
        {
            return None;
        }
        Some(Self(states))
    }

    pub(super) fn check_assignment(&self, evaluation: &Row) -> Option<()> {
        let state = self.0.get(&evaluation.run)?;
        let assignment = &evaluation.committed["body"]["assignmentIdentity"];
        if assignment["parentSessionId"] != state["parentSessionId"]
            || (assignment["kind"] == "root"
                && assignment["bootstrapConfigurationDigest"]
                    != state["bootstrapConfigurationDigest"])
        {
            return None;
        }
        Some(())
    }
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
