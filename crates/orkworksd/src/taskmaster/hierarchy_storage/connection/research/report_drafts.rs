//! The draft key is reused within a workspace. Each immutable artifact
//! still points to the insertion of its own draft, even after admission.
use super::super::super::super::{accounting::Charge, retained::Row};
use super::{
    insertion, sequence, BTreeMap, Budget, CustodyRow, HashMap, ResearchPreparation, Value,
};
use crate::taskmaster::root_bootstrap::wire::{canonical, digest, exact, id, sealed};
use serde_json::json;

#[path = "report_preparation_charges.rs"]
mod charges;
use charges::{History, Operation};

type Expected = BTreeMap<u64, Vec<Value>>;

struct Occurrences<'a> {
    origin: &'a Value,
    charge: Charge,
    count: usize,
}

pub(super) struct Drafts<'a> {
    workspace: Value,
    through: u64,
    earlier: Option<&'a Row>,
    pending: Option<&'a CustodyRow>,
    artifacts: HashMap<&'a str, Occurrences<'a>>,
    states: HashMap<&'a Value, &'a CustodyRow>,
    history: History<'a>,
}

impl<'a> Drafts<'a> {
    pub(super) fn new(
        rows: &'a [CustodyRow],
        preparation: &'a ResearchPreparation,
        through: u64,
    ) -> Option<Self> {
        let mut drafts = Self {
            workspace: json!(preparation.workspace_id),
            through,
            earlier: None,
            pending: None,
            artifacts: HashMap::new(),
            states: HashMap::new(),
            history: History::default(),
        };
        let retained = &preparation.inventory.as_ref()?.retained;
        for row in retained.rows.iter().flat_map(|p| &p.entries) {
            if row.table == "root_drafts" && drafts.earlier.replace(row).is_some() {
                return None;
            }
        }
        for row in rows {
            match row.table {
                "preparation_artifacts" => {
                    let run = id(&row.key["runId"]).ok()?;
                    let group = drafts.artifacts.entry(run).or_insert_with(|| Occurrences {
                        origin: &row.origin,
                        charge: Charge::default(),
                        count: 0,
                    });
                    if row.key["workspaceId"] != drafts.workspace
                        || *group.origin != row.origin
                        || group.count == 16
                    {
                        return None;
                    }
                    group.count += 1;
                    group.charge.record(&row.key, None, &row.committed)?;
                }
                "root_drafts" => {
                    if drafts.pending.replace(row).is_some() {
                        return None;
                    }
                }
                "run_states" => {
                    if drafts.states.insert(&row.key, row).is_some() {
                        return None;
                    }
                }
                "quota_usage" if super::super::preparation_quota(&row.key) => {
                    drafts.history.retain(row)?
                }
                _ => (),
            }
        }
        Some(drafts)
    }

    // A creation before child preparation with consumption afterwards must
    // leave that exact draft in the earlier checkpoint. The two endpoints
    // cannot each present a different owner of these same occurrences.
    fn prepare(
        &mut self,
        run: &'a str,
        mut body: Value,
        admitted: Option<u64>,
        expected: &mut Expected,
        budget: &mut Budget,
    ) -> Option<()> {
        let Occurrences {
            origin, mut charge, ..
        } = self.artifacts.remove(run)?;
        let at = sequence(origin)?;
        if admitted.is_some_and(|end| end <= at) {
            return None;
        }
        if at <= self.through && admitted.is_none_or(|end| end > self.through) {
            let earlier = self.earlier.take()?;
            if earlier.key != self.workspace
                || earlier.run["runId"] != run
                || earlier.committed != body
            {
                return None;
            }
        }
        body["lastCommit"] = origin.clone();
        let size = canonical(&body).ok()?.len();
        budget.charge(size)?;
        if size > 1_081_344 {
            return None;
        }
        body.as_object_mut()?.remove("lastCommit")?;
        charge.record(&self.workspace, None, &body)?;
        self.history
            .record(run, origin, Operation::Prepare, charge)?;
        let change = insertion("root_drafts", &self.workspace, body)?;
        if let Some(end) = admitted {
            let mut consume = change.clone();
            consume["beforeDigest"] = consume["afterDigest"].take();
            expected.entry(end).or_default().push(consume);
        }
        expected.entry(at).or_default().push(change);
        Some(())
    }

