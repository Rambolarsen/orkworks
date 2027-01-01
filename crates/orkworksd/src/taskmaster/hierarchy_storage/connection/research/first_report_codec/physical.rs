//! Compare the report projections with the owner's original transaction at H.
//! Read keys in full, even for other runs. Compare controls and evidence
//! with their retained projections. Never open, advance or repair a store.
use super::super::super::{
    ledger::sequence,
    proof::CHANGE_DOMAIN,
    report_consumers::proofs::{
        admission_quota, attachment, preparation_quota, CustodyRow, REGISTRATION,
    },
};
use super::{Budget, ControlInputs, RegistryProof};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode, exact};
use rusqlite::{Row, Rows, Statement, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};

#[path = "physical_controls.rs"]
mod controls;
#[path = "physical_evidence.rs"]
mod evidence;
#[path = "physical_owners.rs"]
mod owners;
#[path = "physical_stored.rs"]
pub(super) mod stored;

const TABLES: [&str; 3] = ["heads", "report_heads", "report_receipts"];
const LINKED_COLUMNS: &[(&str, &str)] = &[
    ("key", "BLOB"),
    ("value", "BLOB"),
    ("last_commit", "BLOB"),
    ("sequence", "INTEGER"),
];

pub(super) struct Capture<'a> {
    object_keys: HashSet<Vec<u8>>,
    reports: Statement<'a>,
    pub(super) custody: Vec<CustodyRow>,
}

// Read run and assignment origins before computing the set of required
// proofs. Keep the complete object key set for the later inventory comparison.
pub(super) fn capture<'a>(
    at: &'a Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<Capture<'a>> {
    if at.is_autocommit() {
        return None;
    }
    let h = &proof.before.predecessor;
    header(at, h, &local.preparation.workspace_id, budget)?;
    owners::check(at, local, budget)?;
    let reports = linked_lookup(at, "objects", budget)?;
    let (object_keys, mut custody) = evidence::read(at, h, budget)?;
    // Parent replacements require their original runtime insertions. Capture
    // those links before selecting the set of direct proofs.
    for table in owners::LINKED {
        read_owner(at, h, table, &mut custody, budget)?;
    }
    read_balances(at, h, local.balances, &mut custody, budget)?;
    Some(Capture {
        object_keys,
        reports,
        custody,
    })
}

pub(super) fn check(
    at: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    mut captured: Capture<'_>,
    budget: &mut Budget,
) -> Option<()> {
    // Both retained indexes have already been paired with their rows
    // and charged. Neither can contain an owner absent from this prefix.
    let earlier = &local.preparation.inventory.as_ref()?.retained;
    if earlier
        .index
        .iter()
        .flat_map(|p| &p.entries)
        .any(|entry| !owners::retained(entry.table))
    {
        return None;
    }
    for entry in proof.retained.index.iter().flat_map(|p| &p.entries) {
        if !owners::retained(entry.table) {
            return None;
        }
        if entry.table == "objects" && !captured.object_keys.remove(&entry.key) {
            return None;
        }
    }
    if !captured.object_keys.is_empty() {
        return None;
    }
    for (key, value) in local
        .report_rows
        .get("objects")?
        .iter()
        .flat_map(|p| &p.entries)
    {
        linked_row(&mut captured.reports, key, value, budget)?;
    }
    for table in TABLES {
        // Both projections have already been exhausted, paired and charged.
        // Borrow the index keys so even a shared non-report key must match.
        let mut expected: HashMap<&[u8], Option<&[u8]>> = proof
            .retained
            .index
            .iter()
            .flat_map(|p| &p.entries)
            .filter(|entry| entry.table == table)
            .map(|entry| (entry.key.as_slice(), None))
            .collect();
        if table != "heads" {
            for (key, value) in local
                .report_rows
                .get(table)?
                .iter()
                .flat_map(|p| &p.entries)
            {
                let slot = expected.get_mut(key.as_slice())?;
                if slot.replace(value).is_some() {
                    return None;
                }
            }
        }
        family(at, table, expected, budget)?;
    }

    attachment::retained(local.preparation, proof.retained, &captured.custody)?;
    direct_proofs(
        at,
        sequence(&proof.before.predecessor)?,
        local.evidence.manifests,
        budget,
    )?;
    controls::check(at, proof, local, budget)
}

