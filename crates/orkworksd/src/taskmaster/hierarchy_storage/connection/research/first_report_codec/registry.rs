//! Verify the report registry projection at its original commit. The reader
//! still owns physical coverage at H, the original quota ledger reads,
//! and the other effects contributing to the shared run limit.
use super::super::{
    accounting::{Charge, Pool, RetainedUsage},
    discovery::{Budget, View},
    ledger::{add_link, check_manifest},
    prepared::replace,
    proof::{change_key, insertion},
    report_consumers::{
        proofs::{origins::ReportRows, CustodyRow, Evidence},
        Consumers, Selection,
    },
    retained::Retained,
    ResearchPreparation,
};
use super::{canonical, decode, json, Binding, StoredReport, Value};
use std::collections::BTreeMap;

const MIB: u64 = 1024 * 1024;
const REPORT: &str = "report-retained-bytes";
const CONTROL: &str = "child-control-retained-bytes";

// Derive the selection effects with the registry binding. The reader
// supplies the original four quota rows and workspace report bytes at H.
pub(in super::super) struct ControlInputs<'a> {
    pub(in super::super) preparation: &'a ResearchPreparation,
    pub(in super::super) consumers: &'a Consumers,
    pub(in super::super) selection: Selection<'a>,
    pub(in super::super) evidence: Evidence<'a>,
    pub(in super::super) balances: &'a [(Value, Value)],
    pub(in super::super) report_rows: &'a ReportRows,
}

pub(in super::super) struct RegistryProof<'a> {
    pub(in super::super) retained: &'a Retained,
    pub(in super::super) object_key: &'a [u8],
    pub(in super::super) object_value: &'a [u8],
    pub(in super::super) manifest: &'a [u8],
    pub(in super::super) before: &'a RetainedUsage,
    pub(in super::super) after: &'a RetainedUsage,
}

impl RegistryProof<'_> {
    pub(in super::super) fn verify_charges(
        &self,
        stored: &StoredReport<'_>,
        profile: &Value,
        task_version: u32,
        local: &ControlInputs<'_>,
        custody: &[CustodyRow],
        budget: &mut Budget,
    ) -> Option<Binding> {
        budget.observe()?;
        budget.charge(stored.descriptor.len())?;
        budget.observe()?;
        budget.json(profile)?;
        self.verify_with(stored, profile, task_version, Some(local), custody, budget)
    }

    // Only the isolated registry tests omit the original control evidence.
    #[cfg(test)]
    pub(super) fn verify(
        &self,
        stored: &StoredReport<'_>,
        profile: &Value,
        task_version: u32,
        budget: &mut Budget,
    ) -> Option<Binding> {
        self.verify_with(stored, profile, task_version, None, &[], budget)
    }

    fn verify_with(
        &self,
        stored: &StoredReport<'_>,
        profile: &Value,
        task_version: u32,
        local: Option<&ControlInputs<'_>>,
        custody: &[CustodyRow],
        budget: &mut Budget,
    ) -> Option<Binding> {
        let origin = &self.after.predecessor;
        for bytes in [
            self.object_key,
            self.object_value,
            stored.head_key,
            stored.head,
            stored.receipt_key,
            stored.receipt,
            self.manifest,
        ] {
            budget.charge(bytes.len())?;
        }
        let binding = stored.bind(profile, task_version, origin)?;
        let stream = &profile["stream"];
        let key = json!({"kind":"research-report","identity":binding.source["reportIdentity"]});
        let object = json!({"body":decode(stored.descriptor,32768).ok()?,
            "digest":binding.source["contentDigest"],"lastCommit":origin});
        if self.object_key != canonical(&key).ok()?
            || self.object_value != canonical(&object).ok()?
        {
            return None;
        }
        let mut charge = Charge::default();
        let mut expected = Vec::with_capacity(5);
        for (table, key, mut value) in [
            ("objects", key, object),
            (
                "report_heads",
                stream.clone(),
                decode(stored.head, 512).ok()?,
            ),
            (
                "report_receipts",
                json!({"stream":stream,"reportVersion":1}),
                decode(stored.receipt, 2048).ok()?,
            ),
        ] {
            budget.observe()?;
            value.as_object_mut()?.remove("lastCommit")?;
            charge.record(&key, None, &value)?;
            expected.push(insertion(table, &key, value)?);
        }
        let view = View {
            workspace: stream["workspaceId"].as_str()?.into(),
            predecessor: self.before.predecessor.clone(),
        };
        let mut controls = match local {
            Some(proof) => Some(proof.controls(&binding, self, custody, budget)?),
            None => None,
        };
        let sums = self.retained.publication_pools(
            &view,
            &stream["runId"],
            &expected,
            budget,
            |row, key, digest| {
                if let Some((inputs, c)) = local.zip(controls.as_mut()) {
                    c.observe(&inputs.selection, row, key, digest)?;
                }
                Some(())
            },
        )?;
        // Publication leaves every preparation occurrence in place. Count
        // them at H even when the same wrong total is supplied twice.
        if sums.report != self.before.report
            || sums.source != self.before.source
            || sums.source != self.after.source
            || sums.preparation != self.before.preparation
            || sums.preparation != self.after.preparation
        {
            return None;
        }
        check_limits(self.before)?;
        check_limits(self.after)?;
        self.quota_changes(stream, REPORT, charge, &mut expected)?;
        if let Some(c) = controls {
            if sums.control != self.before.control || !c.pending.is_empty() {
                return None;
            }
            self.quota_changes(stream, CONTROL, c.charge, &mut expected)?;
            expected.extend(c.changes);
        }
        self.check_publication(&view.workspace, expected, local.is_some(), budget)?;
        Some(binding)
    }

    fn quota_changes(
        &self,
        stream: &Value,
        resource: &str,
        charge: Charge,
        expected: &mut Vec<Value>,
    ) -> Option<()> {
        let (before, after) = match resource {
            REPORT => (&self.before.report, &self.after.report),
            CONTROL => (&self.before.control, &self.after.control),
            _ => return None,
        };
        (charged_pool(stream, resource, before, charge, expected)? == *after).then_some(())
    }

    fn check_publication(
        &self,
        workspace: &str,
        mut expected: Vec<Value>,
        controls: bool,
        budget: &mut Budget,
    ) -> Option<()> {
        budget.observe()?;
        let m = decode(self.manifest, 2 * 1024 * 1024).ok()?;
        let origin = &self.after.predecessor;
        let mut links = BTreeMap::new();
        let seq = add_link(&mut links, origin, origin)?;
        add_link(&mut links, origin, &self.before.predecessor)?;
        check_manifest(&m, workspace, seq, origin, &links)?;
        check_step(&m, &self.before.predecessor)?;
        let changes = m["changes"].as_array()?;
        if changes.len() > 4096 {
            return None;
        }
        let mut previous = None;
        for change in changes {
            budget.json(&change["key"])?;
            let key = change_key(change)?;
            if super::publication::custody::changes_custody(key.0, &change["key"]) {
                return None;
            }
            if previous.as_ref().is_some_and(|last| last >= &key) {
                return None;
            }
            // Only the isolated registry projection tolerates effects from
            // other owners. The local publication must match the complete
            // derived set, including all four coalesced balance changes.
            let registry = match key.0 {
                "objects" | "heads" => change["key"]["kind"] == "research-report",
                "report_heads" | "report_receipts" => true,
                "quota_usage" => change["key"]["resource"] == REPORT,
                _ => false,
            };
            if controls || registry {
                let index = expected.iter().position(|effect| effect == change)?;
                expected.swap_remove(index);
            }
            previous = Some(key);
        }
        expected.is_empty().then_some(())
    }
}

