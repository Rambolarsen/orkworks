//! Verify registry, selection, charges and evidence custody for one report.
//! Compare the report ranges with the borrowed original snapshot. The owner
//! still owes full catalog coverage, live authority and other owners' effects.
use super::super::{
    discovery::Budget,
    report_consumers::proofs::{stream::report_identity, Evidence},
};
use super::{
    canonical, decode,
    registry::{ControlInputs, RegistryProof},
    Binding, StoredReport, Value,
};
use crate::session_application::research_bridge::start::ReportSource;
use crate::taskmaster::root_bootstrap::wire::list;
use rusqlite::{Transaction, TransactionState, DEFAULT_NAME};
use std::collections::{BTreeMap, HashSet};

#[path = "custody.rs"]
pub(in super::super) mod custody;

#[path = "physical.rs"]
mod physical;

#[path = "settlement.rs"]
pub(in super::super) mod settlement;

// A deferred transaction enters Read only after its first real lookup.
// Check both views after the comparison. A writer can see even a complete
// successor before its commit, or unchanged rows before its first edit.
fn read_view(at: &Transaction<'_>, budget: &mut Budget) -> Option<()> {
    if at.is_autocommit()
        || at.is_busy()
        || at.transaction_state(DEFAULT_NAME).ok()? != TransactionState::Read
    {
        return None;
    }
    isolated(at, budget)
}

fn isolated(at: &Transaction<'_>, budget: &mut Budget) -> Option<()> {
    budget.observe()?;
    let dirty: i64 = at
        .query_row("PRAGMA read_uncommitted", [], |row| row.get(0))
        .ok()?;
    budget.json(&dirty)?;
    (dirty == 0).then_some(())
}

// The ordinary owner supplies these together. The session is the
// canonical ResearchSessionStateV1 body, without a hierarchy commit link.
pub(in super::super) struct Submission<'a> {
    pub(in super::super) source: ReportSource<'a>,
    pub(in super::super) request: &'a [u8],
}

// Keep the candidate private until a separate comparison succeeds. Borrow
// the verified inputs, never the waiter, the session or an open transaction.
pub(in super::super) struct CheckedSubmission<'a> {
    before: &'a Value,
    member: &'a Value,
    proofs: &'a BTreeMap<u64, Vec<u8>>,
    binding: Binding,
}

pub(in super::super) struct Publication<'a> {
    pub(in super::super) custody: &'a custody::Custody,
    pub(in super::super) registry: RegistryProof<'a>,
    pub(in super::super) stored: StoredReport<'a>,
    pub(in super::super) profile: &'a Value,
    pub(in super::super) task_version: u32,
}

impl<'a> Publication<'a> {
    // Expose the proposal alone for fixture and budget checks.
    #[cfg(test)]
    pub(in super::super) fn verify_submission(
        &self,
        before: &Transaction<'_>,
        local: &ControlInputs<'a>,
        submission: Submission<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        Some(
            self.capture_submission(before, local, submission, budget)?
                .binding,
        )
    }