// One streaming page when nonempty, each occurrence, and a separate EOF
// probe. A failed step, including on the last probe, is never exhaustion.
fn scan(
    mut rows: Rows<'_>,
    budget: &mut Budget,
    mut visit: impl FnMut(&Row<'_>, &mut Budget) -> Option<()>,
) -> Option<()> {
    let mut first = true;
    loop {
        budget.observe()?;
        let Some(row) = rows.next().ok()? else {
            return Some(());
        };
        if first {
            budget.observe()?;
            first = false;
        }
        visit(row, budget)?;
    }
}

// Only fixed main tables participate. A view or a generated projection
// could hide a row even behind a seemingly complete unfiltered SELECT.
fn table_shape(
    at: &Transaction<'_>,
    table: &str,
    columns: &[(&str, &str)],
    budget: &mut Budget,
) -> Option<()> {
    budget.observe()?;
    budget.charge(table.len())?;
    let width = i64::try_from(columns.len()).ok()?;
    let valid = at
        .query_row(&format!("PRAGMA main.table_list('{table}')"), [], |row| {
            Ok(row.get_ref(0)?.as_str().ok() == Some("main")
                && row.get_ref(1)?.as_str().ok() == Some(table)
                && row.get_ref(2)?.as_str().ok() == Some("table")
                && row.get::<_, i64>(3)? == width
                && (table == "store_header"
                    || row.get::<_, i64>(4)? == i64::from(table != "commit_proof")))
        })
        .ok()?;
    if !valid {
        return None;
    }
    budget.charge(table.len())?;
    let mut info = at
        .prepare(&format!("PRAGMA main.table_xinfo('{table}')"))
        .ok()?;
    let mut remaining = columns.iter().enumerate();
    scan(info.query([]).ok()?, budget, |row, b| {
        let (i, &(name, kind)) = remaining.next()?;
        b.charge(name.len().checked_add(kind.len())?)?;
        (row.get_ref(1).ok()?.as_str().ok()? == name
            && row
                .get_ref(2)
                .ok()?
                .as_str()
                .ok()?
                .eq_ignore_ascii_case(kind)
            && row.get::<_, i64>(5).ok()? == i64::from(i == 0)
            && row.get::<_, i64>(6).ok()? == 0)
            .then_some(())
    })?;
    remaining.next().is_none().then_some(())
}

fn header(at: &Transaction<'_>, h: &Value, workspace: &str, budget: &mut Budget) -> Option<()> {
    table_shape(
        at,
        "store_header",
        &[
            ("singleton", "INTEGER"),
            ("schema_version", "INTEGER"),
            ("workspace_id", "TEXT"),
            ("storage_epoch", "TEXT"),
            ("latest", "BLOB"),
        ],
        budget,
    )?;
    let epoch = h["storageEpoch"].as_str()?;
    budget.json(h)?;
    let latest = canonical(h).ok()?;
    let mut stmt = at
        .prepare(
            "SELECT singleton, schema_version, workspace_id, storage_epoch, latest
         FROM main.store_header NOT INDEXED",
        )
        .ok()?;
    let mut seen = false;
    scan(stmt.query([]).ok()?, budget, |row, b| {
        if seen || row.get::<_, i64>(0).ok()? != 1 || row.get::<_, i64>(1).ok()? != 7 {
            return None;
        }
        seen = true;
        let id = row.get_ref(2).ok()?.as_str().ok()?;
        let storage = row.get_ref(3).ok()?.as_str().ok()?;
        let link = row.get_ref(4).ok()?.as_blob().ok()?;
        b.charge(id.len())?;
        b.charge(storage.len())?;
        b.charge(link.len())?;
        (id == workspace && storage == epoch && link == latest).then_some(())
    })?;
    seen.then_some(())
}

fn linked_lookup<'a>(
    at: &'a Transaction<'_>,
    table: &str,
    budget: &mut Budget,
) -> Option<Statement<'a>> {
    table_shape(at, table, LINKED_COLUMNS, budget)?;
    at.prepare(&format!(
        "SELECT CASE WHEN typeof(value)='blob' AND length(value)=?2 THEN value END,
                CASE WHEN typeof(last_commit)='blob' AND length(last_commit)=?3 THEN last_commit END,
                CASE WHEN typeof(sequence)='integer' THEN sequence END
         FROM main.{table} NOT INDEXED WHERE key=?1"
    )).ok()
}

