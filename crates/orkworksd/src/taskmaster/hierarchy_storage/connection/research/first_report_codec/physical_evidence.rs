//! The workspace stores both directions of an evidence link as one immutable
//! dependency. Read every key, including keys the supplied lookups omit.
use super::{
    read_pair, scan_keys, table_shape, Budget, CustodyRow, Transaction, Value, LINKED_COLUMNS,
};
use crate::taskmaster::hierarchy_storage::connection::research::report_consumers::proofs::custody_key;
use crate::taskmaster::root_bootstrap::wire::{decode, digest, exact};
use std::collections::HashSet;

const ROW_LIMIT: usize = 2 * 1024 * 1024;

pub(super) fn read(
    at: &Transaction<'_>,
    h: &Value,
    budget: &mut Budget,
) -> Option<(HashSet<Vec<u8>>, Vec<CustodyRow>)> {
    // The report lookup has already checked the objects table shape.
    table_shape(at, "dependencies", LINKED_COLUMNS, budget)?;
    let mut objects = HashSet::new();
    let mut rows = Vec::new();
    for table in ["objects", "dependencies"] {
        let mut lookup = at.prepare(&format!(
            "SELECT key,
                    CASE WHEN typeof(value)='blob' AND length(value)<=?2 THEN value END,
                    CASE WHEN typeof(last_commit)='blob' AND length(last_commit)<=?2 THEN last_commit END,
                    CASE WHEN typeof(sequence)='integer' THEN sequence END
             FROM main.{table} NOT INDEXED WHERE key=?1"
        )).ok()?;
        scan_keys(at, table, budget, |bytes, b| {
            let key = decode(bytes, ROW_LIMIT).ok()?;
            if table == "objects" {
                exact(&key, "kind identity").ok()?;
                key["kind"].as_str()?;
                // The later inventory lookup needs a second copy of each key.
                b.charge(bytes.len())?;
                if !objects.insert(bytes.to_vec()) {
                    return None;
                }
            } else {
                dependency(&key)?;
            }
            if !custody_key(table, &key) {
                return Some(());
            }
            b.observe()?;
            let mut found = lookup.query((bytes, i64::try_from(ROW_LIMIT).ok()?)).ok()?;
            let (stored, mut committed) = read_pair(found.next().ok()??, ROW_LIMIT, h, b)?;
            let origin = committed.as_object_mut()?.remove("lastCommit")?;
            if stored != key || (table == "dependencies" && !committed.as_object()?.is_empty()) {
                return None;
            }
            rows.push(CustodyRow {
                table,
                key,
                committed,
                origin,
            });
            Some(())
        })?;
    }
    Some((objects, rows))
}

// Never classify a malformed key as unrelated. Other registered purposes
// have their own owners and cannot establish direct report custody.
fn dependency(key: &Value) -> Option<()> {
    exact(key, "consumer target purpose").ok()?;
    let purpose = key["purpose"].as_str()?;
    if !matches!(
        purpose,
        "evaluation-evidence"
            | "review-input"
            | "proposal-input"
            | "evaluation-artifact-content"
            | "evaluation-artifact-origin"
            | "child-source-provenance"
    ) {
        return None;
    }
    for name in ["consumer", "target"] {
        let endpoint = &key[name];
        exact(endpoint, "key digest").ok()?;
        digest(&endpoint["digest"]).ok()?;
        exact(&endpoint["key"], "kind identity").ok()?;
        let kind = endpoint["key"]["kind"].as_str()?;
        if kind == "research-report" && purpose != "evaluation-evidence" {
            return None;
        }
    }
    Some(())
}

#[test]
fn the_stored_key_copy_and_both_evidence_lookups_count() {
    use crate::taskmaster::root_bootstrap::wire::canonical;
    use serde_json::json;
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    crate::taskmaster::hierarchy_storage::mechanics::schema::create_catalog(&db).unwrap();
    let h =
        json!({"storageEpoch":"1".repeat(64),"commitSequence":"11","changeDigest":"2".repeat(64)});
    let object = json!({"kind":"assignment-evaluation","identity":{}});
    let edge = json!({"consumer":{"key":object,"digest":"3".repeat(64)},
        "target":{"key":{"kind":"assignment-evidence-source","identity":{}},"digest":"4".repeat(64)},
        "purpose":"evaluation-evidence"});
    let key = canonical(&object).unwrap();
    let dependency = canonical(&edge).unwrap();
    // Isolate the reader's accounting from the logical body and proof checks.
    let value = canonical(&json!({"lastCommit":h})).unwrap();
    let link = canonical(&h).unwrap();
    for (table, bytes) in [("objects", &key), ("dependencies", &dependency)] {
        db.execute(
            &format!("INSERT INTO {table} VALUES (?1, ?2, ?3, 11)"),
            (bytes, &value, &link),
        )
        .unwrap();
    }
    let tx = db.transaction().unwrap();
    // One schema, two scans (page, key, end), two exact seeks.
    let cost = 2 * "dependencies".len()
        + "keyBLOBvalueBLOBlast_commitBLOBsequenceINTEGER".len()
        + 3 * key.len()
        + 2 * dependency.len()
        + 2 * (value.len() + link.len() + 2);
    super::assert_cost(7 + 6 + 2, cost, |b| read(&tx, &h, b).map(drop));
}
