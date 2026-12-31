//! Resolve retained ownership at H. A historical seed says nothing about
//! current run version, tracking slots or visible snapshot changes.
use super::super::super::super::retained::Row;
use super::{domain, exact, json, HashMap, Value};
use crate::taskmaster::root_bootstrap::wire::{digest, id};

pub(super) struct Seeds<'a> {
    rows: HashMap<&'a Value, &'a Row>,
    checked: HashMap<&'a Value, &'a Value>,
}

impl<'a> Seeds<'a> {
    // The paired retained ranges already proved unique table/key membership
    // and charged both projections. Reuse them across historical revisions.
    pub(super) fn new(rows: impl Iterator<Item = &'a Row>) -> Self {
        Self {
            rows: rows
                .filter(|r| r.table == "run_states")
                .map(|r| (&r.key, r))
                .collect(),
            checked: HashMap::new(),
        }
    }

    pub(super) fn resolve(&mut self, run: &Value) -> Option<&'a Value> {
        if let Some(state) = self.checked.get(run) {
            return Some(*state);
        }
        let row = self.rows.get(run)?;
        if &row.run != run {
            return None;
        }
        let state = initial_state(row)?;
        self.checked.insert(&row.key, state);
        Some(state)
    }

    pub(super) fn check_assignment(&mut self, evaluation: &Row) -> Option<()> {
        let state = self.resolve(&evaluation.run)?;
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
