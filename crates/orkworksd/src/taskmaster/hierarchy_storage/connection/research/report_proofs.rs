//! Direct format-7 membership for retained inputs, runtimes, reports,
//! balances, historical runs, evidence and the original local selection.
//! Other effects and operation authorization belong to the command
//! owner. These projections cannot establish a complete publication.
use super::super::{
    first_report_codec::input::history::History,
    ledger::{check_manifest, LaunchOrigins},
    proof::{change_key, insertion, ASSIGNMENT_RESOURCES},
};
use super::{add_link, Binding, Budget, Consumers, ResearchPreparation, Selection, Value, View};
use crate::taskmaster::root_bootstrap::wire::decode;
use std::collections::{BTreeMap, BTreeSet};

#[path = "report_admission.rs"]
mod admission;
pub(in super::super) use admission::Before as AdmissionBefore;
#[path = "report_attachment.rs"]
pub(in super::super) mod attachment;
#[path = "report_balances.rs"]
pub(in super::super) mod balances;
#[path = "report_launch_effects.rs"]
mod launch_effects;
#[path = "report_origins.rs"]
pub(in super::super) mod origins;
#[path = "report_parent.rs"]
mod parent;
#[path = "report_proposals.rs"]
mod proposals;
#[path = "report_roots.rs"]
mod roots;
#[path = "report_spawn.rs"]
mod spawn;
#[path = "report_stream.rs"]
pub(in super::super) mod stream;

// This name and key belong only to the offline fresh-workspace projection.
pub(in super::super) const REGISTRATION: &str = "profile_registrations";

// Physical rows captured at H. Immutable bodies require direct insertions.
// A parent attachment instead follows the run's ordered runtime history.
pub(in super::super) struct CustodyRow {
    pub(in super::super) table: &'static str,
    pub(in super::super) key: Value,
    pub(in super::super) committed: Value,
    pub(in super::super) origin: Value,
}

pub(in super::super) fn preparation_quota(key: &Value) -> bool {
    matches!(
        key["resource"].as_str(),
        Some("preparation-retained-bytes" | "preparation-run-count")
    )
}

fn replayed_quota(change: &Value) -> bool {
    let key = &change["key"];
    // The child attachment already checks its own fresh assignment inserts.
    // Receipt slots, payloads, artifact streams and read debits are empty in
    // this projection. They cannot account for a later balance replacement.
    preparation_quota(key)
        || matches!(
            key["resource"].as_str(),
            Some("report-retained-bytes" | "summary-pending-count")
        )
        || (!change["beforeDigest"].is_null()
            && key["resource"]
                .as_str()
                .is_some_and(|r| ASSIGNMENT_RESOURCES.contains(&r)))
}

fn custody_key(table: &str, key: &Value) -> bool {
    attachment::assignment_row(table, key)
        || matches!(
            table,
            "run_states"
                | "root_preparations"
                | "preparation_artifacts"
                | "research_runtime_attachments"
                | "summary_state"
                | "dependencies"
        )
}

pub(in super::super) enum Accounting<'a> {
    Publication {
        balances: balances::Balances<'a>,
        report_rows: &'a origins::ReportRows,
        custody: &'a [CustodyRow],
    },
    #[cfg(test)]
    SelectionOnly,
}

pub(in super::super) struct Evidence<'a> {
    pub(in super::super) admissions: &'a BTreeMap<u64, AdmissionBefore>,
    // Only the isolated selection and accounting tests omit lifecycle evidence.
    pub(in super::super) selector: Option<&'a Value>,
    // Independently captured at intent. The runtime links only success.
    pub(in super::super) spawn_intent: Option<&'a Value>,
    pub(in super::super) history: &'a History,
    pub(in super::super) prior: &'a stream::PriorReports,
    pub(in super::super) view: &'a View,
    pub(in super::super) manifests: &'a BTreeMap<u64, Vec<u8>>,
}

