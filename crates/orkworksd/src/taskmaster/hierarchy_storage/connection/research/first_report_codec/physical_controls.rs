//! Compare the five control ranges at H with the already paired retained
//! rows. The local selection and history also supply the exact outer links.
//! Other owners still owe their own source codecs and original proofs.
use super::{scan, sequence, table_shape, Budget, ControlInputs, RegistryProof, LINKED_COLUMNS};
use crate::taskmaster::hierarchy_storage::connection::research::{
    ledger::{add_link, check_manifest},
    report_consumers::proofs::covered_history,
    retained::Row as RetainedRow,
};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode};
use rusqlite::{Row, Transaction};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

// Complete canonical {key,value} wrapper limits from the control prefix.
const FAMILIES: [(&str, usize); 5] = [
    ("research_run_controls", 1024 * 1024),
    ("research_collections", 16 * 1024),
    ("research_expectations", 16 * 1024),
    ("research_control_inputs", 64 * 1024),
    ("research_runtime_attachments", 4 * 1024),
];

pub(super) fn check(
    at: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<()> {
    let h = &proof.before.predecessor;
    let through = sequence(h)?;
    let mut origins = Vec::new();
    for (table, limit) in FAMILIES {
        // Retained::paired has proved unique keys and matching index entries.
        // Borrow those keys and the already charged local pages.
        let mut retained: HashMap<_, _> = proof
            .retained
            .rows
            .iter()
            .flat_map(|page| &page.entries)
            .filter(|row| row.table == table)
            .map(|row| (&row.key, row))
            .collect();
        let digests: HashMap<_, _> = proof
            .retained
            .index
            .iter()
            .flat_map(|page| &page.entries)
            .filter(|entry| entry.table == table)
            .map(|entry| (entry.key.as_slice(), entry.digest.as_str()))
            .collect();
        let mut expected = originals(local, table, through)?;
        table_shape(at, table, LINKED_COLUMNS, budget)?;
        // Keep every key visible. Oversize and mistyped columns fail the
        // read rather than disappearing behind a WHERE clause.
        let mut sql = at.prepare(&format!(
            "SELECT CASE WHEN typeof(key)='blob' AND length(key)<=?1 THEN key END,
                    CASE WHEN typeof(value)='blob' AND length(value)<=?1 THEN value END,
                    CASE WHEN typeof(last_commit)='blob' AND length(last_commit)<=?1 THEN last_commit END,
                    CASE WHEN typeof(sequence)='integer' THEN sequence END
             FROM main.{table} NOT INDEXED"
        )).ok()?;
        let rows = sql.query([i64::try_from(limit).ok()?]).ok()?;
        scan(rows, budget, |row, b| {
            let (key, mut value) = read(row, limit, h, b)?;
            let original = retained.remove(&key)?;
            if key["workspaceId"] != original.run["workspaceId"]
                || key["runId"] != original.run["runId"]
            {
                return None;
            }
            if let Some(source) = expected.remove(&key) {
                if source != &value {
                    return None;
                }
            } else if covered_history(table, &key, &local.selection)
                || (key["runId"] == local.selection.before.root["runId"]
                    && matches!(
                        table,
                        "research_run_controls" | "research_collections" | "research_expectations"
                    ))
            {
                return None;
            }
            let link = value.as_object_mut()?.remove("lastCommit")?;
            let digest = digests.get(row.get_ref(0).ok()?.as_blob().ok()?)?;
            origins.push((original, *digest, link));
            (original.committed == value).then_some(())
        })?;
        if !retained.is_empty() || !expected.is_empty() {
            return None;
        }
    }
    check_origins(&origins, local, budget)
}

// The index commitments are already paired with the retained bodies. A
// known proof must agree even when the row belongs to another run. An
// omitted unrelated proof still need not be fetched recursively.
fn check_origins(
    rows: &[(&RetainedRow, &str, Value)],
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<()> {
    let h = local.selection.before.header;
    let prep = local.preparation;
    let predecessor = &prep.inventory.as_ref()?.view.predecessor;
    let mut links = BTreeMap::new();
    prep.link_source_origins(predecessor, &mut links)?;
    for anchor in [predecessor, &prep.commit, h] {
        add_link(&mut links, h, anchor)?;
    }

    let proofs = local.evidence.manifests;
    let mut recorded = HashMap::from(FAMILIES.map(|(name, _)| (name, HashMap::new())));
    for (row, digest, link) in rows {
        let seq = add_link(&mut links, h, link)?;
        recorded.get_mut(row.table)?.insert(
            &row.key,
            Origin {
                at: seq,
                digest,
                pending: proofs.contains_key(&seq),
                previous: None,
            },
        );
    }

    // Charge one additional pass over supplied proofs, independent of
    // the row count. Evidence::verify already checked unique changes.
    let mut consecutive_from = 1;
    for (&seq, bytes) in proofs.range(..=sequence(h)?) {
        if seq > 1 && !proofs.contains_key(&(seq - 1)) {
            consecutive_from = seq;
        }
        budget.observe()?;
        budget.charge(bytes.len())?;
        let mut manifest = decode(bytes, 2 * 1024 * 1024).ok()?;
        if let Some(link) = links.get(&seq) {
            check_manifest(&manifest, &prep.workspace_id, seq, link, &links)?;
        } else if seq > 1
            && links
                .get(&(seq - 1))
                .is_some_and(|known| **known != manifest["predecessor"])
        {
            return None;
        }
        for change in manifest["changes"].as_array_mut()? {
            let table = change["table"].as_str()?;
            let Some(entries) = recorded.get_mut(table) else {
                continue;
            };
            entries
                .get_mut(&change["key"])?
                .observe(change, seq, consecutive_from)?;
        }
    }
    recorded
        .into_values()
        .flatten()
        .all(|(_, row)| !row.pending)
        .then_some(())
}

struct Origin<'a> {
    at: u64,
    digest: &'a str,
    pending: bool,
    previous: Option<(u64, Value)>,
}

impl Origin<'_> {
    fn observe(&mut self, change: &mut Value, seq: u64, consecutive_from: u64) -> Option<()> {
        let immutable = matches!(
            change["table"].as_str()?,
            "research_control_inputs" | "research_runtime_attachments"
        );
        let before = &change["beforeDigest"];
        let after = change["afterDigest"].as_str()?;
        if seq == 1 || seq > self.at || (immutable && (seq != self.at || !before.is_null())) {
            return None;
        }
        // A retired task still owns its row. A gap may hide a replacement,
        // but never a deletion and reinsertion. Initialization has no controls.
        if let Some((previous, digest)) = &self.previous {
            if before.is_null() || (*previous >= consecutive_from && before != digest) {
                return None;
            }
        } else if consecutive_from <= 2 && !before.is_null() {
            return None;
        }
        if seq == self.at {
            if after != self.digest {
                return None;
            }
            self.pending = false;
        } else {
            self.previous = Some((seq, change["afterDigest"].take()));
        }
        Some(())
    }
}

