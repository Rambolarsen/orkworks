//! The first local report has no effects from these owners. Until their
//! own histories and consumers can be resolved, require evidence of absence
//! in this prefix. This is not an initializer or a format admission check.
use super::{
    exact, table_shape, Budget, ControlInputs, Transaction, Value, LINKED_COLUMNS, REGISTRATION,
};
use crate::taskmaster::hierarchy_storage::connection::research::discovery::{traverse, FAMILIES};
use std::collections::HashSet;

// These are the rows captured by read_owner before we select proofs.
pub(super) const LINKED: [&str; 17] = [
    REGISTRATION,
    "root_drafts",
    "preparation_artifacts",
    "run_states",
    "root_preparations",
    "summary_state",
    "ordinary_child_lineage",
    "research_plan_approvals",
    "research_reservations",
    "research_allocations",
    "research_attachments",
    "research_preparation_authorizations",
    "research_objects",
    "child_preparation_authorizations",
    "child_attachments",
    "parent_attachments",
    "research_runtime_attachments",
];

// Only tables with an active reader can contribute data. In particular,
// the header and commit proof must never appear in their own effect set.
pub(super) fn supports(table: &str) -> bool {
    active().any(|name| name == table)
}

pub(super) fn active() -> impl Iterator<Item = &'static str> {
    ["objects", "dependencies", "quota_usage"]
        .into_iter()
        .chain(super::TABLES)
        .chain(LINKED)
        .chain(super::controls::FAMILIES.into_iter().map(|(name, _)| name))
}

// Registration, balances, summary checkpoints and dependency edges have their own
// projections. No retained row can be reconciled by those readers.
pub(super) fn retained(table: &str) -> bool {
    supports(table)
        && !matches!(
            table,
            REGISTRATION | "quota_usage" | "summary_state" | "dependencies"
        )
}

pub(super) fn link_field(table: &str) -> &'static str {
    if table == REGISTRATION {
        "admittedBy"
    } else {
        "lastCommit"
    }
}

// The logical catalog names the object kinds, not their shared envelope.
// Include every research metadata table, even those required to be empty.
pub(super) fn registration(key: &Value, committed: &Value) -> Option<()> {
    exact(key, "profile").ok()?;
    exact(committed, "profile families").ok()?;
    let families = committed["families"].as_array()?;
    if key["profile"] != "retained-file-research-v1"
        || committed["profile"] != key["profile"]
        || families.len() != 36
    {
        return None;
    }
    let mut required = HashSet::from([
        "research-source-capture",
        "research-source-scope",
        "research-source-configuration",
        "research-source-plan",
        "research-source-evidence",
        "research-assignment-source",
        "research-review-input",
        "research-execution-plan",
        "research-execution-assignment-source",
        "report_heads",
        "report_receipts",
    ]);
    required.extend(
        active()
            .chain(EMPTY)
            .filter(|&name| name.starts_with("research_") && name != "research_objects"),
    );
    for name in families {
        if !required.remove(name.as_str()?) {
            return None;
        }
    }
    required.is_empty().then_some(())
}

// Check the reverse direction too. Each required table has its own shape
// check, but those checks alone would miss an unknown owner in main.
// Scope this to the named projection, without admitting a store profile.
fn check_names(at: &Transaction<'_>, budget: &mut Budget) -> Option<()> {
    budget.observe()?;
    let mut names = at
        .prepare(
            "SELECT name FROM main.sqlite_schema NOT INDEXED
         WHERE type IN ('table', 'view') AND name NOT GLOB 'sqlite_*'",
        )
        .ok()?;
    let rows = names.query([]).ok()?;
    super::scan(rows, budget, |row, b| {
        let table = row.get_ref(0).ok()?.as_str().ok()?;
        b.charge(table.len())?;
        (matches!(table, "store_header" | "commit_proof")
            || supports(table)
            || EMPTY.contains(&table))
        .then_some(())
    })
}

// Named families outside the active scans. Includes the later execution
// reservation family as well as coordination, review and recovery history.
const EMPTY: [&str; 30] = [
    "payloads",
    "pending_material",
    "receipt_slots",
    "candidate_work",
    "claim_proofs",
    "mutation_lookup",
    "child_plan_approvals",
    "child_reservations",
    "child_allocations",
    "child_control_inputs",
    "child_runtime_attachments",
    "child_run_controls",
    "child_plan_controls",
    "child_task_controls",
    "child_launch_controls",
    "child_session_states",
    "child_coordination_receipts",
    "child_recovery_decisions",
    "evaluation_artifact_streams",
    "artifact_read_debits",
    "research_turn_completions",
    "research_coordination_receipts",
    "research_recovery_decisions",
    "research_summaries",
    "research_lifecycle_records",
    "research_reviews",
    "research_clarification_requests",
    "research_clarification_answers",
    "research_execution_plan_approvals",
    "research_execution_reservations",
];

pub(super) fn check_catalog(at: &Transaction<'_>, budget: &mut Budget) -> Option<()> {
    check_names(at, budget)?;
    for table in EMPTY {
        table_shape(at, table, LINKED_COLUMNS, budget)?;
        // Only EOF proves absence. Never materialize an unsupported body,
        // apply an owner predicate, or rely on a supplied count.
        let mut probe = at
            .prepare(&format!("SELECT 1 FROM main.{table} NOT INDEXED LIMIT 1"))
            .ok()?;
        budget.observe()?;
        if probe.query([]).ok()?.next().ok()?.is_some() {
            return None;
        }
    }

    Some(())
}

pub(super) fn check(
    at: &Transaction<'_>,
    local: &ControlInputs<'_>,
    budget: &mut Budget,
) -> Option<()> {
    check_catalog(at, budget)?;
    let earlier = local.preparation.inventory.as_ref()?;
    // The original attachment used both directions of these quota ranges.
    // An end probe at H cannot substitute for one at its predecessor.
    for table in FAMILIES {
        if EMPTY.contains(&table) {
            let range = earlier.ranges.get(table)?;
            traverse(&range.owners, &earlier.view, budget, |_, _| None)?;
            traverse(&range.sources, &earlier.view, budget, |_, _| None)?;
        }
    }
    Some(())
}