// The logical checks validated the complete canonical value. Match the
// stored bytes and both redundant columns to that same outer link.
fn linked_row(
    lookup: &mut Statement<'_>,
    key: &[u8],
    bytes: &[u8],
    budget: &mut Budget,
) -> Option<()> {
    #[derive(serde::Deserialize)]
    struct Link {
        #[serde(rename = "lastCommit")]
        commit: serde_json::Value,
    }
    budget.observe()?;
    budget.charge(key.len())?;
    budget.charge(bytes.len())?;
    let Link { commit } = serde_json::from_slice(bytes).ok()?;
    let seq = i64::try_from(sequence(&commit)?).ok()?;
    let link = canonical(&commit).ok()?;
    budget.charge(link.len())?;
    budget.json(&seq)?;
    let size = i64::try_from(bytes.len()).ok()?;
    let link_size = i64::try_from(link.len()).ok()?;
    let mut found = lookup.query((key, size, link_size)).ok()?;
    let row = found.next().ok()??;
    (row.get_ref(0).ok()?.as_blob().ok()? == bytes
        && row.get_ref(1).ok()?.as_blob().ok()? == link
        && row.get::<_, i64>(2).ok()? == seq)
        .then_some(())
}

fn family(
    at: &Transaction<'_>,
    table: &str,
    mut expected: HashMap<&[u8], Option<&[u8]>>,
    budget: &mut Budget,
) -> Option<()> {
    let mut lookup = linked_lookup(at, table, budget)?;
    scan_keys(at, table, budget, |key, b| {
        if let Some(bytes) = expected.remove(key)? {
            linked_row(&mut lookup, key, bytes, b)?;
        }
        Some(())
    })?;
    expected.is_empty().then_some(())
}

fn scan_keys(
    at: &Transaction<'_>,
    table: &str,
    budget: &mut Budget,
    mut visit: impl FnMut(&[u8], &mut Budget) -> Option<()>,
) -> Option<()> {
    // No predicate, OFFSET or secondary index can select a subset. The
    // WITHOUT ROWID primary key is also the exact, unique lookup below.
    let mut keys = at
        .prepare(&format!(
            "SELECT CASE WHEN typeof(key)='blob' AND length(key) <= 2097152 THEN key END
         FROM main.{table} NOT INDEXED"
        ))
        .ok()?;
    let rows = keys.query([]).ok()?;
    scan(rows, budget, |row, b| {
        let key = row.get_ref(0).ok()?.as_blob().ok()?;
        b.charge(key.len())?;
        visit(key, b)
    })
}

// The four report and control balances are exact before-images. Discover
// preparation and admission counters independently, including other runs and
// the pending draft. A point lookup can miss extra owners.
fn read_balances(
    at: &Transaction<'_>,
    h: &Value,
    balances: &[(Value, Value)],
    rows: &mut Vec<CustodyRow>,
    budget: &mut Budget,
) -> Option<()> {
    if balances.len() != 4 {
        return None;
    }
    let mut remaining = balances.len();
    let limit = 2 * 1024 * 1024;
    scan_linked(at, "quota_usage", limit, budget, |row, b| {
        let (key, mut committed) = read_pair(row, limit, h, b)?;
        if balances.iter().any(|(k, v)| *k == key && *v == committed) {
            remaining = remaining.checked_sub(1)?;
        } else if preparation_quota(&key) || admission_quota(&key) {
            let origin = committed.as_object_mut()?.remove("lastCommit")?;
            rows.push(CustodyRow {
                table: "quota_usage",
                key,
                committed,
                origin,
            });
        }
        Some(())
    })?;
    (remaining == 0).then_some(())
}

