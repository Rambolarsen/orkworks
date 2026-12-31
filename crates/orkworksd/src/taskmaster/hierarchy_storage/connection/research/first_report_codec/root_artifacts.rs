//! Validate the bootstrap with its retained byte occurrences. References
//! sharing content still have separate keys and charges. The bootstrap
//! validator takes one byte slice per distinct digest.
use super::{exact, Budget, HashMap, Row, Value};
use crate::taskmaster::root_bootstrap::{
    validate_unverified_root_bootstrap_v2,
    wire::{canonical, digest, hash, id, list},
    RetainedArtifact, RootBootstrapContext,
};
use base64::{engine::general_purpose::STANDARD, Engine};

pub(super) struct Artifacts<'a>(HashMap<&'a Value, HashMap<&'a str, &'a Value>>);

impl<'a> Artifacts<'a> {
    pub(super) fn collect(rows: impl Iterator<Item = &'a Row>) -> Option<Self> {
        let mut inventory = Self(HashMap::new());
        for row in rows.filter(|r| r.table == "preparation_artifacts") {
            exact(&row.key, "workspaceId runId referenceId").ok()?;
            let key = id(&row.key["referenceId"]).ok()?;
            let refs = inventory.0.entry(&row.run).or_default();
            if refs.insert(key, &row.committed).is_some() || refs.len() > 16 {
                return None;
            }
        }
        Some(inventory)
    }

    pub(super) fn check(
        &mut self,
        source: &Row,
        earlier: &mut Self,
        admitted_before: bool,
        budget: &mut Budget,
    ) -> Option<()> {
        let mut records = self.0.remove(&source.key)?;
        // An intervening admission may consume a pending draft that already
        // owned these same bytes. Never allow a retained copy to drift.
        if let Some(prior) = earlier.0.remove(&source.key) {
            if prior != records {
                return None;
            }
        } else if admitted_before {
            return None;
        }

        let bootstrap = &source.committed["bootstrap"];
        let run = &source.committed["runDefinition"];
        let mut unique = HashMap::new();
        let mut total = 0usize;
        for reference in list(&bootstrap["capabilityEvidence"]["references"], 16, 1).ok()? {
            let record = records.remove(id(&reference["id"]).ok()?)?;
            exact(
                record,
                "schemaVersion contentBase64 sizeBytes contentDigest",
            )
            .ok()?;
            let content = digest(&reference["contentDigest"]).ok()?;
            let encoded = record["contentBase64"].as_str()?;
            // The existing private bootstrap validator accepts at most
            // 64 KiB of UTF-8 per artifact. This path has no wider codec.
            if encoded.len() > 65536usize.div_ceil(3) * 4 {
                return None;
            }
            let bytes = STANDARD.decode(encoded).ok()?;
            budget.charge(bytes.len())?;
            total = total.checked_add(bytes.len())?;
            if record["schemaVersion"] != 1
                || total > 1_048_576
                || bytes.is_empty()
                || bytes.len() > 65536
                || record["sizeBytes"] != bytes.len().to_string()
                || record["contentDigest"] != content
                || hash(&bytes) != content
                || STANDARD.encode(&bytes) != encoded
            {
                return None;
            }
            if let Some(previous) = unique.get(content) {
                if previous != &bytes {
                    return None;
                }
            } else {
                unique.insert(content, bytes);
            }
        }
        if !records.is_empty() {
            return None;
        }
        let retained: Vec<_> = unique
            .iter()
            .map(|(&content_digest, bytes)| RetainedArtifact {
                content_digest,
                bytes,
            })
            .collect();
        budget.json(bootstrap)?;
        budget.json(run)?;
        let context = RootBootstrapContext {
            run_bytes: &canonical(run).ok()?,
            goal: run["goal"].as_str()?,
            retained_artifacts: &retained,
        };
        validate_unverified_root_bootstrap_v2(&canonical(bootstrap).ok()?, &context).ok()?;
        Some(())
    }
}