impl Evidence<'_> {
    pub(in super::super) fn verify(
        &self,
        preparation: &ResearchPreparation,
        consumers: &Consumers,
        report: &Binding,
        selection: &Selection<'_>,
        accounting: Accounting<'_>,
        budget: &mut Budget,
    ) -> Option<([Value; 4], origins::Pending)> {
        let local = consumers.selection_changes(preparation, report, selection, budget)?;
        stream::check(self.prior, preparation, &local.view, budget)?;
        let before = &selection.before;
        let retired = proposals::retired_inputs(&local.proposals)?;
        let [input, run] =
            self.history
                .verify(report, before, selection.run, self.view, &retired, budget)?;
        if input != local.changes[1] || run != local.changes[3] {
            return None;
        }
        let mut charges = super::super::accounting::LaunchCharges::default();
        let mut membership =
            proposals::required(preparation, &local, self.history, &mut charges, budget)?;

        // Compare every known link, including anchors that need no additional
        // manifest for this projection. Do not require recursive history.
        let latest = &self.view.predecessor;
        let mut links = BTreeMap::new();
        let inventory = preparation.inventory.as_ref()?;
        let predecessor = &inventory.view.predecessor;
        for link in [latest, before.header, predecessor, &preparation.commit] {
            add_link(&mut links, latest, link)?;
        }
        preparation.check_approval()?;
        preparation.link_source_origins(predecessor, &mut links)?;
        let publication = add_link(&mut links, latest, &selection.input["value"]["lastCommit"])?;
        let mut required = BTreeSet::from([publication]);
        // Isolated selection tests omit accounting. Publication requires both
        // balances and report rows in the same direct proof set.
        let (mut balances, mut reports, report_links, custody) = match accounting {
            Accounting::Publication {
                balances,
                report_rows,
                custody,
            } => {
                let (mut rows, originals) =
                    origins::Origins::read(report_rows, &local.view, publication, budget)?;
                rows.custody(custody, budget)?;
                (balances, Some(rows), originals, custody)
            }
            #[cfg(test)]
            Accounting::SelectionOnly => (balances::Balances::default(), None, Vec::new(), &[][..]),
        };
        for link in &report_links {
            required.insert(add_link(&mut links, before.header, link)?);
        }
        if self.selector.is_some() {
            balances.extend(custody, budget)?;
        }
        balances.require(before.header, &mut links, &mut required)?;
        let mut controls = BTreeMap::new();
        for (i, link) in [0, 2, 3].into_iter().zip(&local.prior) {
            let seq = add_link(&mut links, latest, link)?;
            required.insert(seq);
            let change = &local.changes[i];
            budget.json(&change["key"])?;
            controls.insert(change_key(change)?, (seq, change));
        }

        // History::verify already traversed and charged these exact pages.
        // Only the outer lastCommit is excluded from the immutable commitment.
        let mut immutable = BTreeMap::new();
        for row in self
            .history
            .inputs
            .iter()
            .chain(&self.history.runtimes)
            .flat_map(|page| &page.entries)
        {
            let mut body = row["value"].clone();
            let seq = add_link(&mut links, latest, &row["value"]["lastCommit"])?;
            required.insert(seq);
            body.as_object_mut()?.remove("lastCommit")?;
            let change = insertion(row["table"].as_str()?, &row["key"], body)?;
            budget.json(&row["key"])?;
            let key = (row["table"].as_str()?, change_key(&change)?.1);
            if immutable.insert(key, (seq, change)).is_some() {
                return None;
            }
        }
        let mut admissions = admission::Admissions::default();
        let mut registration = None;
        for row in custody {
            if row.table == "quota_usage" && !preparation_quota(&row.key) {
                // Balance origins, including workspace initialization, are
                // already bound to their direct proofs above.
                continue;
            }
            let seq = add_link(&mut links, before.header, &row.origin)?;
            if row.table == REGISTRATION {
                if seq != 1 || registration.replace(row).is_some() {
                    return None;
                }
                required.insert(seq);
                continue;
            }
            if seq == 1 {
                return None;
            }
            admissions.record(row, seq)?;
            required.insert(seq);
            if matches!(row.table, "objects" | "heads") {
                // The registry compares every object and every head version
                // with both retained checkpoints and the direct proofs.
                continue;
            }
            if matches!(
                row.table,
                "parent_attachments" | "root_drafts" | "quota_usage"
            ) {
                // These keys can change hands or values. Replay their
                // original writes, including the last one at H, below.
                continue;
            }
            budget.json(&row.key)?;
            let change = insertion(row.table, &row.key, row.committed.clone())?;
            let key = (row.table, change_key(&change)?.1);
            if covered_history(row.table, &row.key, selection) {
                // Local history includes the same runtime plus any later
                // inputs. Never count a matching physical insertion twice.
                if immutable.get(&key)? != &(seq, change) {
                    return None;
                }
                continue;
            }
            if immutable.insert(key, (seq, change)).is_some() {
                return None;
            }
        }
        let mut launch = None;
        let mut commands = BTreeMap::new();
        if let Some(selector) = self.selector {
            required.insert(attachment::require(
                preparation,
                before.header,
                &mut links,
                custody,
                budget,
            )?);
            let mut root_changes = BTreeMap::new();
            let initial = admissions.require(
                selection,
                self.history,
                self.admissions,
                &mut root_changes,
                budget,
            )?;
            let parent =
                roots::require(custody, preparation, selection, &mut root_changes, budget)?;
            let at = super::sequence(&parent.origin)?;
            let started_parent = initial.start(
                parent,
                &before.run["key"],
                root_changes.get_mut(&at)?,
                budget,
            )?;
            proposals::activation(
                preparation,
                local.proposals.last()?,
                self.history,
                started_parent.run,
                &mut membership,
                &mut charges,
                budget,
            )?;
            launch = Some(LaunchOrigins::require(
                preparation,
                predecessor,
                &mut charges,
                &mut links,
                &mut required,
                budget,
            )?);
            attachment::control_charges(
                preparation,
                charges,
                started_parent.used,
                &mut membership,
                budget,
            )?;
            attachment::source_charges(preparation, custody, &mut membership, budget)?;
            let intent = self.spawn_intent?;
            budget.observe()?;
            budget.json(intent)?;
            let pending = add_link(&mut links, before.header, intent)?;
            required.insert(pending);
            let started = spawn::require(
                preparation,
                report,
                selection,
                custody,
                pending,
                &mut membership,
                budget,
            )?;
            // Freeze the local sets before unrelated root and admission
            // histories can contribute changes at the same sequence.
            commands =
                launch_effects::commands(preparation, parent, pending, started, &membership)?;
            let link = admission::selector_link(selector, preparation, &before.run["key"], budget)?;
            required.insert(add_link(&mut links, before.header, link)?);
            for (seq, changes) in root_changes {
                if membership.insert(seq, changes).is_some() {
                    return None;
                }
            }
            // The excluded admittedBy link already joined the other
            // origins above. Commit the original list in its supplied order.
            let row = registration?;
            let initial = membership.entry(1).or_default();
            budget.json(&row.key)?;
            budget.json(&row.committed)?;
            initial.push(insertion(REGISTRATION, &row.key, row.committed.clone())?);
            admission::initialize(&self.view.workspace, initial, budget)?;
            reports.as_mut()?.require_charges(&mut membership, budget)?;
        }
        if !required.iter().eq(self.manifests.keys()) {
            return None;
        }
        let mut missing = immutable.len().checked_add(controls.len())?;
        let prepared = super::sequence(predecessor)?;
        let proposed = super::sequence(&preparation.approved.plan_commit)?;
        let attached = super::sequence(&preparation.commit)?;
        let mut checkpoint = Some(inventory);
        let mut consecutive_from = 1;
        for (&seq, bytes) in self.manifests {
            budget.observe()?;
            budget.charge(bytes.len())?;
            let manifest = decode(bytes, 2 * 1024 * 1024).ok()?;
            check_manifest(
                &manifest,
                &self.view.workspace,
                seq,
                links.get(&seq)?,
                &links,
            )?;
            // Compare the proven prefix with the paired preparation snapshot
            // before observing the first subsequent commit.
            if seq > prepared {
                if let (Some(rows), Some(inventory)) = (&reports, checkpoint.take()) {
                    rows.prepared(inventory, budget)?;
                }
            }
            // A supplied manifest accounts for unchanged rows too. Only
            // an actual gap allows an intervening update to be unknown.
            if seq > 1 && !self.manifests.contains_key(&(seq - 1)) {
                consecutive_from = seq;
            }
            let changes = manifest["changes"].as_array()?;
            if changes.len() > 4096 {
                return None;
            }
            if let Some(history) = &mut launch {
                history.check(seq, consecutive_from, &manifest, budget)?;
                if let Some(command) = commands.remove(&seq) {
                    let local = membership.get(&seq).map_or(&[][..], Vec::as_slice);
                    command.check(local, &manifest)?;
                }
            }
            let mut previous = None;
            let mut published = 0;
            let mut expected = membership.remove(&seq).unwrap_or_default();
            if self.selector.is_some()
                && seq <= publication
                && (manifest["commandKind"] == "research-source-attach") != (seq == attached)
            {
                return None;
            }
            if self.selector.is_some() && seq < publication {
                roots::check_command(&manifest, &expected)?;
                if let Some(prior) = self.admissions.get(&seq) {
                    if prior.summary.predecessor != manifest["predecessor"] {
                        return None;
                    }
                    balances.admit(
                        &prior.run["workspaceId"],
                        &prior.summary,
                        &expected,
                        seq,
                        consecutive_from,
                        budget,
                    )?;
                }
                if seq == attached {
                    if !expected.is_empty()
                        || bytes != &preparation.manifest
                        || !preparation.matches_attachment_manifest(&manifest)
                    {
                        return None;
                    }
                    balances.admit(
                        &preparation.frozen["workspaceId"],
                        &preparation.summary_usage,
                        changes,
                        seq,
                        consecutive_from,
                        budget,
                    )?;
                }
            }
            if (seq == 1 || !expected.is_empty()) && !manifest["claim"].is_null() {
                return None;
            }
            for change in changes {
                budget.json(&change["key"])?;
                let key = change_key(change)?;
                // A replacement or deletion at C proves occupancy at H.
                // A generic report head cannot coexist with the compact one.
                let occupied =
                    seq < publication || (seq == publication && !change["beforeDigest"].is_null());
                if occupied || key.0 == "heads" {
                    stream::disjoint(key.0, &change["key"], &preparation.frozen)?;
                }
                if previous.as_ref().is_some_and(|last| last >= &key)
                    || (seq == 1 && !change["beforeDigest"].is_null())
                    || (key.0 == REGISTRATION && seq != 1)
                {
                    return None;
                }
                if let Some(index) = expected.iter().position(|v| v == change) {
                    expected.swap_remove(index);
                } else if (self.selector.is_some()
                    && seq < publication
                    && (matches!(key.0, "parent_attachments" | "root_drafts")
                        || (key.0 == "quota_usage" && replayed_quota(change))))
                    || (self.selector.is_some()
                        && seq <= publication
                        && seq != attached
                        && key.0 == "quota_usage"
                        && change["key"]["resource"] == "child-source-retained-bytes")
                    || (self.selector.is_some()
                        && (seq < proposed || seq > attached)
                        && seq <= publication
                        && spawn::unexpected(preparation, change, seq == publication))
                    || proposals::contradicts(preparation, change, seq, publication)?
                {
                    return None;
                }
                if let Some((origin, expected)) = immutable.get(&key) {
                    if seq != *origin || expected != change {
                        return None;
                    }
                    missing = missing.checked_sub(1)?;
                } else if covered_history(key.0, &change["key"], selection)
                    || (self.selector.is_some()
                        && seq <= publication
                        && (key.0 == "research_objects"
                            || attachment::launch_source(key.0)
                            || attachment::assignment_row(key.0, &change["key"])))
                    || (reports.is_some()
                        && seq < publication
                        && custody_key(key.0, &change["key"]))
                {
                    // A direct proof contradicts the supplied complete pages.
                    return None;
                }
                if reports.is_some() && seq < publication && key.0 == "objects" {
                    admissions.precedes(&change["key"], seq, attached)?;
                }
                if let Some(&(origin, expected)) = controls.get(&key) {
                    if seq == origin {
                        if change["afterDigest"] != expected["beforeDigest"] {
                            return None;
                        }
                        missing = missing.checked_sub(1)?;
                    } else if seq > origin && seq < publication {
                        return None;
                    }
                }
                if seq == publication
                    && matches!(
                        key.0,
                        "research_collections"
                            | "research_control_inputs"
                            | "research_expectations"
                            | "research_run_controls"
                            | "research_runtime_attachments"
                    )
                {
                    if local.changes.get(published)? != change {
                        return None;
                    }
                    published += 1;
                }
                if let Some(rows) = &mut reports {
                    rows.observe(key.0, &key.1, change, seq, consecutive_from, budget)?;
                    if key.0 == "quota_usage" {
                        balances.observe(&key.1, change, seq, publication, consecutive_from)?;
                    }
                }
                previous = Some(key);
            }
            if !expected.is_empty() {
                return None;
            }
            if seq == publication
                && (!manifest["claim"].is_null()
                    || published != 4
                    || manifest["predecessor"] != *before.header)
            {
                return None;
            }
        }
        (missing == 0
            && commands.is_empty()
            && membership.is_empty()
            && balances.complete(self.manifests.contains_key(&1)))
        .then_some(())?;
        let pending = match reports {
            Some(rows) => rows.finish()?,
            None => BTreeMap::new(),
        };
        Some((local.changes, pending))
    }
}

pub(in super::super) fn covered_history(
    table: &str,
    key: &Value,
    selection: &Selection<'_>,
) -> bool {
    let before = &selection.before;
    if key["runId"] != before.root["runId"] {
        return false;
    }
    match table {
        "research_control_inputs" => true,
        "research_runtime_attachments" => {
            key["sessionId"] == before.root["parentSessionId"]
                || key["sessionId"] == before.assignment["assignmentIdentity"]["childSessionId"]
        }
        _ => false,
    }
}
