//! Original retained usage at H. The qualified reader must establish
//! original counters (reserved zero) and the other run aggregate components.
//! No current counters or deltas from the attachment manifest are inputs.
use super::{prepared::replace, ResearchPreparation};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};

const MIB: u64 = 1024 * 1024;

pub(super) struct RetainedUsage {
    pub(super) predecessor: Value,
    pub(super) source: Pool,
    pub(super) control: Pool,
    pub(super) other_run_bytes: u64,
}

#[derive(Default, PartialEq)]
pub(super) struct Pool {
    pub(super) run: u64,
    pub(super) workspace: u64,
}

#[derive(Default)]
pub(super) struct Charge {
    before: u64,
    after: u64,
}

impl Charge {
    // Count each stored occurrence, including repeated keys and embedded copies.
    pub(super) fn record(&mut self, key: &Value, old: Option<&Value>, new: &Value) -> Option<()> {
        let key_len = canonical(key).ok()?.len() as u64;
        let bytes = |v: &Value| key_len.checked_add(canonical(v).ok()?.len() as u64);
        if let Some(old) = old {
            self.before = self.before.checked_add(bytes(old)?)?;
        }
        self.after = self.after.checked_add(bytes(new)?)?;
        Some(())
    }

    fn apply(&self, used: u64, cap: u64) -> Option<u64> {
        let next = used.checked_sub(self.before)?.checked_add(self.after)?;
        (used <= cap && next <= cap).then_some(next)
    }
}

impl ResearchPreparation {
    pub(super) fn append_accounting(
        &self,
        changes: &mut Vec<Value>,
        source: Charge,
        control: Charge,
    ) -> Option<()> {
        let usage = self.retained_usage.as_ref()?;
        if usage.predecessor != self.authorization["body"]["intent"]["expectedCommit"] {
            return None;
        }
        let run =
            json!({"kind":"run","workspaceId":self.workspace_id,"runId":self.frozen["runId"]});
        let workspace = json!({"kind":"workspace","workspaceId":self.workspace_id});
        let mut before = usage.other_run_bytes;
        let mut after = before;
        for (resource, pool, charge) in [
            ("child-source-retained-bytes", &usage.source, source),
            ("child-control-retained-bytes", &usage.control, control),
        ] {
            if pool.workspace < pool.run {
                return None;
            }
            let next_run = charge.apply(pool.run, 8 * MIB)?;
            let next_workspace = charge.apply(pool.workspace, 64 * MIB)?;
            before = before.checked_add(pool.run)?;
            after = after.checked_add(next_run)?;
            for (owner, old, new) in [
                (&run, pool.run, next_run),
                (&workspace, pool.workspace, next_workspace),
            ] {
                if old != new {
                    let key = json!({"owner":owner,"resource":resource});
                    let counters = |n: u64| json!({"used":n.to_string(),"reserved":"0"});
                    changes.push(replace("quota_usage", &key, counters(old), counters(new))?);
                }
            }
        }
        (before <= 32 * MIB && after <= 32 * MIB).then_some(())
    }
}
