//! Private checks on supplied preparation bytes. The owner still supplies
//! the original projections, direct membership and current paired custody.
use super::super::submission::matches_label;
use super::{Capture, Expected, Id, Pair, Versions};
use crate::taskmaster::{
    child_sources::wire::{commit, domain, identity},
    root_bootstrap::{
        wire::{canonical, decode, ensure, exact},
        RootBootstrapError,
    },
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod effects;
#[cfg(test)]
mod tests;

type Check<T> = Result<T, RootBootstrapError>;

const ROW_DOMAIN: &str = "orkworks.hierarchy-storage-row.v8";
const CHANGE_DOMAIN: &str = "orkworks.hierarchy-storage-change.v8";
const MAX_JOB: usize = 1024 * 1024;
const MAX_CHANGES: usize = 4096;

#[cfg(test)]
pub mod fixture;

// Closed to the tables that can change in the one-file attachment command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Table {
    Lineage,
    Object,
    Attachment,
    Authorization,
    Session,
    Summary,
    Run,
    Task,
    Launch,
    Quota,
}

impl Table {
    // The bound is for the complete wrapper on controls, and the key
    // plus wrapper on attachment metadata. The joint budget still applies.
    fn check_size(self, key: &[u8], value: &[u8]) -> Check<()> {
        let limit = match self {
            Self::Task | Self::Session => 16 * 1024,
            Self::Launch => 32 * 1024,
            Self::Attachment => (16_usize * 1024)
                .checked_sub(key.len())
                .ok_or(RootBootstrapError("attachment key"))?,
            _ => MAX_JOB,
        };
        ensure(value.len() <= limit, "row budget")
    }

    fn name(self) -> &'static str {
        match self {
            Self::Lineage => "ordinary_child_lineage",
            Self::Object => "one_file_objects",
            Self::Attachment => "one_file_attachments",
            Self::Authorization => "one_file_preparation_authorizations",
            Self::Session => "one_file_session_states",
            Self::Summary => "summary_state",
            Self::Run => "one_file_run_controls",
            Self::Task => "one_file_task_controls",
            Self::Launch => "one_file_launch_controls",
            Self::Quota => "quota_usage",
        }
    }
}

// Before and after are the original committed projections, not the mutable
// rows at the time of the lookup. No attachment effect deletes a record.
pub struct Projection {
    pub table: Table,
    pub key: Vec<u8>,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
}

pub struct Recipe {
    pub assignment: Vec<u8>,
    // Independent original inputs to the initial summary, before any assessment.
    pub criteria: Vec<u8>,
    pub rubric: Vec<u8>,
    pub created_at: String,
    pub attachment_id: String,
    pub source_digest: Id,
    pub changes: Vec<Projection>,
}

pub struct Record {
    pub table: Table,
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

pub struct Records {
    pub manifest: Vec<u8>,
    pub commit: Vec<u8>,
    pub rows: Vec<Record>,
}

#[derive(Clone, Copy)]
pub struct Proof<'a> {
    pub retained_at: Pair,
    pub expected: &'a Recipe,
    pub original: &'a Records,
}

