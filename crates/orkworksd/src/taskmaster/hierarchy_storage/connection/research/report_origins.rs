//! Every retained version has a direct insertion proof for its immutable
//! object and receipt. Those same proofs must advance the one compact head.
//! Later observations can disprove this history but cannot supply it.
use super::super::super::discovery::Inventory;
use super::super::{canonical, sequence, traverse, Page};
use super::{insertion, stream::report_identity, BTreeMap, Budget, Value, View};

#[path = "report_history.rs"]
mod history;

// Canonical physical key and value bytes at H, including the outer link.
pub(in super::super::super) type ReportRows = BTreeMap<&'static str, Vec<Page<(Vec<u8>, Vec<u8>)>>>;
pub(in super::super::super) type Pending = BTreeMap<(String, Vec<u8>), Value>;

#[derive(Default)]
struct Row {
    // One insertion, followed only for heads by up to seven replacements.
    versions: Vec<(u64, Value)>,
    observed: usize,
    later: Option<(u64, Value)>,
}

pub(super) struct Origins {
    rows: BTreeMap<&'static str, BTreeMap<Vec<u8>, Row>>,
    publication: u64,
}

fn report(table: &str, key: &Value) -> bool {
    matches!(table, "report_heads" | "report_receipts")
        || (table == "objects" && key["kind"] == "research-report")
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
            publication,
        };
        let links = history::resolve(ranges, view, &mut origins, budget)?;
        Some((origins, links))
    }

    // Every evaluation-evidence edge is installed with its immutable
    // consumer. Its target must already exist or be inserted atomically.
    pub(super) fn custody(&self, rows: &[super::CustodyRow], budget: &mut Budget) -> Option<()> {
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

    fn record(
        &mut self,
        table: &'static str,
        key: &Value,
        mut value: Value,
        seq: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        value.as_object_mut()?.remove("lastCommit")?;
        budget.json(key)?;
        let row = self
            .rows
            .entry(table)
            .or_default()
            .entry(canonical(key).ok()?)
            .or_default();
        if !row.versions.is_empty() && table != "report_heads" {
            return None;
        }
        let digest = insertion(table, key, value)?["afterDigest"].take();
        budget.json(&digest)?;
        row.versions.push((seq, digest));
        Some(())
    }

    // Cross the already paired preparation index once, between proofs. All
    // versions through this checkpoint have to match, even across gaps.
    pub(super) fn prepared(&self, inventory: &Inventory) -> Option<()> {
        let retained = &inventory.retained;
        let mut unmatched_keys = retained
            .rows
            .iter()
            .flat_map(|page| &page.entries)
            .filter(|r| report(r.table, &r.key))
            .count();
        let mut unmatched_proofs = self
            .rows
            .values()
            .flat_map(|r| r.values())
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
            "heads" if change["key"]["kind"] == "research-report" => {
                let identity = &change["key"]["identity"];
                budget.json(identity)?;
                let stream = canonical(identity).ok()?;
                return (!self
                    .rows
                    .get("report_heads")
                    .is_some_and(|heads| heads.contains_key(&stream)))
                .then_some(());
            }
            "objects" if change["key"]["kind"] == "research-report" => "objects",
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
        if after.is_null() || (table != "report_heads" && !before.is_null()) {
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