// Preparation value limits include links but exclude the separate key.
// The runtime limit covers the complete control wrapper, including its key.
fn read_owner(
    at: &Transaction<'_>,
    h: &Value,
    table: &'static str,
    rows: &mut Vec<CustodyRow>,
    budget: &mut Budget,
) -> Option<()> {
    let limit = match table {
        "root_preparations" | "root_drafts" => 1_081_344,
        REGISTRATION
        | "preparation_artifacts"
        | "summary_state"
        | "research_preparation_authorizations"
        | "child_preparation_authorizations"
        | "research_objects"
        | "ordinary_child_lineage" => 2 * 1024 * 1024,
        "research_attachments"
        | "child_attachments"
        | "research_plan_approvals"
        | "research_reservations"
        | "research_allocations" => 16 * 1024,
        "run_states" | "parent_attachments" | "research_runtime_attachments" => 4096,
        _ => return None,
    };
    let field = owners::link_field(table);
    scan_linked(at, table, limit, budget, |row, b| {
        let (key, mut committed) = if table == "research_runtime_attachments" {
            controls::read(row, limit, h, b)?
        } else {
            let total = if matches!(table, "research_attachments" | "child_attachments")
                || attachment::launch_source(table)
            {
                limit
            } else {
                2 * 1024 * 1024
            };
            read_linked_pair(row, total, h, field, b)?
        };
        let origin = committed.as_object_mut()?.remove(field)?;
        if table == REGISTRATION {
            owners::registration(&key, &committed)?;
        }
        if table == "research_objects" {
            exact(&key, "kind identity").ok()?;
            key["kind"].as_str()?;
        }
        if table == "ordinary_child_lineage"
            && committed
                .get_mut("linkage")?
                .as_object_mut()?
                .remove("preparationCommit")?
                != origin
        {
            return None;
        }
        if table == "summary_state" {
            let checkpoint = committed.get_mut("checkpoint")?;
            if !checkpoint.is_null() && checkpoint.as_object_mut()?.remove("applied")? != origin {
                return None;
            }
        }
        if matches!(table, "root_preparations" | "research_plan_approvals") {
            let receipt = committed.get_mut("receipt")?;
            if canonical(receipt).ok()?.len() > 4096
                || receipt.as_object_mut()?.remove("commit")? != origin
            {
                return None;
            }
        }
        rows.push(CustodyRow {
            table,
            key,
            committed,
            origin,
        });
        Some(())
    })
}

