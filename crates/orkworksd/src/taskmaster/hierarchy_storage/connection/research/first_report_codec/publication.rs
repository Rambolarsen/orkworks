//! Verify registry, selection, charges and evidence custody for one report.
//! Compare the report ranges with the borrowed original snapshot. The owner
//! still owes full catalog coverage, live authority and other owners' effects.
use super::super::{
    discovery::Budget,
    report_consumers::proofs::{stream::report_identity, Evidence},
    VerifiedAssignment,
};
use super::{
    decode,
    registry::{ControlInputs, RegistryProof},
    Binding, StoredReport, Value,
};
use crate::taskmaster::root_bootstrap::wire::list;
use std::collections::{BTreeMap, HashSet};

#[path = "custody.rs"]
pub(in super::super) mod custody;

#[path = "physical.rs"]
mod physical;

pub(in super::super) struct Publication<'a> {
    pub(in super::super) custody: &'a custody::Custody,
    pub(in super::super) registry: RegistryProof<'a>,
    pub(in super::super) stored: StoredReport<'a>,
    pub(in super::super) profile: &'a Value,
    pub(in super::super) task_version: u32,
}

impl Publication<'_> {
    // For a new proposal the ordinary owner supplies this pair together.
    // Equality at H proves neither a live waiter nor a durable acceptance.
    pub(in super::super) fn verify_submission(
        &self,
        before: &rusqlite::Transaction<'_>,
        local: &ControlInputs<'_>,
        (assignment, generation): (&VerifiedAssignment, &str),
        submitted: &[u8],
        budget: &mut Budget,
    ) -> Option<Binding> {
        if generation.len() != 64 {
            return None;
        }
        budget.observe()?;
        budget.charge(generation.len())?;
        budget.json(&assignment.member)?;
        let binding = self.verify_request(before, local, submitted, budget)?;
        // A retained chain may extend beyond C. Its tail cannot be an
        // input to the original submission, even with identical bytes.
        if local.evidence.view.predecessor != self.registry.after.predecessor
            || local.selection.before.child["launchGeneration"].as_str()? != generation
            || !local.preparation.matches_startup(assignment)
        {
            return None;
        }
        Some(binding)
    }

    // Require the original pair. Neither a later current view nor a
    // successful comparison establishes the writer's durable disposition.
    pub(in super::super) fn verify_stored(
        &self,
        before: &rusqlite::Transaction<'_>,
        after: &rusqlite::Transaction<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.verify(before, local, budget)?;
        physical::stored::check(
            before,
            after,
            &self.registry,
            local,
            &self.registry.after.predecessor,
            budget,
        )?;
        Some(binding)
    }

    // Compare the submitted bytes and the retained result at the caller's
    // current header. This never treats that header as the report's origin.
    pub(in super::super) fn verify_retained(
        &self,
        before: &rusqlite::Transaction<'_>,
        current: &rusqlite::Transaction<'_>,
        local: &ControlInputs<'_>,
        submitted: &[u8],
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.verify_request(before, local, submitted, budget)?;
        physical::stored::check(
            before,
            current,
            &self.registry,
            local,
            &local.evidence.view.predecessor,
            budget,
        )?;
        Some(binding)
    }

    fn verify_request(
        &self,
        before: &rusqlite::Transaction<'_>,
        local: &ControlInputs<'_>,
        submitted: &[u8],
        budget: &mut Budget,
    ) -> Option<Binding> {
        if submitted.is_empty() || submitted.len() > 32768 {
            return None;
        }
        budget.observe()?;
        budget.charge(submitted.len())?;
        let binding = self.verify(before, local, budget)?;
        (binding.request == submitted).then_some(binding)
    }

    pub(in super::super) fn verify(
        &self,
        snapshot: &rusqlite::Transaction<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let captured = physical::capture(snapshot, &self.registry, local, budget)?;
        // The charge check derives the selection from this report binding
        // and checks its predecessor, publication manifest and quota origins.
        let binding = self.registry.verify_charges(
            &self.stored,
            self.profile,
            self.task_version,
            local,
            &captured.custody,
            budget,
        )?;
        check_scope(
            &decode(self.stored.descriptor, 32768).ok()?,
            local.selection.before.scope,
        )?;
        self.check_keys(&local.preparation.frozen["runId"], &local.evidence)?;
        self.custody
            .check(&self.registry, local, &captured.custody, budget)?;
        physical::check(snapshot, &self.registry, local, captured, budget)?;
        Some(binding)
    }

    // Reuse the charged, validated pages at H. The retained scan covers
    // the whole workspace, while the owner ranges cover the producer run.
    pub(in super::super) fn check_keys(&self, run: &Value, evidence: &Evidence<'_>) -> Option<()> {
        let mut keys = HashSet::new();
        for (&table, range) in evidence.prior {
            for key in range.owners.iter().flat_map(|page| &page.entries) {
                keys.insert((table, key));
            }
        }
        let rows = self
            .registry
            .retained
            .rows
            .iter()
            .flat_map(|page| &page.entries);
        let compact: HashSet<_> = rows
            .clone()
            .filter(|r| r.table == "report_heads")
            .map(|r| &r.key)
            .collect();
        for row in rows {
            match row.table {
                "heads" if row.key["kind"] == "research-report" => {
                    // Check the closed stream key before comparing, even in
                    // another run outside this producer's owner lookup.
                    if compact.contains(report_identity("heads", &row.key)?) {
                        return None;
                    }
                }
                "objects" if row.key["kind"] == "research-report" => (),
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
