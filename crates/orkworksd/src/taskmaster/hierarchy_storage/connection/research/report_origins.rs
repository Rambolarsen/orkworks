//! Direct lastCommit evidence for the workspace's retained report rows at H.
//! The reader still owes physical coverage and each command's authorization.
use super::super::super::discovery::Inventory;
use super::super::{canonical, sequence, traverse, Page};
use super::{add_link, stream::report_identity, BTreeMap, BTreeSet, Budget, Value, View};

const TABLES: [&str; 3] = ["objects", "report_heads", "report_receipts"];

// Independent key and outer lastCommit observations, including each empty probe.
pub(in super::super::super) type Links = BTreeMap<&'static str, Vec<Page<(Value, Value)>>>;
pub(in super::super::super) type Pending = BTreeMap<(String, Vec<u8>), Value>;

enum Origin {
    Required(u64),
    Proven(Value), // digest at H, even after a subsequent head replacement
    Later,         // first observed at or after publication
}

struct Row {
    origin: Origin,
    previous: Option<(u64, Value)>,
}

pub(super) struct Origins {
    rows: BTreeMap<&'static str, BTreeMap<Vec<u8>, Row>>,
    // First possible change after a known absence.
    first: u64,
    publication: u64,
}

fn report(table: &str, key: &Value) -> bool {
    matches!(table, "report_heads" | "report_receipts")
        || (table == "objects" && key["kind"] == "research-report")
}

impl Origins {
    pub(super) fn read<'a>(
        ranges: &'a Links,
        view: &View,
        publication: u64,
        links: &mut BTreeMap<u64, &'a Value>,
        required: &mut BTreeSet<u64>,
        budget: &mut Budget,
    ) -> Option<Self> {
        if ranges.len() != TABLES.len() {
            return None;
        }
        let mut rows = BTreeMap::new();
        for table in TABLES {
            let mut originals = BTreeMap::new();
            traverse(ranges.get(table)?, view, budget, |(key, link), b| {
                b.json(key)?;
                b.json(link)?;
                let at = add_link(links, &view.predecessor, link)?;
                if at == 1 || report_identity(table, key)?["workspaceId"] != view.workspace {
                    return None;
                }
                required.insert(at);
                b.json(key)?; // canonical key retained until the row/index join
                let row = Row {
                    origin: Origin::Required(at),
                    previous: None,
                };
                originals
                    .insert(canonical(key).ok()?, row)
                    .is_none()
                    .then_some(())
            })?;
            rows.insert(table, originals);
        }
        Some(Self {
            rows,
            first: 2,
            publication,
        })
    }

    // Cross the preparation snapshot once, between proofs. The paired index
    // already proves a unique canonical key and body digest for every row.
    pub(super) fn prepared(
        &mut self,
        inventory: &Inventory,
        consecutive_from: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        let p = sequence(&inventory.view.predecessor)?;
        self.first = p.checked_add(1)?;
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
            .filter(|row| row.previous.is_some())
            .count();
        for entry in retained.index.iter().flat_map(|page| &page.entries) {
            let Some(row) = self
                .rows
                .get_mut(entry.table)
                .and_then(|r| r.get_mut(&entry.key))
            else {
                continue;
            };
            // Only exact report keys at H can match, even in the shared objects table.
            unmatched_keys = unmatched_keys.checked_sub(1)?;
            if let Some((last, after)) = &row.previous {
                unmatched_proofs = unmatched_proofs.checked_sub(1)?;
                if *last >= consecutive_from && *after != entry.digest {
                    return None;
                }
            } else if consecutive_from <= 2 {
                return None;
            }
            match &row.origin {
                Origin::Proven(digest) if *digest == entry.digest => (),
                Origin::Required(at) if *at > p && entry.table == "report_heads" => {
                    budget.charge(entry.digest.len())?;
                    row.previous = Some((p, Value::String(entry.digest.clone())));
                }
                _ => return None,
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
        if !report(table, &change["key"]) {
            return Some(());
        }
        let rows = self.rows.get_mut(table)?;
        let published = seq >= self.publication;
        if published && !rows.contains_key(key) {
            budget.charge(key.len())?;
            rows.insert(
                key.to_vec(),
                Row {
                    origin: Origin::Later,
                    previous: None,
                },
            );
        }
        let row = rows.get_mut(key)?;
        let before = &change["beforeDigest"];
        let after = &change["afterDigest"];
        if seq == 1 || after.is_null() || (table != "report_heads" && !before.is_null()) {
            return None;
        }
        // H and preparation are independent checkpoints. A gap can conceal
        // a head replacement, never a deletion or a second insertion.
        let first = if published {
            self.publication
        } else {
            self.first
        };
        if let Some((last, digest)) = &row.previous {
            let known = last.checked_add(1)?.max(first) >= consecutive_from;
            if before.is_null() || (known && digest != before) {
                return None;
            }
        } else if consecutive_from <= first && !before.is_null() {
            return None;
        }
        match row.origin {
            Origin::Required(at) if seq == at => {
                budget.json(after)?;
                row.origin = Origin::Proven(after.clone());
            }
            Origin::Required(at) if seq < at && table == "report_heads" => (),
            Origin::Proven(_) | Origin::Later if published => (),
            _ => return None,
        }
        row.previous = Some((seq, after.clone()));
        Some(())
    }

    pub(super) fn finish(self) -> Option<Pending> {
        let mut pending = Pending::new();
        for (table, rows) in self.rows {
            for (key, row) in rows {
                match row.origin {
                    Origin::Required(_) => return None,
                    Origin::Proven(digest) => {
                        pending.insert((table.to_owned(), key), digest);
                    }
                    Origin::Later => (),
                }
            }
        }
        Some(pending)
    }
}
