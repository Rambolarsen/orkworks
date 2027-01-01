//! Reconstruct the reporting parent's first attachment from the original
//! admission. The preparation replay owns the reserved parent and its costs.
//! Neither the current run nor a proposal can supply the starting balances.
use super::super::super::{
    accounting::Charge,
    prepared::{advance, replace},
};
use super::{attachment::byte_change, roots::pointer, Budget, CustodyRow, Value};
use serde_json::json;

pub(super) struct Initial {
    pub(super) run: Value,
    pub(super) used: u64,
    pub(super) workspace: u64,
}

pub(super) struct Started {
    pub(super) run: Value,
    pub(super) used: u64,
}

impl Initial {
    // This prefix starts the parent before another control charge. Peers
    // admitted later can change the workspace balance before the proposal.
    pub(super) fn start(
        self,
        runtime: &CustodyRow,
        key: &Value,
        effects: &mut Vec<Value>,
        budget: &mut Budget,
    ) -> Option<Started> {
        let mut run = self.run.clone();
        run["body"]["runVersion"] = advance(&self.run["body"]["runVersion"])?;
        run["body"]["parentRuntime"] = pointer(runtime);
        budget.json(&run)?;
        let mut charge = Charge::default();
        charge.record(key, Some(&self.run), &run)?;
        charge.record(&runtime.key, None, &runtime.committed)?;
        let used = charge.apply(self.used, 8 * 1024 * 1024)?;
        let workspace = charge.apply(self.workspace, 64 * 1024 * 1024)?;
        let owner = json!({"kind":"run","workspaceId":key["workspaceId"],"runId":key["runId"]});
        let shared = json!({"kind":"workspace","workspaceId":key["workspaceId"]});
        let control = "child-control-retained-bytes";
        effects.extend([
            replace("research_run_controls", key, self.run, run.clone())?,
            byte_change(control, owner, self.used, used, budget)?,
            byte_change(control, shared, self.workspace, workspace, budget)?,
        ]);
        Some(Started { run, used })
    }
}
