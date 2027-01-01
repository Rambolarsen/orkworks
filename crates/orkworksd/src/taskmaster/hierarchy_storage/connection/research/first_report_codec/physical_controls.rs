//! Compare the research controls at H with paired retained
//! rows. The earlier parent check captures the runtime family.
//! Other owners still owe their own source codecs and original proofs.
use super::{read_pair, scan_linked, sequence, Budget, ControlInputs, CustodyRow, RegistryProof};
use crate::taskmaster::hierarchy_storage::connection::research::{
    accounting::Charge,
    ledger::{add_link, check_manifest},
    retained::{control_table, Row as RetainedRow},
};
use crate::taskmaster::root_bootstrap::wire::decode;
use rusqlite::{Row, Transaction};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

// Complete {key,value} limits from the control prefix and lifecycle profile.
pub(super) const FAMILIES: [(&str, usize); 9] = [
    ("research_lifecycle_state", 16 * 1024),
    ("research_run_controls", 1024 * 1024),
    ("research_plan_controls", 16 * 1024),
    ("research_task_controls", 16 * 1024),
    ("research_launch_controls", 32 * 1024),
    ("research_session_states", 16 * 1024),
    ("research_collections", 16 * 1024),
    ("research_expectations", 16 * 1024),
    ("research_control_inputs", 64 * 1024),
];

pub(super) fn check(
    at: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    custody: &[CustodyRow],
    budget: &mut Budget,
) -> Option<()> {
    peer_charges(
        proof,
        &local.selection.before.root["runId"],
        custody,
        budget,
    )?;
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
        // The start proof independently reconstructs all three committed
        // bodies. Require their actual rows and excluded links as well.
        let child = matches!(
            table,
            "research_task_controls" | "research_launch_controls" | "research_session_states"
        );
        let mut started = child.then_some(&local.preparation.reservation_key);
        scan_linked(at, table, limit, budget, |row, b| {
            let (key, mut value) = read(row, limit, h, b)?;
            let original = retained.remove(&key)?;
            if key["workspaceId"] != original.run["workspaceId"]
                || key["runId"] != original.run["runId"]
                || (table == "research_lifecycle_state" && key != original.run)
            {
                return None;
            }
            if let Some(source) = expected.remove(&key) {
                if source != &value {
                    return None;
                }
            } else if started == Some(&key) {
                if value["lastCommit"] != local.selection.before.run["value"]["lastCommit"] {
                    return None;
                }
                started = None;
            } else if key["runId"] == local.selection.before.root["runId"] {
                // Every publisher row in these nine families needs an
                // independent origin in this one-task prefix.
                return None;
            }
            let link = value.as_object_mut()?.remove("lastCommit")?;
            let digest = digests.get(row.get_ref(0).ok()?.as_blob().ok()?)?;
            origins.push((original, *digest, link));
            (original.committed == value).then_some(())
        })?;
        if !retained.is_empty() || !expected.is_empty() || started.is_some() {
            return None;
        }
    }
    check_origins(&origins, local, budget)
}

// The registry already measured the publisher and the whole workspace.
// A workspace total alone cannot identify which peer paid for a control.
fn peer_charges(
    proof: &RegistryProof<'_>,
    publisher: &Value,
    custody: &[CustodyRow],
    budget: &mut Budget,
) -> Option<()> {
    let mut peers = HashMap::new();
    for row in proof.retained.rows.iter().flat_map(|p| &p.entries) {
        let run = &row.run["runId"];
        if run == publisher || !control_table(row.table) {
            continue;
        }
        // Include runtime attachments, captured separately from FAMILIES.
        budget.json(&row.key)?;
        budget.json(&row.committed)?;
        peers
            .entry(run)
            .or_insert_with(Charge::default)
            .record(&row.key, None, &row.committed)?;
    }
    for row in custody
        .iter()
        .filter(|r| r.table == "quota_usage" && r.key["resource"] == "child-control-retained-bytes")
    {
        let charge = peers.remove(&row.key["owner"]["runId"])?;
        let used = charge.apply(0, 8 * 1024 * 1024)?;
        if row.committed["used"] != used.to_string() {
            return None;
        }
    }
    peers.is_empty().then_some(())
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
    for anchor in [predecessor, &prep.commit, local.evidence.spawn_intent?, h] {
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
            // A direct proof can expose an earlier occurrence missing from
            // both retained indexes and the physical snapshot at H.
            if !super::owners::supports(table) {
                return None;
            }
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
        let immutable = change["table"] == "research_control_inputs";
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
        .flat_map(|page| &page.entries);
    let mut originals = HashMap::new();
    let plan = &local.preparation.authorization["body"]["intent"]["controls"]["plan"];
    for row in [local.selection.before.run, local.evidence.selector?, plan]
        .into_iter()
        .chain(rows)
    {
        if row["table"] == table
            && sequence(&row["value"]["lastCommit"])? <= through
            && originals.insert(&row["key"], &row["value"]).is_some()
        {
            return None;
        }
    }
    Some(originals)
}

pub(super) fn read(
    row: &Row<'_>,
    limit: usize,
    h: &Value,
    budget: &mut Budget,
) -> Option<(Value, Value)> {
    let pair = limit.checked_sub(br#"{"key":,"value":}"#.len())?;
    read_pair(row, pair, h, budget)
}

#[test]
fn the_complete_control_wrapper_and_all_four_columns_must_fit() {
    use crate::taskmaster::root_bootstrap::wire::canonical;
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
        super::scan(rows, budget, |row, b| read(row, limit, &h, b).map(drop))
    };
    // Page, row, EOF.
    let cost = key.len() + value.len() + link.len() + 1;
    super::assert_cost(3, cost, |budget| check(4096, budget));
    assert!(check(4095, &mut Budget::new()).is_none());
}
