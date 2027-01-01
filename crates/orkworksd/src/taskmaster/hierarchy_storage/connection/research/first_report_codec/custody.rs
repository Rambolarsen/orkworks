//! Report evidence retained at the original predecessor. Source owners
//! supply historical descriptor profiles and both dependency projections,
//! including uncited evidence. No current head is used to select a version.
use super::super::super::{
    discovery::{traverse, Budget, Page, View},
    report_consumers::proofs::{preparation_quota, CustodyRow, REGISTRATION},
};
use super::super::{domain, json, reports};
use super::{ControlInputs, RegistryProof, Value};
use crate::taskmaster::root_bootstrap::wire::exact;
use std::collections::{HashMap, HashSet};

#[path = "citations.rs"]
mod citations;

#[path = "owners.rs"]
mod owners;

pub(in super::super::super) struct Custody {
    // One original (ReportIdentity, source profile) per retained version.
    pub(in super::super::super) profiles: Vec<Page<(Value, Value)>>,
    // Full evaluation-to-source and report-source-to-report keys.
    pub(in super::super::super) forward: Vec<Page<Value>>,
    pub(in super::super::super) reverse: Vec<Page<Value>>,
}

impl Custody {
    pub(super) fn check(
        &self,
        proof: &RegistryProof<'_>,
        local: &ControlInputs<'_>,
        stored: &[CustodyRow],
        budget: &mut Budget,
    ) -> Option<()> {
        let workspace = local.preparation.workspace_id.as_str();
        let view = View {
            workspace: workspace.into(),
            predecessor: proof.before.predecessor.clone(),
        };
        let mut profiles = HashMap::new();
        traverse(&self.profiles, &view, budget, |pair, b| {
            b.json(pair)?;
            profiles.insert(&pair.0, &pair.1).is_none().then_some(())
        })?;
        // Registry verification already paired and charged these rows with
        // their independent owner index. Include even uncited sources.
        let rows = proof.retained.rows.iter().flat_map(|p| &p.entries);
        let owners = owners::Seeds::check(rows.clone(), stored, local, budget)?;
        let objects = rows.clone().filter(|row| row.table == "objects");
        let mut targets = HashMap::new();
        for row in objects
            .clone()
            .filter(|row| row.key["kind"] == "research-report")
        {
            exact(&row.key, "kind identity").ok()?;
            exact(&row.committed, "body digest").ok()?;
            let identity = &row.key["identity"];
            let profile = profiles.remove(identity)?;
            let report = &row.committed["body"];
            reports::validate_descriptor(report, profile).ok()?;
            if profile["stream"]["workspaceId"] != workspace
                || targets.insert(identity, row).is_some()
            {
                return None;
            }
        }
        if !profiles.is_empty() {
            return None;
        }
        let mut expected = HashSet::new();
        let mut sources = HashMap::new();
        for row in objects
            .clone()
            .filter(|row| row.key["kind"] == "assignment-evidence-source")
        {
            exact(&row.key, "kind identity").ok()?;
            exact(&row.committed, "body digest").ok()?;
            let source = &row.key["identity"];
            let digest = domain("orkworks.assignment-evidence-source.v1", source).ok()?;
            if source != &row.committed["body"]
                || row.committed["digest"] != digest
                || sources
                    .insert(row.committed["digest"].as_str()?, row)
                    .is_some()
            {
                return None;
            }
            match source["sourceKind"].as_str()? {
                "research-report" => (),
                // The assignment output owner verifies this distinct variant.
                "assignment-result-output" => {
                    exact(source,"schemaVersion sourceKind assignmentIdentity resultRevision resultDigest declarationId declarationKind source sizeBytes contentDigest").ok()?;
                    continue;
                }
                _ => return None,
            }
            let identity = &source["reportIdentity"];
            let target = targets.get(identity)?;
            let report = &target.committed["body"];
            if &reports::evidence_source(report, &identity["workspaceId"]).ok()? != source
                || target.committed["digest"] != source["contentDigest"]
            {
                return None;
            }
            let edge = json!({"consumer":{"key":row.key,"digest":digest},
                "target":{"key":target.key,"digest":target.committed["digest"]},
                "purpose":"evaluation-evidence"});
            budget.json(&edge)?;
            if !expected.insert(edge) {
                return None;
            }
        }
        for row in objects
            .clone()
            .filter(|row| row.key["kind"] == "assignment-evaluation")
        {
            let keys = citations::source_keys(row)?;
            owners.check_assignment(row)?;
            for key in keys {
                let source = sources.get(key)?;
                let edge = json!({"consumer":{"key":row.key,"digest":row.committed["digest"]},
                    "target":{"key":source.key,"digest":key},"purpose":"evaluation-evidence"});
                budget.json(&edge)?;
                if !expected.insert(edge) {
                    return None;
                }
            }
        }
        for pages in [&self.forward, &self.reverse] {
            let mut seen = HashSet::new();
            traverse(pages, &view, budget, |edge, b| {
                b.json(edge)?;
                (expected.contains(edge) && seen.insert(edge)).then_some(())
            })?;
            if seen.len() != expected.len() {
                return None;
            }
        }
        // Neither logical lookup can stand in for the physical rows.
        let mut bodies = HashMap::new();
        for row in rows {
            match row.table {
                "heads" => {
                    let id = &row.key["identity"];
                    let owner = if row.key["kind"] == "assignment-result" {
                        id
                    } else {
                        &id["assignmentIdentity"]
                    };
                    if owner["workspaceId"] != row.run["workspaceId"]
                        || owner["runId"] != row.run["runId"]
                    {
                        return None;
                    }
                }
                "objects" if row.key["kind"] == "assignment-result" => {
                    citations::result(row)?;
                    owners.check_assignment(row)?;
                }
                "objects" if row.key["kind"] != "research-report" => (),
                _ => continue,
            }
            bodies.insert((row.table, &row.key), &row.committed);
        }
        for row in stored {
            match row.table {
                REGISTRATION => (), // Workspace initialization owns this row.
                "run_states"
                | "root_preparations"
                | "root_drafts"
                | "preparation_artifacts"
                | "summary_state"
                | "quota_usage"
                | "ordinary_child_lineage"
                | "research_attachments"
                | "research_plan_approvals"
                | "research_reservations"
                | "research_allocations"
                | "research_preparation_authorizations"
                | "research_objects"
                | "parent_attachments"
                | "research_runtime_attachments" => (), // Paired with owners or replayed charges.
                "objects" | "heads" if bodies.remove(&(row.table, &row.key))? == &row.committed => {
                    ()
                }
                "dependencies" if expected.remove(&row.key) => (),
                _ => return None,
            }
        }
        (bodies.is_empty() && expected.is_empty()).then_some(())
    }
}

// Accepting the first report neither creates an evaluation nor changes
// custody of a retained report. A different operation must own those writes.
pub(in super::super::super) fn changes_custody(table: &str, key: &Value) -> bool {
    match table {
        "root_drafts"
        | "root_preparations"
        | "run_states"
        | "parent_attachments"
        | "preparation_artifacts"
        | "summary_state"
        | "heads"
        | "dependencies" => true,
        "quota_usage" => preparation_quota(key),
        "objects" => key["kind"] != "research-report",
        _ => false,
    }
}
