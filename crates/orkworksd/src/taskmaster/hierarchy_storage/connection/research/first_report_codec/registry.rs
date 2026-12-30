//! Verify the report registry projection at its original commit. The reader
//! still owns physical coverage at H, the original quota ledger reads,
//! and the non-report effects contributing to the shared run limit.
use super::super::{
    accounting::{Charge, RetainedUsage},
    discovery::{Budget, View},
    ledger::{add_link, check_manifest},
    prepared::replace,
    proof::{change_key, insertion},
    retained::Retained,
};
use super::{canonical, decode, json, Binding, StoredReport, Value};
use std::collections::BTreeMap;

const MIB: u64 = 1024 * 1024;
const REPORT: &str = "report-retained-bytes";

pub(in super::super) struct RegistryProof<'a> {
    pub(in super::super) retained: &'a Retained,
    pub(in super::super) object_key: &'a [u8],
    pub(in super::super) object_value: &'a [u8],
    pub(in super::super) manifest: &'a [u8],
    pub(in super::super) before: &'a RetainedUsage,
    pub(in super::super) after: &'a RetainedUsage,
}

impl RegistryProof<'_> {
    pub(in super::super) fn verify(
        &self,
        stored: &StoredReport<'_>,
        profile: &Value,
        task_version: u32,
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
        if self
            .retained
            .report_pool(&view, &stream["runId"], &expected, budget)?
            != self.before.report
        {
            return None;
        }
        self.quota_changes(stream, charge, &mut expected)?;
        self.check_publication(stream["workspaceId"].as_str()?, expected, budget)?;
        Some(binding)
    }

    fn quota_changes(
        &self,
        stream: &Value,
        charge: Charge,
        expected: &mut Vec<Value>,
    ) -> Option<()> {
        check_limits(self.before)?;
        check_limits(self.after)?;
        let run = json!({"kind":"run","workspaceId":stream["workspaceId"],"runId":stream["runId"]});
        let workspace = json!({"kind":"workspace","workspaceId":stream["workspaceId"]});
        for (owner, old, new, cap) in [
            (run, self.before.report.run, self.after.report.run, 32 * MIB),
            (
                workspace,
                self.before.report.workspace,
                self.after.report.workspace,
                256 * MIB,
            ),
        ] {
            if charge.apply(old, cap)? != new {
                return None;
            }
            let key = json!({"owner":owner,"resource":REPORT});
            let counters = |n: u64| json!({"used":n.to_string(),"reserved":"0"});
            expected.push(replace("quota_usage", &key, counters(old), counters(new))?);
        }
        Some(())
    }

    fn check_publication(
        &self,
        workspace: &str,
        mut expected: Vec<Value>,
        budget: &mut Budget,
    ) -> Option<()> {
        budget.observe()?;
        let m = decode(self.manifest, 2 * 1024 * 1024).ok()?;
        let origin = &self.after.predecessor;
        let mut links = BTreeMap::new();
        let seq = add_link(&mut links, origin, origin)?;
        add_link(&mut links, origin, &self.before.predecessor)?;
        check_manifest(&m, workspace, seq, origin, &links)?;
        let changes = m["changes"].as_array()?;
        if changes.len() > 4096
            || !m["claim"].is_null()
            || m["predecessor"] != self.before.predecessor
        {
            return None;
        }
        let mut previous = None;
        for change in changes {
            budget.json(&change["key"])?;
            let key = change_key(change)?;
            if previous.as_ref().is_some_and(|last| last >= &key) {
                return None;
            }
            let owned = match key.0 {
                "objects" => change["key"]["kind"] == "research-report",
                "report_heads" | "report_receipts" => true,
                "quota_usage" => change["key"]["resource"] == REPORT,
                _ => false,
            };
            if owned {
                let index = expected.iter().position(|effect| effect == change)?;
                expected.swap_remove(index);
            }
            previous = Some(key);
        }
        expected.is_empty().then_some(())
    }
}

pub(super) fn check_limits(usage: &RetainedUsage) -> Option<()> {
    let mut total = 0u64;
    for (pool, run, workspace) in [
        (&usage.preparation, 8, 128),
        (&usage.source, 8, 64),
        (&usage.control, 8, 64),
        (&usage.report, 32, 256),
    ] {
        if pool.workspace < pool.run || pool.run > run * MIB || pool.workspace > workspace * MIB {
            return None;
        }
        total = total.checked_add(pool.run)?;
    }
    (total <= 32 * MIB).then_some(())
}
