//! Verify the stored delta only after the predecessor and the complete
//! local change list have been checked independently. Both transactions
//! belong to the caller. This reader cannot select a store or decide recovery.
use super::{
    controls, decode, direct_proofs, header, owners, read_pair, scan_linked, sequence, Budget,
    ControlInputs, HashMap, RegistryProof, Transaction, Value,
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
    budget: &mut Budget,
) -> Option<()> {
    if after.is_autocommit() {
        return None;
    }
    let h = &proof.before.predecessor;
    let c = &proof.after.predecessor;
    header(after, c, &local.preparation.workspace_id, budget)?;
    owners::check_catalog(after, budget)?;
    direct_proofs(after, sequence(c)?, local.evidence.manifests, budget)?;

    budget.observe()?;
    budget.charge(proof.manifest.len())?;
    let mut manifest = decode(proof.manifest, ROW_LIMIT).ok()?;
    let changes = manifest["changes"].as_array_mut()?;
    for table in owners::active() {
        // Read one family at a time. Both full scans check the primary key
        // shape, canonical blobs, outer link, sequence and end probe.
        let mut originals = HashMap::new();
        scan_linked(before, table, ROW_LIMIT, budget, |row, b| {
            let (key, value) = read_pair(row, ROW_LIMIT, h, b)?;
            originals.insert(key, value).is_none().then_some(())
        })?;
        let control = controls::FAMILIES.iter().find(|(name, _)| *name == table);
        let limit = control.map_or(ROW_LIMIT, |(_, limit)| *limit);
        scan_linked(after, table, limit, budget, |row, b| {
            let (key, value) = match control {
                Some((_, limit)) => controls::read(row, *limit, c, b)?,
                None => read_pair(row, ROW_LIMIT, c, b)?,
            };
            let old = originals.remove(&key);
            if old.as_ref() == Some(&value) {
                return Some(());
            }
            // Exactly the local inserts and replacements can change.
            // Only their outer lastCommit is excluded from the row digest.
            if value["lastCommit"] != *c {
                return None;
            }
            let i = changes
                .iter()
                .position(|change| change["table"] == table && change["key"] == key)?;
            let actual = effect(table, &key, old, value, b)?;
            (changes.swap_remove(i) == actual).then_some(())
        })?;
        if !originals.is_empty() {
            return None;
        }
    }
    changes.is_empty().then_some(())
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
