//! Verify the stored delta only after the predecessor and the complete
//! local change list have been checked independently. Both transactions
//! belong to the caller. This reader cannot select a store or decide recovery.
use super::{
    controls, decode, header, owners, proof_digest, proof_shape, read_linked_pair, scan,
    scan_linked, sequence, BTreeMap, Budget, ControlInputs, HashMap, RegistryProof, Row,
    Transaction, Value, REGISTRATION,
};
use crate::taskmaster::hierarchy_storage::connection::research::{
    prepared::replace, proof::insertion,
};

const ROW_LIMIT: usize = 2 * 1024 * 1024;

pub(in super::super) fn check(
    before: &Transaction<'_>,
    after: &Transaction<'_>,
    proof: &RegistryProof<'_>,
    local: &ControlInputs<'_>,
    through: &Value,
    budget: &mut Budget,
) -> Option<()> {
    let h = &proof.before.predecessor;
    let c = &proof.after.predecessor;
    budget.observe()?;
    budget.charge(proof.manifest.len())?;
    let mut manifest = decode(proof.manifest, ROW_LIMIT).ok()?;
    let mut changes: Vec<_> = manifest["changes"]
        .as_array_mut()?
        .drain(..)
        .map(|change| (c, change))
        .collect();
    if through != c {
        proof.extend_reassessments(local, &mut changes, budget)?;
    }
    compare(before, after, h, through, local, changes, budget)
}

// Compare the original projection with a separately supplied view at H.
// Even a perfect match cannot establish the writer's rollback decision.
pub(in super::super) fn unchanged(
    before: &Transaction<'_>,
    current: &Transaction<'_>,
    h: &Value,
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<()> {
    compare(before, current, h, h, local, Vec::new(), budget)
}

fn compare(
    before: &Transaction<'_>,
    after: &Transaction<'_>,
    h: &Value,
    through: &Value,
    local: &ControlInputs<'_>,
    mut changes: Vec<(&Value, Value)>,
    budget: &mut Budget,
) -> Option<()> {
    if std::ptr::eq(before, after) || before.is_autocommit() || after.is_autocommit() {
        return None;
    }
    header(after, through, &local.preparation.workspace_id, budget)?;
    owners::check_catalog(after, budget)?;
    proofs(
        before,
        after,
        sequence(h)?,
        sequence(through)?,
        local.evidence.manifests,
        budget,
    )?;
    for table in owners::active() {
        // Read one family at a time. Both full scans check the primary key
        // shape, canonical blobs, outer link, sequence and end probe.
        let mut originals = HashMap::new();
        let field = owners::link_field(table);
        scan_linked(before, table, ROW_LIMIT, budget, |row, b| {
            let (key, value) = read_linked_pair(row, ROW_LIMIT, h, field, b)?;
            originals.insert(key, value).is_none().then_some(())
        })?;
        let control = controls::FAMILIES.iter().find(|(name, _)| *name == table);
        let limit = control.map_or(ROW_LIMIT, |(_, limit)| *limit);
        scan_linked(after, table, limit, budget, |row, b| {
            let (key, value) = match control {
                Some((_, limit)) => controls::read(row, *limit, through, b)?,
                None => read_linked_pair(row, ROW_LIMIT, through, field, b)?,
            };
            let old = originals.remove(&key);
            if old.as_ref() == Some(&value) {
                return Some(());
            }
            if table == REGISTRATION {
                return None;
            }
            // Mutable rows may have advanced. Immutable rows keep their
            // own original link, which the row digest does not cover.
            let i = changes
                .iter()
                .position(|(_, change)| change["table"] == table && change["key"] == key)?;
            let (origin, expected) = changes.swap_remove(i);
            if value["lastCommit"] != *origin {
                return None;
            }
            let actual = effect(table, &key, old, value, b)?;
            (expected == actual).then_some(())
        })?;
        if !originals.is_empty() {
            return None;
        }
    }
    changes.is_empty().then_some(())
}

// The required proofs at H were already checked by direct lookup. Compare
// the stored prefix in order, including opaque rows between those lookups.
// No replay of unrelated commands and no materialized archive.
fn proofs(
    before: &Transaction<'_>,
    after: &Transaction<'_>,
    h: u64,
    through: u64,
    manifests: &BTreeMap<u64, Vec<u8>>,
    budget: &mut Budget,
) -> Option<()> {
    proof_shape(after, budget)?;
    const READ: &str = "SELECT sequence,
        CASE WHEN typeof(body)='blob' AND length(body) BETWEEN 1 AND ?1 THEN body END,
        CASE WHEN typeof(change_digest)='text' AND length(CAST(change_digest AS BLOB))=64
             THEN change_digest END
        FROM main.commit_proof NOT INDEXED ORDER BY sequence";
    let mut old = before.prepare(READ).ok()?;
    let mut new = after.prepare(READ).ok()?;
    let limit = i64::try_from(ROW_LIMIT).ok()?;
    let mut rows = new.query([limit]).ok()?;
    // The initializer guarantees a nonempty page in each snapshot.
    budget.observe()?;
    scan(old.query([limit]).ok()?, budget, |row, b| {
        let original = proof_row(row, b)?;
        b.observe()?;
        let retained = proof_row(rows.next().ok()??, b)?;
        (original.0 <= h && original == retained).then_some(())
    })?;
    // Only the report and its consecutive reassessments can add rows.
    for seq in h.checked_add(1)?..=through {
        budget.observe()?;
        let (at, body) = proof_row(rows.next().ok()??, budget)?;
        if at != seq || body != manifests.get(&seq)? {
            return None;
        }
    }
    budget.observe()?;
    rows.next().ok()?.is_none().then_some(())
}

fn proof_row<'a>(row: &'a Row<'_>, budget: &mut Budget) -> Option<(u64, &'a [u8])> {
    let seq = u64::try_from(row.get::<_, i64>(0).ok()?).ok()?;
    let body = row.get_ref(1).ok()?.as_blob().ok()?;
    let digest = row.get_ref(2).ok()?.as_str().ok()?;
    budget.json(&seq)?;
    budget.charge(body.len())?;
    budget.charge(digest.len())?;
    (seq != 0 && proof_digest(body) == digest).then_some((seq, body))
}

fn effect(
    table: &str,
    key: &Value,
    old: Option<Value>,
    mut value: Value,
    budget: &mut Budget,
) -> Option<Value> {
    value.as_object_mut()?.remove("lastCommit")?;
    budget.json(key)?;
    budget.json(&value)?;
    match old {
        None => insertion(table, key, value),
        Some(mut prior) => {
            prior.as_object_mut()?.remove("lastCommit")?;
            budget.json(key)?;
            budget.json(&prior)?;
            replace(table, key, prior, value)
        }
    }
}
