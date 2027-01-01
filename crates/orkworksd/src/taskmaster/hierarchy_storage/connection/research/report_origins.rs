//! Every retained object needs its original insertion proof. That proof
//! must also cover any report receipt and the matching stream's head.
//! Later observations can disprove this history but cannot supply it.
use super::super::super::{discovery::Inventory, recount::Source};
use super::super::{canonical, sequence, traverse, Page};
use super::{
    attachment::byte_change, insertion, stream::report_identity, BTreeMap, Budget, Value, View,
};
use serde_json::json;
use std::collections::HashMap;

#[path = "report_assignment_heads.rs"]
mod assignment_heads;
#[path = "report_history.rs"]
mod history;

// Canonical physical key and value bytes at H, including the outer link.
pub(in super::super::super) type ReportRows = BTreeMap<&'static str, Vec<Page<(Vec<u8>, Vec<u8>)>>>;
pub(in super::super::super) type Pending = BTreeMap<(String, Vec<u8>), Value>;

#[derive(Default)]
struct Row {
    // Only heads have more than one write, bounded by their source stream.
    versions: Vec<(u64, Value)>,
    observed: usize,
    later: Option<(u64, Value)>,
}

enum Debit<'a> {
    Report(&'a Value),
    Record(&'a Value),
}

pub(super) struct Origins {
    rows: BTreeMap<&'static str, BTreeMap<Vec<u8>, Row>>,
    // One coalesced delta per ledger and original commit.
    charges: HashMap<(&'static str, Value), BTreeMap<u64, u64>>,
    publication: u64,
}

impl Origins {
    pub(super) fn read(
        ranges: &ReportRows,
        view: &View,
        publication: u64,
        budget: &mut Budget,
    ) -> Option<(Self, Vec<Value>)> {
        let mut origins = Self {
            rows: BTreeMap::new(),
            charges: HashMap::new(),
            publication,
        };
        let links = history::resolve(ranges, view, &mut origins, budget)?;
        Some((origins, links))
    }

    // Every evaluation-evidence edge is installed with its immutable
    // consumer. Its target must already exist or be inserted atomically.
    pub(super) fn custody(
        &mut self,
        rows: &[super::CustodyRow],
        budget: &mut Budget,
    ) -> Option<()> {
        assignment_heads::record(self, rows, budget)?;
        let objects: std::collections::HashMap<_, _> = rows
            .iter()
            .filter(|r| r.table == "objects")
            .map(|r| (&r.key, &r.origin))
            .collect();
        for edge in rows.iter().filter(|r| r.table == "dependencies") {
            if *objects.get(&edge.key["consumer"]["key"])? != &edge.origin {
                return None;
            }
            let target = &edge.key["target"]["key"];
            let inserted = if target["kind"] == "research-report" {
                budget.json(target)?;
                let row = self.rows.get("objects")?.get(&canonical(target).ok()?)?;
                row.versions.first()?.0
            } else {
                sequence(objects.get(target)?)?
            };
            if inserted > sequence(&edge.origin)? {
                return None;
            }
        }
        Some(())
    }

    fn charge(
        &mut self,
        seq: u64,
        debit: Debit<'_>,
        bytes: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        let (resource, target) = match debit {
            Debit::Report(stream) => ("report-retained-bytes", stream),
            Debit::Record(subject) => ("assignment-record-bytes", subject),
        };
        let mut add = |owner: Value| {
            budget.json(&owner)?;
            let amount = self
                .charges
                .entry((resource, owner))
                .or_default()
                .entry(seq)
                .or_default();
            *amount = amount.checked_add(bytes)?;
            Some(())
        };
        let workspace = &target["workspaceId"];
        add(json!({"kind":"workspace","workspaceId":workspace}))?;
        add(json!({"kind":"run","workspaceId":workspace,"runId":target["runId"]}))?;
        if let Debit::Record(subject) = debit {
            add(json!({"kind":"assignment","assignmentIdentity":subject}))?;
        }
        Some(())
    }

    // Complete immutable histories account for all growth in this prefix.
    // Start at the proven zero and replay even across gaps in other proofs.
    pub(super) fn require_charges(
        &mut self,
        expected: &mut BTreeMap<u64, Vec<Value>>,
        budget: &mut Budget,
    ) -> Option<()> {
        for ((resource, owner), deltas) in self.charges.drain() {
            let mut used = 0u64;
            for (at, bytes) in deltas {
                let next = used.checked_add(bytes)?;
                let change = byte_change(resource, owner.clone(), used, next, budget)?;
                expected.entry(at).or_default().push(change);
                used = next;
            }
        }
        Some(())
    }

    fn record(
        &mut self,
        table: &'static str,
        key: &Value,
        mut value: Value,
        seq: u64,
        budget: &mut Budget,
    ) -> Option<u64> {
        value.as_object_mut()?.remove("lastCommit")?;
        let bytes = canonical(key)
            .ok()?
            .len()
            .checked_add(canonical(&value).ok()?.len())?;
        budget.charge(bytes)?;
        self.record_body(table, key, value, seq, budget)?;
        u64::try_from(bytes).ok()
    }

    fn record_body(
        &mut self,
        table: &'static str,
        key: &Value,
        value: Value,
        seq: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        budget.json(key)?;
        let row = self
            .rows
            .entry(table)
            .or_default()
            .entry(canonical(key).ok()?)
            .or_default();
        if !row.versions.is_empty() && !matches!(table, "report_heads" | "heads") {
            return None;
        }
        let digest = insertion(table, key, value)?["afterDigest"].take();
        budget.json(&digest)?;
        row.versions.push((seq, digest));
        Some(())
    }

    // Cross the already paired preparation index once, between proofs. All
    // versions through this checkpoint have to match, even across gaps.
    pub(super) fn prepared(&self, inventory: &Inventory, budget: &mut Budget) -> Option<()> {
        let retained = &inventory.retained;
        let mut unmatched_keys = retained
            .rows
            .iter()
            .flat_map(|page| &page.entries)
            .filter(|r| matches!(r.table, "objects" | "report_heads" | "report_receipts"))
            .count();
        // The earlier quota inventory records immutable assignment objects.
        // Only results and evaluations advance heads. Preparation has
        // no separate head range.
        let mut unmatched_proofs = self
            .rows
            .iter()
            .filter(|(table, _)| **table != "heads")
            .flat_map(|(_, r)| r.values())
            .filter(|row| row.observed > 0)
            .count();
        for entry in retained.index.iter().flat_map(|page| &page.entries) {
            let Some(row) = self.rows.get(entry.table).and_then(|r| r.get(&entry.key)) else {
                continue;
            };
            unmatched_keys = unmatched_keys.checked_sub(1)?;
            unmatched_proofs = unmatched_proofs.checked_sub(1)?;
            if row.versions.get(row.observed.checked_sub(1)?)?.1 != entry.digest {
                return None;
            }
        }
        // Require both original lookups and their end probes for all five
        // families. Payloads, receipt slots, streams and debits must be empty.
        for (entry, owner) in inventory.paired(budget)? {
            let Source::Object { body, digest } = &entry.source else {
                return None;
            };
            if !matches!(
                entry.key["kind"].as_str()?,
                "assignment-result-candidate" | "assignment-result" | "assignment-evaluation"
            ) || owner != &body["assignmentIdentity"]
            {
                return None;
            }
            budget.json(&entry.key)?;
            let row = self
                .rows
                .get("objects")?
                .get(&canonical(&entry.key).ok()?)?;
            let value = serde_json::json!({"body":body,"digest":digest});
            let effect = insertion("objects", &entry.key, value)?;
            if row.observed != 1 || row.versions.first()?.1 != effect["afterDigest"] {
                return None;
            }
            unmatched_proofs = unmatched_proofs.checked_sub(1)?;
        }
        (unmatched_keys == 0 && unmatched_proofs == 0).then_some(())
    }

    pub(super) fn observe(
        &mut self,
        table: &str,
        key: &[u8],
        change: &Value,
        seq: u64,
        consecutive_from: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        let table = match table {
            // A proof may expose a competing head missing from the captured
            // rows. The stream key was validated by stream::disjoint.
            "heads" if seq >= self.publication && change["key"]["kind"] == "research-report" => {
                let identity = &change["key"]["identity"];
                budget.json(identity)?;
                let stream = canonical(identity).ok()?;
                return (!self
                    .rows
                    .get("report_heads")
                    .is_some_and(|heads| heads.contains_key(&stream)))
                .then_some(());
            }
            "objects" => "objects",
            "heads" => "heads",
            "report_heads" => "report_heads",
            "report_receipts" => "report_receipts",
            _ => return Some(()),
        };
        let rows = self.rows.entry(table).or_default();
        let before = &change["beforeDigest"];
        let after = &change["afterDigest"];
        if seq < self.publication {
            let row = rows.get_mut(key)?;
            let (at, expected) = row.versions.get(row.observed)?;
            let prior = row.versions[..row.observed]
                .last()
                .map_or(&Value::Null, |v| &v.1);
            if *at != seq || prior != before || expected != after {
                return None;
            }
            row.observed += 1;
            return Some(());
        }

        // Beyond H only some proofs may be available. A gap can hide a
        // replacement, never a deletion or a second insertion.
        if after.is_null() || (!matches!(table, "report_heads" | "heads") && !before.is_null()) {
            return None;
        }
        if !rows.contains_key(key) {
            budget.charge(key.len())?;
            rows.insert(key.to_vec(), Row::default());
        }
        let row = rows.get_mut(key)?;
        if let Some((last, digest)) = row.later.as_ref().or_else(|| row.versions.last()) {
            let known = last.checked_add(1)?.max(self.publication) >= consecutive_from;
            if before.is_null() || (known && digest != before) {
                return None;
            }
        } else if consecutive_from <= self.publication && !before.is_null() {
            return None;
        }
        budget.json(after)?;
        row.later = Some((seq, after.clone()));
        Some(())
    }

    pub(super) fn finish(self) -> Option<Pending> {
        let mut pending = Pending::new();
        for (table, rows) in self.rows {
            for (key, mut row) in rows {
                if row.observed != row.versions.len() {
                    return None;
                }
                if let Some((_, digest)) = row.versions.pop() {
                    pending.insert((table.to_owned(), key), digest);
                }
            }
        }
        Some(pending)
    }
}
