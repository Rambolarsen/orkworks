//! Compare the report projections with the owner's original transaction at H.
//! Read keys in full, even for other runs. Only fetch values that the report
//! codec already checked and charged. Never open, advance or repair a store.
use super::{Budget, ControlInputs, RegistryProof};
use crate::taskmaster::root_bootstrap::wire::canonical;
use rusqlite::{Row, Rows, Transaction};
use std::collections::HashMap;

const TABLES: [&str; 4] = ["objects", "heads", "report_heads", "report_receipts"];

pub(super) fn check(
    at: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<()> {
    if at.is_autocommit() {
        return None;
    }
    header(at, proof, &local.preparation.workspace_id, budget)?;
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
    Some(())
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
                && (table == "store_header" || row.get::<_, i64>(4)? == 1))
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

fn header(
    at: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    workspace: &str,
    budget: &mut Budget,
) -> Option<()> {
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
    let h = &proof.before.predecessor;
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

// The history check has already validated the complete canonical value.
// Extract only its outer link to check both redundant storage columns.
fn report_link(bytes: &[u8]) -> Option<(Vec<u8>, i64)> {
    #[derive(serde::Deserialize)]
    struct Link {
        #[serde(rename = "lastCommit")]
        commit: serde_json::Value,
    }
    let Link { commit } = serde_json::from_slice(bytes).ok()?;
    let seq = super::super::super::ledger::sequence(&commit)?;
    Some((canonical(&commit).ok()?, i64::try_from(seq).ok()?))
}

fn family(
    at: &Transaction<'_>,
    table: &str,
    mut expected: HashMap<&[u8], Option<&[u8]>>,
    budget: &mut Budget,
) -> Option<()> {
    table_shape(
        at,
        table,
        &[
            ("key", "BLOB"),
            ("value", "BLOB"),
            ("last_commit", "BLOB"),
            ("sequence", "INTEGER"),
        ],
        budget,
    )?;
    // No predicate, OFFSET or secondary index can select a subset. The
    // WITHOUT ROWID primary key is also the exact, unique lookup below.
    let mut keys = at
        .prepare(&format!(
            "SELECT CASE WHEN typeof(key)='blob' AND length(key) <= 2097152 THEN key END
         FROM main.{table} NOT INDEXED"
        ))
        .ok()?;
    let mut lookup = at
        .prepare(&format!(
            "SELECT CASE WHEN typeof(value)='blob' AND length(value)=?2 THEN value END,
                    CASE WHEN typeof(last_commit)='blob' AND length(last_commit)=?3 THEN last_commit END,
                    CASE WHEN typeof(sequence)='integer' THEN sequence END
             FROM main.{table} NOT INDEXED WHERE key=?1"
        ))
        .ok()?;
    scan(keys.query([]).ok()?, budget, |row, b| {
        let key = row.get_ref(0).ok()?.as_blob().ok()?;
        b.charge(key.len())?;
        if let Some(bytes) = expected.remove(key)? {
            b.observe()?;
            b.charge(key.len())?;
            b.charge(bytes.len())?;
            let (link, sequence) = report_link(bytes)?;
            b.charge(link.len())?;
            b.json(&sequence)?;
            let size = i64::try_from(bytes.len()).ok()?;
            let link_size = i64::try_from(link.len()).ok()?;
            let mut found = lookup.query((key, size, link_size)).ok()?;
            let report = found.next().ok()??;
            if report.get_ref(0).ok()?.as_blob().ok()? != bytes
                || report.get_ref(1).ok()?.as_blob().ok()? != link
                || report.get::<_, i64>(2).ok()? != sequence
            {
                return None;
            }
        }
        Some(())
    })?;
    expected.is_empty().then_some(())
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
    let mut exact = Budget::new();
    for _ in 0..4096 - observations {
        exact.observe().unwrap();
    }
    exact.charge(16 * 1024 * 1024 - cost).unwrap();
    let read = |budget: &mut Budget| {
        let rows = HashMap::from([
            (b"a".as_slice(), Some(bytes.as_slice())),
            (b"b".as_slice(), None),
        ]);
        family(&tx, "objects", rows, budget)
    };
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
