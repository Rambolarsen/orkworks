//! Shared balances at the original attachment predecessor, never current
//! counters. Only a qualified connection can supply complete retained charges,
//! independently resolved latest links and command-authorized direct proofs.
//! Do not derive the retained map from these rows or accept caller totals.
use super::{
    commit, domain, exact,
    proof::{ASSIGNMENT_RESOURCES, CHANGE_DOMAIN, ROW_DOMAIN},
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct SharedHistory {
    pub(super) rows: Vec<(Value, Value)>,
    pub(super) retained: BTreeMap<Vec<u8>, RetainedBalance>,
    pub(super) proofs: BTreeMap<u64, Vec<u8>>,
}

pub(super) struct RetainedBalance {
    pub(super) used: u64,
    pub(super) reserved: u64,
    pub(super) last_commit: Value,
}

impl ResearchPreparation {
    pub(super) fn shared_balances(&self) -> Option<()> {
        let h = &self.history;
        let count = 2 * ASSIGNMENT_RESOURCES.len();
        if h.rows.len() != count || h.retained.len() != count || h.proofs.len() > count {
            return None;
        }
        let inventory = self.inventory.as_ref()?;
        if inventory.view.predecessor != self.authorization["body"]["intent"]["expectedCommit"] {
            return None;
        }
        let totals = inventory.recount(&self.frozen)?;
        let mut required = BTreeSet::new();
        let workspace = json!({"kind":"workspace","workspaceId":self.workspace_id});
        let run =
            json!({"kind":"run","workspaceId":self.workspace_id,"runId":self.frozen["runId"]});
        for resource in ASSIGNMENT_RESOURCES {
            let key = |owner: &Value| canonical(&json!({"owner":owner,"resource":resource})).ok();
            let run_key = key(&run)?;
            let workspace_key = key(&workspace)?;
            let part = h.retained.get(&run_key)?;
            let total = h.retained.get(&workspace_key)?;
            let charges = totals.get(resource)?;
            if charges.run != (part.used, part.reserved)
                || charges.workspace != (total.used, total.reserved)
            {
                return None;
            }
            required.insert(run_key);
            required.insert(workspace_key);
        }
        let predecessor = &self.authorization["body"]["intent"]["expectedCommit"];
        let latest = sequence(predecessor)?;
        let mut links = BTreeMap::new();
        for (key, value) in &h.rows {
            let bytes = canonical(key).ok()?;
            if !required.remove(&bytes) {
                return None;
            }
            let balance = h.retained.get(&bytes)?;
            let link = &balance.last_commit;
            let seq = sequence(link)?;
            if seq > latest
                || (seq == latest && link != predecessor)
                || link["storageEpoch"] != predecessor["storageEpoch"]
                || links.insert(seq, link).is_some_and(|old| old != link)
                || !balance.matches(key, value)
            {
                return None;
            }
        }
        if links.len() != h.proofs.len() {
            return None;
        }
        // Compare before/after commitments when adjacent direct proofs
        // are present. Never infer continuity across a missing sequence.
        let mut previous = BTreeMap::new();
        let mut prior_seq = 0;
        for (seq, link) in &links {
            if prior_seq != seq - 1 {
                previous.clear();
            }
            prior_seq = *seq;
            let m = decode(h.proofs.get(seq)?, 2 * 1024 * 1024).ok()?;
            check_manifest(&m, &self.workspace_id, *seq, link, &links)?;
            h.check_changes(*seq, m["changes"].as_array()?, &mut previous)?;
        }
        Some(())
    }
}

impl RetainedBalance {
    pub(super) fn matches(&self, key: &Value, value: &Value) -> bool {
        let receipt = key["resource"] == "reporting-receipt-bytes";
        let (run, workspace) = match key["resource"].as_str() {
            Some("reporting-receipt-bytes") => (64, 256),
            Some("assignment-record-bytes" | "result-payload-bytes") => (128, 256),
            Some("evaluation-artifact-bytes") => (32, 64),
            Some("evaluation-artifact-read-bytes") => (64, 128),
            _ => return false,
        };
        let mib = if key["owner"]["kind"] == "run" {
            run
        } else {
            workspace
        };
        let aligned = if receipt {
            self.used.is_multiple_of(16_384) && self.reserved.is_multiple_of(16_384)
        } else {
            self.reserved == 0
        };
        aligned
            && self
                .used
                .checked_add(self.reserved)
                .is_some_and(|n| n <= mib * 1024 * 1024)
            && value
                == &json!({"used":self.used.to_string(),"reserved":self.reserved.to_string(),"lastCommit":self.last_commit})
    }
}

fn sequence(link: &Value) -> Option<u64> {
    commit(link).ok()?;
    link["commitSequence"].as_str()?.parse().ok()
}

// Resolve only the direct proofs. An unreferenced earlier proof may be gone.
// The owning command verifier remains responsible for the kind, claim and
// complete expected effect set. This join cannot qualify a command.
fn check_manifest(
    m: &Value,
    workspace: &str,
    seq: u64,
    link: &Value,
    links: &BTreeMap<u64, &Value>,
) -> Option<()> {
    exact(m,"schemaVersion workspaceId storageEpoch commitSequence predecessor commandKind claim changes").ok()?;
    let kind = m["commandKind"].as_str()?;
    if m["schemaVersion"] != 7
        || m["workspaceId"] != workspace
        || m["storageEpoch"] != link["storageEpoch"]
        || m["commitSequence"] != link["commitSequence"]
        || kind.is_empty()
        || (kind == "initialize-store") != (seq == 1)
        || domain(CHANGE_DOMAIN, m).ok()? != link["changeDigest"].as_str()?
    {
        return None;
    }
    let prev = &m["predecessor"];
    if seq == 1 {
        return prev.is_null().then_some(());
    }
    (sequence(prev)? == seq - 1
        && prev["storageEpoch"] == link["storageEpoch"]
        && links.get(&(seq - 1)).is_none_or(|known| *known == prev))
    .then_some(())
}

impl SharedHistory {
    fn check_changes(
        &self,
        seq: u64,
        changes: &[Value],
        prior: &mut BTreeMap<Vec<u8>, Value>,
    ) -> Option<()> {
        if changes.len() > 4096 {
            return None;
        }
        let mut previous = None;
        let mut remaining = self
            .retained
            .iter()
            .filter_map(|(key, b)| {
                (b.last_commit["commitSequence"] == seq.to_string()).then_some(key)
            })
            .collect::<BTreeSet<_>>();
        for change in changes {
            let ordered = super::proof::change_key(change)?;
            if previous.as_ref().is_some_and(|p| p >= &ordered) {
                return None;
            }
            let before = &change["beforeDigest"];
            if seq == 1 && !before.is_null() {
                return None;
            }
            let (table, bytes) = &ordered;
            if *table == "quota_usage" && self.retained.contains_key(bytes) {
                let balance = &self.retained[bytes];
                let after = &change["afterDigest"];
                if prior.get(bytes).is_some_and(|known| known != before) {
                    return None;
                }
                if after.is_null() || sequence(&balance.last_commit)? < seq {
                    return None;
                }
                prior.insert(bytes.clone(), after.clone());
                if remaining.remove(bytes) {
                    balance.check_commitment(change)?;
                }
            }
            previous = Some(ordered);
        }
        remaining.is_empty().then_some(())
    }
}

impl RetainedBalance {
    fn check_commitment(&self, change: &Value) -> Option<()> {
        if change["beforeDigest"].is_null() && (self.used != 0 || self.reserved != 0) {
            return None;
        }
        let body = json!({"used":self.used.to_string(),"reserved":self.reserved.to_string()});
        let hash = domain(
            ROW_DOMAIN,
            &json!({"table":"quota_usage","key":change["key"],"body":body}),
        )
        .ok()?;
        (change["afterDigest"] == hash).then_some(())
    }
}
