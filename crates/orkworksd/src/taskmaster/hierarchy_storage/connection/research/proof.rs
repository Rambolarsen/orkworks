//! Direct format-7 proof for immutable preparation inserts and fresh
//! balances, initial summary, prepared controls and retained quota deltas.
use super::accounting::Charge;
use super::{commit, domain, exact, ResearchPreparation};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode, digest};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) const ROW_DOMAIN: &str = "orkworks.hierarchy-storage-row.v7";
pub(super) const CHANGE_DOMAIN: &str = "orkworks.hierarchy-storage-change.v7";

pub(super) const ASSIGNMENT_RESOURCES: [&str; 5] = [
    "assignment-record-bytes",
    "evaluation-artifact-bytes",
    "evaluation-artifact-read-bytes",
    "reporting-receipt-bytes",
    "result-payload-bytes",
];

impl ResearchPreparation {
    pub(super) fn matches_proof(&self) -> bool {
        let Ok(manifest) = decode(&self.manifest, 2 * 1024 * 1024) else {
            return false;
        };
        self.matches_attachment_manifest(&manifest)
    }

    pub(super) fn matches_attachment_manifest(&self, manifest: &Value) -> bool {
        let predecessor = &self.authorization["body"]["intent"]["expectedCommit"];
        exact(manifest, "schemaVersion workspaceId storageEpoch commitSequence predecessor commandKind claim changes").is_ok()
            && manifest["schemaVersion"] == 7
            && manifest["workspaceId"] == self.workspace_id
            && manifest["storageEpoch"] == self.commit["storageEpoch"]
            && manifest["commitSequence"] == self.commit["commitSequence"]
            && manifest["commandKind"] == "research-source-attach"
            && manifest["claim"].is_null()
            && manifest["predecessor"] == *predecessor
            && commit(predecessor).is_ok()
            && predecessor["storageEpoch"] == self.commit["storageEpoch"]
            && predecessor["commitSequence"].as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .and_then(|n| n.checked_add(1))
                .is_some_and(|n| self.commit["commitSequence"] == n.to_string())
            && domain(CHANGE_DOMAIN, manifest).is_ok_and(|hash| self.commit["changeDigest"] == hash)
            && manifest["changes"].as_array().is_some_and(|changes| self.matches_changes(changes).is_some())
    }

    fn matches_changes(&self, changes: &[Value]) -> Option<()> {
        if changes.len() > 4096 {
            return None;
        }
        let derived = self.expected_changes()?;
        // Reconstruct the expected order. Never sort or deduplicate the proof.
        let mut expected = BTreeMap::new();
        for change in &derived {
            let key = change_key(change)?;
            if expected.insert(key, change).is_some() {
                return None;
            }
        }
        expected.into_values().eq(changes).then_some(())
    }

    pub(super) fn expected_changes(&self) -> Option<Vec<Value>> {
        let mut source = Charge::default();
        let mut control = Charge::default();
        let mut changes = self.inserts(&mut source)?;
        changes.extend(self.prepared_changes(&mut control)?);
        self.append_accounting(&mut changes, source, control)?;
        Some(changes)
    }

    fn inserts(&self, source: &mut Charge) -> Option<Vec<Value>> {
        // Only the named outer links and linkage.preparationCommit are
        // excluded. matches() checks all those links against the original C.
        let mut lineage = self.lineage.clone();
        lineage["linkage"]
            .as_object_mut()?
            .remove("preparationCommit")?;
        let mut authorization = self.authorization.clone();
        authorization.as_object_mut()?.remove("lastCommit")?;
        let object = &self.authorization["body"]["intent"]["producerSource"];
        // Already retained at H. Count them on both sides to enforce a
        // minimum starting balance without charging them again.
        for (key, body) in [
            (&self.reservation_key, &self.reservation),
            (&self.allocation_key, &self.allocation),
        ] {
            let value = json!({"schemaVersion":1,"body":body});
            source.record(key, Some(&value), &value)?;
        }
        let mut inserts = Vec::new();
        for (table, key, body) in [
            ("ordinary_child_lineage", &self.frozen, lineage),
            (
                "research_attachments",
                &self.frozen["childSessionId"],
                json!({"schemaVersion":1,"body":self.attachment}),
            ),
            (
                "research_objects",
                &object["key"],
                json!({"body":self.source,"digest":object["digest"]}),
            ),
            (
                "research_preparation_authorizations",
                &self.frozen,
                authorization,
            ),
        ] {
            source.record(key, None, &body)?;
            inserts.push(insertion(table, key, body)?);
        }
        // Rebuild the original inserts, never today's mutable counters.
        for resource in ASSIGNMENT_RESOURCES {
            let key = json!({"owner":{"kind":"assignment","assignmentIdentity":self.frozen},"resource":resource});
            inserts.push(insertion(
                "quota_usage",
                &key,
                json!({"used":"0","reserved":"0"}),
            )?);
        }
        Some(inserts)
    }
}

pub(super) fn insertion(table: &str, key: &Value, body: Value) -> Option<Value> {
    let hash = domain(ROW_DOMAIN, &json!({"table":table,"key":key,"body":body})).ok()?;
    Some(json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":hash}))
}

pub(super) fn change_key(change: &Value) -> Option<(&str, Vec<u8>)> {
    exact(change, "table key beforeDigest afterDigest").ok()?;
    let table = change["table"].as_str()?;
    let before = &change["beforeDigest"];
    let after = &change["afterDigest"];
    if before == after
        || (!before.is_null() && digest(before).is_err())
        || (!after.is_null() && digest(after).is_err())
    {
        return None;
    }
    Some((table, canonical(&change["key"]).ok()?))
}