#[path = "control_charges.rs"]
mod control_charges;
#[path = "reassessment.rs"]
mod reassessment;

// Reject claims and labels reserved for other operations. This checks
// effects only. It does not select an executable command kind.
fn check_step(manifest: &Value, previous: &Value) -> Option<()> {
    let kind = manifest["commandKind"].as_str()?;
    if manifest["predecessor"] != *previous
        || !manifest["claim"].is_null()
        || kind.starts_with("child-source-")
        || kind.starts_with("root-draft-")
        || kind.starts_with("evaluation-")
        || matches!(
            kind,
            "research-source-attach" | "subject-preparation" | "hierarchy-storage-journal"
        )
    {
        return None;
    }
    Some(())
}

fn charged_pool(
    stream: &Value,
    resource: &str,
    before: &Pool,
    charge: Charge,
    expected: &mut Vec<Value>,
) -> Option<Pool> {
    let (run_cap, workspace_cap) = match resource {
        REPORT => (32, 256),
        CONTROL => (8, 64),
        _ => return None,
    };
    let after = Pool {
        run: charge.apply(before.run, run_cap * MIB)?,
        workspace: charge.apply(before.workspace, workspace_cap * MIB)?,
    };
    let run = json!({"kind":"run","workspaceId":stream["workspaceId"],"runId":stream["runId"]});
    let workspace = json!({"kind":"workspace","workspaceId":stream["workspaceId"]});
    for (owner, old, new) in [
        (run, before.run, after.run),
        (workspace, before.workspace, after.workspace),
    ] {
        let key = json!({"owner":owner,"resource":resource});
        let counters = |n: u64| json!({"used":n.to_string(),"reserved":"0"});
        expected.push(replace("quota_usage", &key, counters(old), counters(new))?);
    }
    Some(after)
}

pub(super) fn check_limits(usage: &RetainedUsage) -> Option<()> {
    check_with_control(usage, &usage.control)
}

fn check_with_control(usage: &RetainedUsage, control: &Pool) -> Option<()> {
    let mut total = 0u64;
    for (pool, run, workspace) in [
        (&usage.preparation, 8, 128),
        (&usage.source, 8, 64),
        (control, 8, 64),
        (&usage.report, 32, 256),
    ] {
        if pool.workspace < pool.run || pool.run > run * MIB || pool.workspace > workspace * MIB {
            return None;
        }
        total = total.checked_add(pool.run)?;
    }
    (total <= 32 * MIB).then_some(())
}