// History may extend past H. It never supplies an original value for the
// new child input or for a later parent reassessment.
fn originals<'a>(
    local: &'a ControlInputs<'_>,
    table: &str,
    through: u64,
) -> Option<HashMap<&'a Value, &'a Value>> {
    let history = local.evidence.history;
    let rows = local
        .consumers
        .collections
        .iter()
        .chain(&local.consumers.expectations)
        .chain(&history.inputs)
        .chain(&history.runtimes)
        .flat_map(|page| &page.entries);
    let mut originals = HashMap::new();
    for row in std::iter::once(local.selection.before.run).chain(rows) {
        if row["table"] == table
            && sequence(&row["value"]["lastCommit"])? <= through
            && originals.insert(&row["key"], &row["value"]).is_some()
        {
            return None;
        }
    }
    Some(originals)
}

fn read(row: &Row<'_>, limit: usize, h: &Value, budget: &mut Budget) -> Option<(Value, Value)> {
    let key = row.get_ref(0).ok()?.as_blob().ok()?;
    let value = row.get_ref(1).ok()?.as_blob().ok()?;
    let link = row.get_ref(2).ok()?.as_blob().ok()?;
    let stored = row.get::<_, i64>(3).ok()?;
    budget.charge(key.len())?;
    budget.charge(value.len())?;
    budget.charge(link.len())?;
    budget.json(&stored)?;
    // Both blobs are individually limited by the statement.
    if key.len() + value.len() + br#"{"key":,"value":}"#.len() > limit {
        return None;
    }
    let key = decode(key, limit).ok()?;
    let value = decode(value, limit).ok()?;
    let origin = &value["lastCommit"];
    let seq = sequence(origin)?;
    if seq != u64::try_from(stored).ok()?
        || origin["storageEpoch"] != h["storageEpoch"]
        || (origin != h && seq >= sequence(h)?)
        || canonical(origin).ok()? != link
    {
        return None;
    }
    Some((key, value))
}

#[test]
fn the_complete_control_wrapper_and_all_four_columns_must_fit() {
    use serde_json::json;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let h =
        json!({"storageEpoch":"1".repeat(64),"commitSequence":"11","changeDigest":"2".repeat(64)});
    let origin = json!({"storageEpoch":h["storageEpoch"],"commitSequence":"8","changeDigest":"a".repeat(64)});
    // Isolate the physical reader with one synthetic 4 KiB wrapper.
    let mut wrapper = json!({"key":{"runId":"peer"},"value":{"padding":"","lastCommit":origin}});
    wrapper["value"]["padding"] = json!("x".repeat(4096 - canonical(&wrapper).unwrap().len()));
    assert_eq!(canonical(&wrapper).unwrap().len(), 4096);
    let key = canonical(&wrapper["key"]).unwrap();
    let value = canonical(&wrapper["value"]).unwrap();
    let link = canonical(&origin).unwrap();
    let check = |limit, budget: &mut Budget| {
        let mut sql = db.prepare("SELECT ?1, ?2, ?3, 8").unwrap();
        let rows = sql.query((&key, &value, &link)).unwrap();
        scan(rows, budget, |row, b| read(row, limit, &h, b).map(drop))
    };
    // Page, row, EOF.
    let cost = key.len() + value.len() + link.len() + 1;
    super::assert_cost(3, cost, |budget| check(4096, budget));
    assert!(check(4095, &mut Budget::new()).is_none());
}
