//! Compare two projections of one first report. The reader still owes
//! physical coverage, the original live task version and all other owners.
use super::super::{
    discovery::Budget,
    ledger::sequence,
    report_consumers::{proofs::Evidence, Consumers, Selection},
    ResearchPreparation,
};
use super::{decode, registry::RegistryProof, Binding, StoredReport, Value};
use crate::taskmaster::root_bootstrap::wire::list;
use std::collections::{BTreeMap, HashSet};

#[path = "custody.rs"]
pub(in super::super) mod custody;

pub(in super::super) struct Publication<'a> {
    pub(in super::super) custody: &'a custody::Custody,
    pub(in super::super) registry: RegistryProof<'a>,
    pub(in super::super) stored: StoredReport<'a>,
    pub(in super::super) profile: &'a Value,
    pub(in super::super) task_version: u32,
}

impl Publication<'_> {
    pub(in super::super) fn verify(
        &self,
        preparation: &ResearchPreparation,
        consumers: &Consumers,
        selection: &Selection<'_>,
        evidence: &Evidence<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        // The descriptor and its independent source profile are additional
        // projections, even when the object also contains the same bytes.
        budget.observe()?;
        budget.charge(self.stored.descriptor.len())?;
        budget.observe()?;
        budget.json(self.profile)?;
        let binding =
            self.registry
                .verify(&self.stored, self.profile, self.task_version, budget)?;
        let origin = &self.registry.after.predecessor;
        if self.registry.before.predecessor != *selection.before.header
            || *origin != selection.input["value"]["lastCommit"]
            || self.registry.manifest != evidence.manifests.get(&sequence(origin)?)?.as_slice()
        {
            return None;
        }
        evidence.verify(preparation, consumers, &binding, selection, budget)?;
        check_scope(
            &decode(self.stored.descriptor, 32768).ok()?,
            selection.before.scope,
        )?;
        self.check_keys(&preparation.frozen["runId"], evidence)?;
        self.custody
            .check(&self.registry, &preparation.workspace_id, budget)?;
        Some(binding)
    }

    // Reuse the charged, validated pages at H. The retained scan covers
    // the whole workspace, while the owner ranges cover the producer run.
    fn check_keys(&self, run: &Value, evidence: &Evidence<'_>) -> Option<()> {
        let mut keys = HashSet::new();
        for (&table, range) in evidence.prior {
            for key in range.owners.iter().flat_map(|page| &page.entries) {
                keys.insert((table, key));
            }
        }
        for row in self
            .registry
            .retained
            .rows
            .iter()
            .flat_map(|page| &page.entries)
        {
            match row.table {
                "objects" | "heads" if row.key["kind"] == "research-report" => (),
                "report_heads" | "report_receipts" => (),
                _ => continue,
            }
            if row.run["runId"] == *run && !keys.remove(&(row.table, &row.key)) {
                return None;
            }
        }
        keys.is_empty().then_some(())
    }
}

// The descriptor already proves sorted IDs, reference bytes against the
// capture profile, and closed citations. Join those to the sealed scope.
pub(in super::super) fn check_scope(report: &Value, scope: &Value) -> Option<()> {
    let questions = list(&scope["questions"], 32, 1).ok()?;
    if !report["questionIds"]
        .as_array()?
        .iter()
        .eq(questions.iter().map(|q| &q["questionId"]))
    {
        return None;
    }
    let captures = list(&scope["captures"], 16, 1).ok()?;
    let mut approved = BTreeMap::new();
    for excerpt in list(&scope["excerpts"], 64, 0).ok()? {
        let reference = &excerpt["reference"];
        let source = excerpt["sourceId"].as_str()?;
        if reference["kind"] != "file"
            || !captures.iter().any(|c| c["sourceId"] == source)
            || approved
                .insert(reference["id"].as_str()?, (reference, source))
                .is_some()
        {
            return None;
        }
    }
    for reference in report["evidenceReferences"].as_array()? {
        if approved.get(reference["id"].as_str()?)?.0 != reference {
            return None;
        }
    }
    for finding in report["findings"].as_array()? {
        let mut sources = HashSet::new();
        for id in finding["questionIds"].as_array()? {
            let question = questions.iter().find(|q| q["questionId"] == *id)?;
            for source in list(&question["sourceIds"], 16, 1).ok()? {
                sources.insert(source.as_str()?);
            }
        }
        for id in finding["evidenceReferenceIds"].as_array()? {
            if !sources.contains(approved.get(id.as_str()?)?.1) {
                return None;
            }
        }
    }
    Some(())
}