impl Proof<'_> {
    pub(super) fn verify(self, request: &Expected, at: Pair) -> Check<()> {
        let p = self.verify_records(request.capture, at, request.source.versions)?;
        let source = &request.source;
        let scope = &source.scope;
        let binding = scope.binding;
        let attempt = source.assignment.attempt;
        for (field, label) in [
            ("workspaceId", binding.workspace),
            ("runId", binding.run),
            ("parentSessionId", binding.parent.session),
            ("childSessionId", attempt.child_session),
            ("planId", scope.report.plan_id),
            ("taskId", binding.plan.task),
            ("reservationId", scope.report.reservation_id),
        ] {
            matches_label(&p[field], label)?;
        }
        matches_label(&json!(self.expected.created_at), source.creation)?;
        matches_label(
            &json!(self.expected.attachment_id),
            source.assignment.attachment,
        )?;
        ensure(
            p["planRevision"] == binding.plan.revision
                && p["taskVersion"] == attempt.frozen_task
                && p["configurationDigest"] == hex::encode(binding.plan.configuration.0),
            "assignment",
        )
    }

    fn verify_records(self, capture: Capture, at: Pair, versions: Versions) -> Check<Value> {
        self.check_limits()?;
        let p = decode(&self.expected.assignment, MAX_JOB)?;
        identity(&p)?;
        let manifest = decode(&self.original.manifest, MAX_JOB)?;
        let c = decode(&self.original.commit, MAX_JOB)?;
        let h = &manifest["predecessor"];
        exact(
            &manifest,
            "schemaVersion workspaceId storageEpoch commitSequence predecessor commandKind claim changes",
        )?;
        commit(h)?;
        commit(&c)?;
        ensure(
            manifest["schemaVersion"] == 8
                && manifest["workspaceId"] == p["workspaceId"]
                && manifest["commandKind"] == "one-file-source-attach-v1"
                && manifest["claim"].is_null()
                && manifest["storageEpoch"] == c["storageEpoch"]
                && manifest["commitSequence"] == c["commitSequence"]
                && h["storageEpoch"] == hex::encode(capture.before.hierarchy_epoch.0)
                && h["changeDigest"] == hex::encode(capture.before.header.0)
                && h["commitSequence"] == capture.before.revision.to_string()
                && capture.before.revision.checked_add(1) == Some(at.revision)
                && c["storageEpoch"] == h["storageEpoch"]
                && c["commitSequence"] == at.revision.to_string()
                && c["changeDigest"] == hex::encode(at.header.0)
                && c["changeDigest"] == domain(CHANGE_DOMAIN, &manifest)?,
            "original manifest",
        )?;

        let changes = manifest["changes"]
            .as_array()
            .ok_or(RootBootstrapError("changes"))?;
        ensure(changes.len() == self.expected.changes.len(), "effect count")?;
        let mut originals = BTreeMap::new();
        for row in &self.original.rows {
            ensure(
                originals
                    .insert((row.table.name(), row.key.as_slice()), row)
                    .is_none(),
                "duplicate record",
            )?;
        }

        // Sort the independent recipe only. A repeated key cannot consume
        // the same original twice, even if the two projections are identical.
        let mut ordered: Vec<_> = self.expected.changes.iter().collect();
        ordered.sort_unstable_by_key(|r| (r.table.name(), &r.key));
        let mut effects = effects::Effects::default();
        for (row, change) in ordered.into_iter().zip(changes) {
            let name = row.table.name();
            let stored = originals
                .remove(&(name, row.key.as_slice()))
                .ok_or(RootBootstrapError("record"))?;
            let key = decode(&row.key, MAX_JOB)?;
            let before = row
                .before
                .as_deref()
                .map(|v| decode(v, MAX_JOB))
                .transpose()?;
            let after = decode(&row.after, MAX_JOB)?;
            ensure(
                before.as_ref() != Some(&after) && stored.projection(&c)? == after,
                "projection",
            )?;
            let digest =
                |body: &Value| domain(ROW_DOMAIN, &json!({"table":name,"key":key,"body":body}));
            let old = before.as_ref().map(digest).transpose()?;
            let new = digest(&after)?;
            ensure(
                *change == json!({"table":name,"key":key,"beforeDigest":old,"afterDigest":new}),
                "change",
            )?;
            effects.insert(row, before, after);
        }
        effects.check(self.expected, &p, h, capture, versions)?;
        Ok(p)
    }

    // The 1 MiB joint-job ceiling is lower than the independent row and
    // command ceilings. Charge both sources, including referenced bytes,
    // before canonical decoding, hashing, indexing or sorting.
    fn check_limits(self) -> Check<()> {
        let recipe = self.expected;
        let count = recipe.changes.len();
        ensure(
            (1..=MAX_CHANGES).contains(&count) && self.original.rows.len() == count,
            "record count",
        )?;
        let mut left = MAX_JOB;
        let mut charge = |n| {
            left = left
                .checked_sub(n)
                .ok_or(RootBootstrapError("proof budget"))?;
            Ok::<_, RootBootstrapError>(())
        };
        for n in [
            recipe.assignment.len(),
            recipe.criteria.len(),
            recipe.rubric.len(),
            recipe.attachment_id.len(),
            recipe.created_at.len(),
            recipe.source_digest.0.len(),
            self.original.manifest.len(),
            self.original.commit.len(),
        ] {
            charge(n)?;
        }
        for row in &recipe.changes {
            charge(row.table.name().len())?;
            charge(row.key.len())?;
            if let Some(old) = &row.before {
                row.table.check_size(&row.key, old)?;
                charge(old.len())?;
            }
            row.table.check_size(&row.key, &row.after)?;
            charge(row.after.len())?;
        }
        for row in &self.original.rows {
            charge(row.table.name().len())?;
            charge(row.key.len())?;
            row.table.check_size(&row.key, &row.value)?;
            charge(row.value.len())?;
        }
        Ok(())
    }
}

impl Record {
    fn projection(&self, c: &Value) -> Check<Value> {
        let mut row = decode(&self.value, MAX_JOB)?;
        let unlink = |value: &mut Value, name: &str| {
            let link = value.as_object_mut().and_then(|obj| obj.remove(name));
            ensure(link.as_ref() == Some(c), "original link")
        };
        if self.table == Table::Lineage {
            let member = row
                .get_mut("linkage")
                .ok_or(RootBootstrapError("lineage"))?;
            unlink(member, "preparationCommit")?;
        } else {
            unlink(&mut row, "lastCommit")?;
            if self.table == Table::Summary && !row["checkpoint"].is_null() {
                unlink(&mut row["checkpoint"], "applied")?;
            }
        }
        Ok(row)
    }
}
