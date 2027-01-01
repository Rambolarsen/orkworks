//! Verify the stored delta only after the predecessor and the complete
//! local change list have been checked independently. Both transactions
//! belong to the caller. This reader cannot select a store or decide recovery.
use super::{
    controls, decode, direct_proofs, header, owners, read_linked_pair, scan_linked, sequence,
    Budget, ControlInputs, HashMap, RegistryProof, Transaction, Value, REGISTRATION,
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
    if after.is_autocommit() {
        return None;
    }
    let h = &proof.before.predecessor;
    let c = &proof.after.predecessor;
    header(after, through, &local.preparation.workspace_id, budget)?;
    owners::check_catalog(after, budget)?;
    direct_proofs(after, sequence(through)?, local.evidence.manifests, budget)?;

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