    // Equality at H proves neither a live waiter nor a durable acceptance.
    pub(in super::super) fn capture_submission(
        &self,
        before: &Transaction<'_>,
        local: &ControlInputs<'a>,
        submission: Submission<'_>,
        budget: &mut Budget,
    ) -> Option<CheckedSubmission<'a>> {
        let Submission { source, request } = submission;
        let (assignment, generation, session) = source.into_parts();
        if generation.len() != 64 || session.is_empty() || session.len() > 16 * 1024 {
            return None;
        }
        budget.observe()?;
        budget.charge(generation.len())?;
        budget.json(&assignment.member)?;
        budget.observe()?;
        budget.charge(session.len())?;
        let binding = self.verify_request(before, local, request, budget)?;
        // A retained chain may extend beyond C. Its tail cannot be an
        // input to the original submission, even with identical bytes.
        if local.evidence.view.predecessor != self.registry.after.predecessor
            || local.selection.before.child["launchGeneration"].as_str()? != generation
            || !local.preparation.matches_startup(assignment)
        {
            return None;
        }
        // The physical check paired each unique retained key with its row
        // at H. Compare the complete ordinary body, including producerRevision
        // and the runtime attachment, independently of both task versions.
        let started = self
            .registry
            .retained
            .rows
            .iter()
            .flat_map(|page| &page.entries)
            .find(|row| {
                row.table == "research_session_states"
                    && row.key == local.preparation.reservation_key
            })?;
        if canonical(started.committed.get("body")?).ok()? != session {
            return None;
        }
        Some(CheckedSubmission {
            before: &self.registry.before.predecessor,
            member: &local.preparation.member,
            proofs: local.evidence.manifests,
            binding,
        })
    }

    // Check the same submission against both snapshots. A historical
    // projection alone cannot tie the stored changes to the reporter.
    pub(in super::super) fn verify_stored_submission(
        &self,
        before: &Transaction<'_>,
        after: &Transaction<'_>,
        local: &ControlInputs<'_>,
        submission: Submission<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let original = self.capture_submission(before, local, submission, budget)?;
        self.check_successor(before, after, local, budget)?;
        read_view(before, budget)?;
        read_view(after, budget)?;
        Some(original.binding)
    }

    // Fixtures also compare staged effects before deciding how to end
    // the transaction. This comparison carries no settlement evidence.
    #[cfg(test)]
    pub(in super::super) fn verify_stored(
        &self,
        before: &Transaction<'_>,
        after: &Transaction<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.verify(before, local, budget)?;
        self.check_successor(before, after, local, budget)?;
        Some(binding)
    }

    fn check_successor(
        &self,
        before: &Transaction<'_>,
        after: &Transaction<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<()> {
        physical::stored::check(
            before,
            after,
            &self.registry,
            local,
            &self.registry.after.predecessor,
            budget,
        )
    }

    // Isolated history tests can compare request bytes alone. They cannot
    // identify the original ordinary attempt.
    #[cfg(test)]
    pub(in super::super) fn verify_retained(
        &self,
        before: &Transaction<'_>,
        current: &Transaction<'_>,
        local: &ControlInputs<'_>,
        submitted: &[u8],
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.verify_request(before, local, submitted, budget)?;
        self.check_current(before, current, local, budget)?;
        Some(binding)
    }

    // Recheck the original proposal at H before comparing the current
    // snapshot. Neither path authorizes a live retry or establishes durability.
    pub(in super::super) fn verify_retained_submission(
        &self,
        before: &Transaction<'_>,
        current: &Transaction<'_>,
        local: &ControlInputs<'_>,
        original: &CheckedSubmission<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.match_original(before, local, original, budget)?;
        self.check_current(before, current, local, budget)?;
        read_view(before, budget)?;
        read_view(current, budget)?;
        Some(binding)
    }

    fn check_current(
        &self,
        before: &Transaction<'_>,
        current: &Transaction<'_>,
        local: &ControlInputs<'_>,
        budget: &mut Budget,
    ) -> Option<()> {
        physical::stored::check(
            before,
            current,
            &self.registry,
            local,
            &local.evidence.view.predecessor,
            budget,
        )
    }

    // Require an explicit prior-state check. A failed receipt lookup can
    // never choose this path. A match says nothing about writer disposition.
    pub(in super::super) fn verify_unchanged_submission(
        &self,
        before: &Transaction<'_>,
        current: &Transaction<'_>,
        local: &ControlInputs<'_>,
        original: &CheckedSubmission<'_>,
        budget: &mut Budget,
    ) -> Option<()> {
        if local.evidence.view.predecessor != self.registry.after.predecessor {
            return None;
        }
        self.match_original(before, local, original, budget)?;
        physical::stored::unchanged(before, current, original.before, local, budget)?;
        read_view(before, budget)?;
        read_view(current, budget)
    }

    fn match_original(
        &self,
        before: &Transaction<'_>,
        local: &ControlInputs<'_>,
        original: &CheckedSubmission<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let binding = self.verify_request(before, local, &original.binding.request, budget)?;
        budget.observe()?;
        budget.json(original.member)?;
        budget.json(original.before)?;
        budget.json(&original.binding.origin)?;
        budget.json(&original.binding.source)?;
        budget.charge(original.binding.response.len())?;
        if original.before != &self.registry.before.predecessor
            || original.member != &local.preparation.member
            || original.binding != binding
        {
            return None;
        }
        // A gap in the required proof set breaks transitive linkage. Even
        // matching H and C cannot stand in for the earlier direct proofs.
        let mut current = local.evidence.manifests.iter();
        for (seq, body) in original.proofs {
            budget.observe()?;
            budget.json(seq)?;
            budget.charge(body.len())?;
            if current.next()? != (seq, body) {
                return None;
            }
        }
        Some(binding)
    }

    fn verify_request(
        &self,
        before: &Transaction<'_>,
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
        snapshot: &Transaction<'_>,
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