    pub(super) fn admit(
        &mut self,
        source: &'a CustodyRow,
        draft: Value,
        reserved: &Value,
        expected: &mut Expected,
        budget: &mut Budget,
    ) -> Option<()> {
        let run = source.key["runId"].as_str()?;
        let at = sequence(&source.origin)?;
        let state = self.states.remove(&source.key)?;
        // These immutable insertions also belong to the closed admission
        // effect set. Neither can move to another command.
        for row in [source, state] {
            expected.entry(at).or_default().push(insertion(
                row.table,
                &row.key,
                row.committed.clone(),
            )?);
        }
        let mut charge = Charge::default();
        charge.remove_original(&self.workspace, &draft)?;
        charge.record(&source.key, None, &source.committed)?;
        charge.record(&state.key, None, &state.committed)?;
        charge.record(&reserved["attachment"]["parentSessionId"], None, reserved)?;
        self.prepare(run, draft, Some(at), expected, budget)?;
        self.history
            .record(run, &source.origin, Operation::Admit, charge)
    }

    pub(super) fn attach(
        &mut self,
        runtime: &'a CustodyRow,
        key: &Value,
        before: &Value,
        after: &Value,
    ) -> Option<()> {
        let mut charge = Charge::default();
        charge.record(key, Some(before), after)?;
        self.history.record(
            runtime.key["runId"].as_str()?,
            &runtime.origin,
            Operation::Attach,
            charge,
        )
    }

    pub(super) fn finish(
        mut self,
        expected: &mut Expected,
        initialized: bool,
        budget: &mut Budget,
    ) -> Option<()> {
        if let Some(pending) = self.pending {
            let run = pending_run(pending)?;
            if pending.key != self.workspace || self.artifacts.get(run)?.origin != &pending.origin {
                return None;
            }
            self.prepare(run, pending.committed.clone(), None, expected, budget)?;
        }
        if self.earlier.is_some() || !self.artifacts.is_empty() || !self.states.is_empty() {
            return None;
        }
        self.history
            .check(&self.workspace, expected, initialized, budget)
    }
}

// Unlike a consumed draft there is no receipt to reconstruct this from.
// The bootstrap validator independently checks the referenced run and bytes.
fn pending_run(row: &CustodyRow) -> Option<&str> {
    exact(&row.committed, "schemaVersion draft").ok()?;
    let d = &row.committed["draft"];
    exact(d, "schemaVersion draftId workspaceId runId parentSessionId rootAssignmentId sidecarGeneration reviewContextId bootstrap runDefinition draftDigest").ok()?;
    id(&d["draftId"]).ok()?;
    digest(&d["sidecarGeneration"]).ok()?;
    digest(&d["reviewContextId"]).ok()?;
    if row.committed["schemaVersion"] != 1
        || d["schemaVersion"] != 1
        || row.key != d["workspaceId"]
        || [
            "workspaceId",
            "runId",
            "parentSessionId",
            "rootAssignmentId",
        ]
        .iter()
        .any(|&field| d[field] != d["bootstrap"][field])
    {
        return None;
    }
    sealed(d, "draftDigest", "orkworks.root-preparation-draft.v1").ok()?;
    id(&d["runId"]).ok()
}

pub(in super::super) fn check_command(manifest: &Value, expected: &[Value]) -> Option<()> {
    let kind = manifest["commandKind"].as_str()?;
    let draft = expected.iter().find(|c| c["table"] == "root_drafts");
    match draft {
        Some(change) if change["beforeDigest"].is_null() => {
            // Every artifact is checked as an immutable insertion. The
            // draft and three counter effects are replayed separately.
            let changes = manifest["changes"].as_array()?;
            (kind == "root-draft-prepare"
                && (5..=20).contains(&changes.len())
                && changes.iter().all(|c| match c["table"].as_str() {
                    Some("preparation_artifacts" | "root_drafts") => true,
                    Some("quota_usage") => super::super::preparation_quota(&c["key"]),
                    _ => false,
                }))
            .then_some(())
        }
        // The draft deletion, three other core rows, controls, summary,
        // thirteen new ledgers and three replacements total 23. An
        // initialized summary also replaces three workspace counters.
        Some(_) => (kind == "subject-preparation"
            && matches!(expected.len(), 23 | 26)
            && manifest["changes"].as_array()?.len() == expected.len())
        .then_some(()),
        None if kind == "initialize-store" => {
            (manifest["changes"].as_array()?.len() == expected.len() && expected.len() == 14)
                .then_some(())
        }
        None => (!matches!(
            kind,
            "root-draft-prepare" | "subject-preparation" | "root-draft-cancel"
        ))
        .then_some(()),
    }
}