// Read every row. Oversized or mistyped fields must fail the scan, never
// disappear behind a predicate. Callers also enforce the family's total.
fn scan_linked(
    at: &Transaction<'_>,
    table: &'static str,
    limit: usize,
    budget: &mut Budget,
    visit: impl FnMut(&Row<'_>, &mut Budget) -> Option<()>,
) -> Option<()> {
    table_shape(at, table, LINKED_COLUMNS, budget)?;
    let mut sql = at.prepare(&format!(
        "SELECT CASE WHEN typeof(key)='blob' AND length(key)<=?1 THEN key END,
                CASE WHEN typeof(value)='blob' AND length(value)<=?1 THEN value END,
                CASE WHEN typeof(last_commit)='blob' AND length(last_commit)<=?1 THEN last_commit END,
                CASE WHEN typeof(sequence)='integer' THEN sequence END
         FROM main.{table} NOT INDEXED"
    )).ok()?;
    let rows = sql.query([i64::try_from(limit).ok()?]).ok()?;
    scan(rows, budget, visit)
}

fn read_pair(
    row: &Row<'_>,
    limit: usize,
    h: &Value,
    budget: &mut Budget,
) -> Option<(Value, Value)> {
    read_linked_pair(row, limit, h, "lastCommit", budget)
}

fn read_linked_pair(
    row: &Row<'_>,
    limit: usize,
    h: &Value,
    field: &str,
    budget: &mut Budget,
) -> Option<(Value, Value)> {
    let key = row.get_ref(0).ok()?.as_blob().ok()?;
    let value = row.get_ref(1).ok()?.as_blob().ok()?;
    let link = row.get_ref(2).ok()?.as_blob().ok()?;
    let stored = row.get::<_, i64>(3).ok()?;
    budget.charge(key.len())?;
    budget.charge(value.len())?;
    budget.charge(link.len())?;
    budget.json(&stored)?;
    // Both blobs are individually limited by the statement.
    if key.len() + value.len() > limit {
        return None;
    }
    let key = decode(key, limit).ok()?;
    let value = decode(value, limit).ok()?;
    let origin = &value[field];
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

// Evidence::verify has already bound these canonical manifest bytes to
// their links under the format-7 domain. Resolve each direct read once,
// including shared origins. C and later assessments are outside H.
fn direct_proofs(
    at: &Transaction<'_>,
    through: u64,
    manifests: &BTreeMap<u64, Vec<u8>>,
    budget: &mut Budget,
) -> Option<()> {
    table_shape(
        at,
        "commit_proof",
        &[
            ("sequence", "INTEGER"),
            ("body", "BLOB"),
            ("change_digest", "TEXT"),
        ],
        budget,
    )?;
    // Probe only the range above the trusted header. A future entry
    // contradicts this snapshot even if intervening proofs are absent.
    budget.observe()?;
    budget.json(&through)?;
    let future: bool = at
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM main.commit_proof NOT INDEXED WHERE sequence > ?1)",
            [i64::try_from(through).ok()?],
            |row| row.get(0),
        )
        .ok()?;
    if future {
        return None;
    }
    let mut lookup = at
        .prepare(
            "SELECT 1 FROM main.commit_proof NOT INDEXED
             WHERE sequence = ?1
               AND CASE WHEN typeof(body) = 'blob' AND length(body) = length(?2)
                        THEN body = ?2 ELSE 0 END
               AND typeof(change_digest) = 'text' AND change_digest = ?3 COLLATE BINARY",
        )
        .ok()?;
    for (&seq, body) in manifests.range(..=through) {
        budget.observe()?;
        budget.json(&seq)?;
        budget.charge(body.len())?;
        budget.charge(64)?;
        let digest = Sha256::new()
            .chain_update(CHANGE_DOMAIN)
            .chain_update(b"\n")
            .chain_update(body)
            .finalize();
        lookup
            .query_row(
                (i64::try_from(seq).ok()?, body, hex::encode(digest)),
                |_| Ok(()),
            )
            .ok()?;
    }
    Some(())
}

#[test]
fn run_value_limit_excludes_the_key_and_charges_the_whole_scan() {
    for (table, limit) in [
        ("run_states", 4096),
        ("parent_attachments", 4096),
        ("root_preparations", 1_081_344),
        ("root_drafts", 1_081_344),
        ("preparation_artifacts", 2 * 1024 * 1024),
    ] {
        check_owner_limit(table, limit);
    }
}

#[cfg(test)]
fn check_owner_limit(table: &'static str, limit: usize) {
    use serde_json::json;
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(&format!("CREATE TABLE {table} (
        key BLOB PRIMARY KEY, value BLOB NOT NULL, last_commit BLOB NOT NULL, sequence INTEGER NOT NULL
    ) WITHOUT ROWID")).unwrap();
    let h = json!({"storageEpoch":"1".repeat(64), "commitSequence":"11", "changeDigest":"2".repeat(64)});
    let key = canonical(&match table {
        "parent_attachments" => json!("parent"),
        "root_drafts" => json!("w"),
        "preparation_artifacts" => json!({"workspaceId":"w","runId":"run","referenceId":"ref"}),
        _ => json!({"workspaceId":"w", "runId":format!("{}-1", "a".repeat(64))}),
    })
    .unwrap();
    let link = canonical(&h).unwrap();
    // Measure the storage envelopes independently of the field codecs.
    let mut value = json!({"padding":"", "lastCommit":h});
    if table == "root_preparations" {
        let receipt = &mut value["receipt"];
        *receipt = json!({"padding":"", "commit":h});
        receipt["padding"] = json!("r".repeat(4096 - canonical(receipt).unwrap().len()));
        assert_eq!(canonical(receipt).unwrap().len(), 4096);
    }
    // The general row limit includes the key, even for the largest family.
    let n = limit.min(2 * 1024 * 1024 - key.len()) - canonical(&value).unwrap().len();
    value["padding"] = json!("x".repeat(n));
    let bytes = canonical(&value).unwrap();
    assert_eq!(bytes.len(), limit.min(2 * 1024 * 1024 - key.len()));
    db.execute(
        &format!("INSERT INTO {table} VALUES(?1,?2,?3,11)"),
        (&key, &bytes, &link),
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    let cost = 2 * table.len()
        + "keyBLOBvalueBLOBlast_commitBLOBsequenceINTEGER".len()
        + key.len()
        + bytes.len()
        + link.len()
        + 2;
    assert_cost(7 + 3, cost, |b| read_owner(&tx, &h, table, &mut vec![], b));
    let reject = |value: &Value| {
        tx.execute(
            &format!("UPDATE {table} SET value=?1"),
            [canonical(value).unwrap()],
        )
        .unwrap();
        assert!(read_owner(&tx, &h, table, &mut vec![], &mut Budget::new()).is_none());
    };
    value["padding"] = json!("x".repeat(n + 1));
    reject(&value);
    if table == "root_preparations" {
        value["padding"] = json!("");
        let old = value["receipt"]["padding"].as_str().unwrap();
        value["receipt"]["padding"] = json!(format!("{old}r"));
        assert_eq!(canonical(&value["receipt"]).unwrap().len(), 4097);
        reject(&value);
    }
}

#[test]
fn the_last_probe_and_the_second_copy_of_a_report_key_must_fit() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    crate::taskmaster::hierarchy_storage::mechanics::schema::create_catalog(&db).unwrap();
    let link = serde_json::json!({
        "storageEpoch":"1".repeat(64), "changeDigest":"2".repeat(64), "commitSequence":"12"
    });
    let bytes = canonical(&serde_json::json!({"lastCommit":link})).unwrap();
    let commit = canonical(&link).unwrap();
    db.execute(
        "INSERT INTO objects VALUES (x'61', ?1, ?2, 12), (x'62', zeroblob(32768), ?2, 12)",
        (&bytes, &commit),
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    // Table lookup, four columns with a page and EOF, two keys with one
    // value lookup, a page and EOF. The unrelated value stays unread.
    let observations = 1 + 6 + 5;
    let cost = 2 * "objects".len()
        + "keyBLOBvalueBLOBlast_commitBLOBsequenceINTEGER".len()
        + b"aba".len()
        + bytes.len()
        + commit.len()
        + "12".len();
    assert_cost(observations, cost, |budget| {
        let rows = HashMap::from([
            (b"a".as_slice(), Some(bytes.as_slice())),
            (b"b".as_slice(), None),
        ]);
        family(&tx, "objects", rows, budget)
    });
}

#[test]
fn proof_bytes_and_the_future_probe_share_the_last_available_budget() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    crate::taskmaster::hierarchy_storage::mechanics::schema::create_catalog(&db).unwrap();
    // This test isolates the storage comparison. The fixture digest is
    // SHA-256 of the format-7 change domain, LF and the literal bytes.
    let bytes = br#"{"commitSequence":"11"}"#;
    let digest = "e372a4a82e0773279df625bf00148c726cf9669d90edb7253377c36e7bac1652";
    db.execute(
        "INSERT INTO commit_proof VALUES (11, ?1, ?2)",
        (bytes.as_slice(), digest),
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    let proofs = BTreeMap::from([(11, bytes.to_vec()), (12, vec![])]);
    // One table, its three columns plus page and EOF, one empty range
    // after H, then one lookup. Both reads bind the same sequence key.
    let cost = 2 * "commit_proof".len()
        + "sequenceINTEGERbodyBLOBchange_digestTEXT".len()
        + 2 * "11".len()
        + bytes.len()
        + digest.len();
    assert_cost(1 + 5 + 1 + 1, cost, |budget| {
        direct_proofs(&tx, 11, &proofs, budget)
    });
}

#[cfg(test)]
fn assert_cost(observations: usize, cost: usize, read: impl Fn(&mut Budget) -> Option<()>) {
    let mut exact = Budget::new();
    for _ in 0..4096 - observations {
        exact.observe().unwrap();
    }
    exact.charge(16 * 1024 * 1024 - cost).unwrap();
    let mut short = exact;
    short.observe().unwrap();
    assert!(read(&mut short).is_none());
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(read(&mut short).is_none());
    assert!(read(&mut exact).is_some());
    assert!(exact.observe().is_none());
    assert!(exact.charge(1).is_none());
}
