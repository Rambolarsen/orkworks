//! Immutable sources, shared balances and control snapshots at the original attachment predecessor.
//! Only a qualified connection can supply complete retained charges,
//! independently resolved latest links and command-authorized direct proofs.
//! Do not derive the retained map from these rows or accept caller totals.
use super::{
    accounting::LaunchCharges,
    commit, domain, exact,
    proof::{ASSIGNMENT_RESOURCES, CHANGE_DOMAIN, ROW_DOMAIN},
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type RowKey = (String, Vec<u8>);

struct Commitment {
    seq: u64,
    digest: String,
    origin: Origin,
}

enum Origin {
    ImmutableInsert,
    Plan {
        approval: u64,
        reservation: u64,
        activated: String,
    },
    Launch(BTreeMap<u64, Value>),
    Versions(BTreeMap<u64, Value>),
    Mutable {
        can_insert: bool,
    },
}

#[derive(Default)]
pub(super) struct SharedHistory {
    pub(super) rows: Vec<(Value, Value)>,
    pub(super) retained: BTreeMap<Vec<u8>, RetainedBalance>,
    // Latest links at H, resolved independently of the authorization snapshots.
    pub(super) control_origins: BTreeMap<RowKey, Value>,
    // Resolved by the owner for this attempt, never inferred from adjacency.
    pub(super) allocation_intent: Value,
    // Independently captured run bodies before reservation, intent and outcome.
    // Other tasks can advance the same run between these commits.
    pub(super) run_before: [Value; 3],
    pub(super) proofs: BTreeMap<u64, Vec<u8>>,
}

pub(super) struct RetainedBalance {
    pub(super) used: u64,
    pub(super) reserved: u64,
    pub(super) last_commit: Value,
}

impl ResearchPreparation {
    pub(super) fn check_history(&self) -> Option<()> {
        let predecessor = &self.authorization["body"]["intent"]["expectedCommit"];
        let mut links = BTreeMap::from([(sequence(predecessor)?, predecessor)]);
        let mut expected = BTreeMap::new();
        self.check_approval()?;
        self.shared_balances(predecessor, &mut links, &mut expected)?;
        self.control_snapshots(
            predecessor,
            &mut links,
            &mut expected,
            &mut LaunchCharges::default(),
        )?;
        self.source_origins(predecessor, &mut links, &mut expected)?;
        self.history
            .check_proofs(&self.workspace_id, &links, &expected)
    }

    fn shared_balances<'a>(
        &'a self,
        predecessor: &Value,
        links: &mut BTreeMap<u64, &'a Value>,
        expected: &mut BTreeMap<RowKey, Commitment>,
    ) -> Option<()> {
        let h = &self.history;
        let pools = self.retained_usage.as_ref()?.pools();
        let count = 2 * (ASSIGNMENT_RESOURCES.len() + pools.len());
        if h.rows.len() != count
            || h.retained.len() != count
            || h.control_origins.len() != 4
            || h.proofs.len() > count + 4 + 5 + 1
        {
            return None;
        }
        let inventory = self.inventory.as_ref()?;
        if inventory.view.predecessor != self.authorization["body"]["intent"]["expectedCommit"] {
            return None;
        }
        let mut budget = inventory.budget;
        self.check_retained(inventory, &mut budget)?;
        let totals = inventory.recount_with_budget(&self.frozen, budget)?;
        let mut required = BTreeSet::new();
        let workspace = json!({"kind":"workspace","workspaceId":self.workspace_id});
        let run =
            json!({"kind":"run","workspaceId":self.workspace_id,"runId":self.frozen["runId"]});
        let assignments = ASSIGNMENT_RESOURCES.into_iter().map(|resource| {
            let t = totals.get(resource)?;
            Some((resource, t.run, t.workspace))
        });
        let retained = pools
            .into_iter()
            .map(|(resource, pool)| Some((resource, (pool.run, 0), (pool.workspace, 0))));
        for entry in assignments.chain(retained) {
            let (resource, run_charge, workspace_charge) = entry?;
            let key = |owner: &Value| canonical(&json!({"owner":owner,"resource":resource})).ok();
            let run_key = key(&run)?;
            let workspace_key = key(&workspace)?;
            let part = h.retained.get(&run_key)?;
            let total = h.retained.get(&workspace_key)?;
            if run_charge != (part.used, part.reserved)
                || workspace_charge != (total.used, total.reserved)
            {
                return None;
            }
            required.insert(run_key);
            required.insert(workspace_key);
        }
        for (key, value) in &h.rows {
            let bytes = canonical(key).ok()?;
            if !required.remove(&bytes) {
                return None;
            }
            let balance = h.retained.get(&bytes)?;
            if !balance.matches(key, value) {
                return None;
            }
            let seq = add_link(links, predecessor, &balance.last_commit)?;
            let body =
                json!({"used":balance.used.to_string(),"reserved":balance.reserved.to_string()});
            let digest = domain(
                ROW_DOMAIN,
                &json!({"table":"quota_usage","key":key,"body":body}),
            )
            .ok()?;
            expected.insert(
                ("quota_usage".to_owned(), bytes),
                Commitment {
                    seq,
                    digest,
                    origin: Origin::Mutable {
                        can_insert: balance.can_insert(key, seq),
                    },
                },
            );
        }
        Some(())
    }

    // Both attachment and report projections have to agree on this ordering.
    // Recording the links alone does not prove their command effects.
    pub(super) fn link_source_origins<'a>(
        &'a self,
        predecessor: &Value,
        links: &mut BTreeMap<u64, &'a Value>,
    ) -> Option<[u64; 4]> {
        let reserved = add_link(links, predecessor, &self.reservation_commit)?;
        let intent = add_link(links, predecessor, &self.history.allocation_intent)?;
        let allocated = add_link(links, predecessor, &self.allocation_commit)?;
        let proposed = add_link(links, predecessor, &self.approved.plan_commit)?;
        let approved = add_link(links, predecessor, &self.approved.approval["lastCommit"])?;
        if proposed <= 1
            || proposed >= approved
            || approved >= reserved
            || reserved >= intent
            || intent >= allocated
        {
            return None;
        }
        Some([proposed, approved, reserved, allocated])
    }

    fn source_origins<'a>(
        &'a self,
        predecessor: &Value,
        links: &mut BTreeMap<u64, &'a Value>,
        expected: &mut BTreeMap<RowKey, Commitment>,
    ) -> Option<()> {
        let [proposed, approved, reserved, allocated] =
            self.link_source_origins(predecessor, links)?;
        for ((table, key, body), seq) in self.approved.rows()?.into_iter().zip([proposed, approved])
        {
            let digest = domain(ROW_DOMAIN, &json!({"table":table,"key":key,"body":body})).ok()?;
            expected.insert(
                (table.to_owned(), canonical(&key).ok()?),
                Commitment {
                    seq,
                    digest,
                    origin: Origin::ImmutableInsert,
                },
            );
        }
        for (table, key, body, link, seq) in [
            (
                "research_reservations",
                &self.reservation_key,
                &self.reservation,
                &self.reservation_commit,
                reserved,
            ),
            (
                "research_allocations",
                &self.allocation_key,
                &self.allocation,
                &self.allocation_commit,
                allocated,
            ),
        ] {
            let bytes = canonical(key).ok()?;
            let value = json!({"schemaVersion":1,"body":body,"lastCommit":link});
            if bytes.len().checked_add(canonical(&value).ok()?.len())? > 16 * 1024 {
                return None;
            }
            let committed = json!({"schemaVersion":1,"body":body});
            let digest = domain(
                ROW_DOMAIN,
                &json!({"table":table,"key":key,"body":committed}),
            )
            .ok()?;
            expected.insert(
                (table.to_owned(), bytes),
                Commitment {
                    seq,
                    digest,
                    origin: Origin::ImmutableInsert,
                },
            );
        }
        Some(())
    }

    fn control_snapshots<'a>(
        &'a self,
        predecessor: &Value,
        links: &mut BTreeMap<u64, &'a Value>,
        expected: &mut BTreeMap<RowKey, Commitment>,
        charges: &mut LaunchCharges,
    ) -> Option<()> {
        // Publication can visit these snapshots before prepared_changes
        // validates the complete envelopes. Never edit a scalar as JSON.
        let controls = &self.authorization["body"]["intent"]["controls"];
        for name in ["run", "plan", "task", "launch"] {
            let snapshot = &controls[name];
            let table = snapshot["table"].as_str()?;
            let key = &snapshot["key"];
            let id = (table.to_owned(), canonical(key).ok()?);
            let link = self.history.control_origins.get(&id)?;
            let value = &snapshot["value"];
            if link != &value["lastCommit"] || !value["body"].is_object() {
                return None;
            }
            let seq = add_link(links, predecessor, link)?;
            let body = json!({"schemaVersion":value["schemaVersion"],"body":value["body"]});
            let digest = domain(ROW_DOMAIN, &json!({"table":table,"key":key,"body":body})).ok()?;
            let origin = if name == "launch" {
                if link != &self.allocation_commit {
                    return None;
                }
                self.launch_origin(table, key, body, charges)?
            } else if name == "run" || name == "task" {
                self.version_origin(name, table, key, body, seq, charges)?
            } else {
                let approval = sequence(&self.approved.approval["lastCommit"])?;
                let reservation = sequence(&self.reservation_commit)?;
                let active = &self.approved.activated;
                let latest = &value["body"];
                // A later reapproval cannot replace the reservation's original reference.
                let delta = latest["planVersion"]
                    .as_u64()?
                    .checked_sub(active["planVersion"].as_u64()?)?;
                if seq != approval
                    && (seq <= reservation || delta == 0 || delta > seq.checked_sub(reservation)?)
                {
                    return None;
                }
                let activated = domain(
                    ROW_DOMAIN,
                    &json!({"table":table,"key":key,"body":{"schemaVersion":1,"body":active}}),
                )
                .ok()?;
                Origin::Plan {
                    approval,
                    reservation,
                    activated,
                }
            };
            expected.insert(
                id,
                Commitment {
                    seq,
                    digest,
                    origin,
                },
            );
        }
        Some(())
    }

    fn version_origin(
        &self,
        name: &str,
        table: &str,
        key: &Value,
        latest: Value,
        latest_seq: u64,
        charges: &mut LaunchCharges,
    ) -> Option<Origin> {
        use super::prepared::advance;
        let steps = [
            sequence(&self.reservation_commit)?,
            sequence(&self.history.allocation_intent)?,
            sequence(&self.allocation_commit)?,
        ];
        let mut changes = BTreeMap::new();
        if name == "task" {
            if latest_seq != steps[2] {
                return None;
            }
            let mut before = latest.clone();
            before["body"]["taskVersion"] = self.reservation["expectedTaskVersion"].clone();
            before["body"]["status"] = json!("pending");
            before["body"]["reservation"] = Value::Null;
            for seq in steps {
                let mut after = latest.clone();
                after["body"]["taskVersion"] = advance(&before["body"]["taskVersion"])?;
                changes.insert(
                    seq,
                    charges.replace(seq, table, key, before, after.clone())?,
                );
                before = after;
            }
            if before != latest {
                return None;
            }
        } else {
            for (i, seq) in steps.into_iter().enumerate() {
                let body = &self.history.run_before[i];
                exact(body, super::prepared::RUN_FIELDS).ok()?;
                if body["workspaceId"] != key["workspaceId"]
                    || body["runId"] != key["runId"]
                    || body["schemaVersion"] != 1
                    || canonical(body).ok()?.len() > 1024 * 1024
                {
                    return None;
                }
                let mut after = body.clone();
                after["runVersion"] = advance(&body["runVersion"])?;
                let (next, next_seq) = if i == 2 {
                    (&latest["body"], latest_seq)
                } else {
                    (
                        &self.history.run_before[i + 1],
                        steps[i + 1].checked_sub(1)?,
                    )
                };
                let delta = next["runVersion"]
                    .as_u64()?
                    .checked_sub(after["runVersion"].as_u64()?)?;
                // Only intervening commits can advance the shared run. With
                // no advance the complete body must still agree.
                if delta > next_seq.checked_sub(seq)?
                    || (delta == 0 && (next != &after || (i == 2 && latest_seq != seq)))
                {
                    return None;
                }
                changes.insert(
                    seq,
                    charges.replace(
                        seq,
                        table,
                        key,
                        json!({"schemaVersion":1,"body":body}),
                        json!({"schemaVersion":1,"body":after}),
                    )?,
                );
            }
        }
        Some(Origin::Versions(changes))
    }

    // Reconstruct the pre-native launch states from the frozen admission.
    // The proof owner still establishes command authority and native custody.
    fn launch_origin(
        &self,
        table: &str,
        key: &Value,
        allocated: Value,
        charges: &mut LaunchCharges,
    ) -> Option<Origin> {
        let body = &allocated["body"];
        exact(
            &body["admission"],
            "approval parentRuntime expectedTaskVersion assignmentTaskVersion",
        )
        .ok()?;
        let worktree = &self.allocation["allocatedWorktree"];
        let descriptor = |name: &str| worktree.get(name).filter(|field| field.is_object());
        let observations = json!([
            {"kind":"private-git","path":descriptor("canonicalPrivateGitDirectory")?,"object":descriptor("privateGitDirectoryObject")?},
            {"kind":"root","path":descriptor("canonicalRoot")?,"object":descriptor("rootObject")?}
        ]);
        if body["observedDirectories"] != observations {
            return None;
        }
        let mut reserved = allocated.clone();
        reserved["body"]["phase"] = json!("reserved");
        reserved["body"]["allocation"] = Value::Null;
        reserved["body"]["observedDirectories"] = json!([]);
        let mut intent = reserved.clone();
        intent["body"]["phase"] = json!("allocating");
        let start = sequence(&self.reservation_commit)?;
        let attempt = sequence(&self.history.allocation_intent)?;
        let outcome = sequence(&self.allocation_commit)?;
        Some(Origin::Launch(BTreeMap::from([
            (start, charges.insert(start, table, key, reserved.clone())?),
            (
                attempt,
                charges.replace(attempt, table, key, reserved, intent.clone())?,
            ),
            (
                outcome,
                charges.replace(outcome, table, key, intent, allocated)?,
            ),
        ])))
    }
}

// Reuse the preparation verifier's exact task, run and launch transitions.
// Publication supplies one larger set of direct proofs, including commits
// after preparation. Only compare this history up to its own predecessor.
pub(super) struct LaunchOrigins {
    through: u64,
    steps: [u64; 5],
    expected: BTreeMap<RowKey, Commitment>,
    prior: BTreeMap<RowKey, Value>,
}

impl LaunchOrigins {
    pub(super) fn require<'a>(
        p: &'a ResearchPreparation,
        predecessor: &Value,
        charges: &mut LaunchCharges,
        links: &mut BTreeMap<u64, &'a Value>,
        required: &mut BTreeSet<u64>,
        budget: &mut super::discovery::Budget,
    ) -> Option<Self> {
        if p.history.control_origins.len() != 4 {
            return None;
        }
        for ((table, key), link) in &p.history.control_origins {
            budget.charge(table.len())?;
            budget.charge(key.len())?;
            budget.json(link)?;
        }
        let mut expected = BTreeMap::new();
        p.control_snapshots(predecessor, links, &mut expected, charges)?;
        p.source_origins(predecessor, links, &mut expected)?;
        let steps = [
            sequence(&p.approved.plan_commit)?,
            sequence(&p.approved.approval["lastCommit"])?,
            sequence(&p.reservation_commit)?,
            sequence(&p.history.allocation_intent)?,
            sequence(&p.allocation_commit)?,
        ];
        required.extend(steps);
        required.extend(expected.values().map(|row| row.seq));
        Some(Self {
            through: sequence(predecessor)?,
            steps,
            expected,
            prior: BTreeMap::new(),
        })
    }

    pub(super) fn check(
        &mut self,
        seq: u64,
        consecutive_from: u64,
        manifest: &Value,
        budget: &mut super::discovery::Budget,
    ) -> Option<()> {
        if seq > self.through {
            return Some(());
        }
        if self.steps.contains(&seq) && !manifest["claim"].is_null() {
            return None;
        }
        if seq == consecutive_from {
            self.prior.clear();
        }
        let changes = manifest["changes"].as_array()?;
        for change in changes {
            budget.json(&change["key"])?;
        }
        check_changes(&self.expected, seq, changes, &mut self.prior)
    }
}

impl SharedHistory {
    fn check_proofs(
        &self,
        workspace: &str,
        links: &BTreeMap<u64, &Value>,
        expected: &BTreeMap<RowKey, Commitment>,
    ) -> Option<()> {
        if links.len() != self.proofs.len() {
            return None;
        }
        // Compare before/after commitments when adjacent direct proofs
        // are present. Never infer continuity across a missing sequence.
        let mut previous = BTreeMap::new();
        let mut prior_seq = 0;
        for (seq, link) in links {
            if prior_seq != seq - 1 {
                previous.clear();
            }
            prior_seq = *seq;
            let m = decode(self.proofs.get(seq)?, 2 * 1024 * 1024).ok()?;
            check_manifest(&m, workspace, *seq, link, links)?;
            check_changes(expected, *seq, m["changes"].as_array()?, &mut previous)?;
        }
        Some(())
    }
}

impl RetainedBalance {
    // Workspace counters originate at initialization. Draft preparation and
    // root admission can create charged run preparation and control rows.
    fn can_insert(&self, key: &Value, seq: u64) -> bool {
        let zero = self.used == 0 && self.reserved == 0;
        if key["owner"]["kind"] == "workspace" {
            return seq == 1 && zero;
        }
        seq > 1
            && (zero
                || matches!(
                    key["resource"].as_str(),
                    Some("preparation-retained-bytes" | "child-control-retained-bytes")
                ))
    }

    pub(super) fn matches(&self, key: &Value, value: &Value) -> bool {
        let receipt = key["resource"] == "reporting-receipt-bytes";
        let (run, workspace) = match key["resource"].as_str() {
            Some("preparation-retained-bytes") => (8, 128),
            Some("report-retained-bytes") => (32, 256),
            Some("child-source-retained-bytes" | "child-control-retained-bytes") => (8, 64),
            Some("reporting-receipt-bytes") => (64, 256),
            Some("assignment-record-bytes" | "result-payload-bytes") => (128, 256),
            Some("evaluation-artifact-bytes") => (32, 64),
            Some("evaluation-artifact-read-bytes") => (64, 128),
            _ => return false,
        };
        let mib = if key["owner"]["kind"] == "run" {
            run
        } else {
            workspace
        };
        let aligned = if receipt {
            self.used.is_multiple_of(16_384) && self.reserved.is_multiple_of(16_384)
        } else {
            self.reserved == 0
        };
        aligned
            && self
                .used
                .checked_add(self.reserved)
                .is_some_and(|n| n <= mib * 1024 * 1024)
            && value
                == &json!({"used":self.used.to_string(),"reserved":self.reserved.to_string(),"lastCommit":self.last_commit})
    }
}

pub(super) fn sequence(link: &Value) -> Option<u64> {
    commit(link).ok()?;
    link["commitSequence"].as_str()?.parse().ok()
}

pub(super) fn add_link<'a>(
    links: &mut BTreeMap<u64, &'a Value>,
    predecessor: &Value,
    link: &'a Value,
) -> Option<u64> {
    let seq = sequence(link)?;
    if seq > sequence(predecessor)?
        || link["storageEpoch"] != predecessor["storageEpoch"]
        || links.insert(seq, link).is_some_and(|old| old != link)
    {
        return None;
    }
    Some(seq)
}

// These labels already belong to other operations. Ruling them out does
// not select an executable label for the offline research examples.
pub(super) fn reserved_kind(kind: &str) -> bool {
    kind.starts_with("child-source-")
        || kind.starts_with("root-draft-")
        || kind.starts_with("evaluation-")
        || matches!(
            kind,
            "research-source-attach" | "subject-preparation" | "hierarchy-storage-journal"
        )
}

// Resolve only the direct proofs. An unreferenced earlier proof may be gone.
// The owning command verifier remains responsible for the kind, claim and
// complete expected effect set. This join cannot qualify a command.
pub(super) fn check_manifest(
    m: &Value,
    workspace: &str,
    seq: u64,
    link: &Value,
    links: &BTreeMap<u64, &Value>,
) -> Option<()> {
    exact(m,"schemaVersion workspaceId storageEpoch commitSequence predecessor commandKind claim changes").ok()?;
    let kind = m["commandKind"].as_str()?;
    if m["schemaVersion"] != 7
        || m["workspaceId"] != workspace
        || m["storageEpoch"] != link["storageEpoch"]
        || m["commitSequence"] != link["commitSequence"]
        || kind.is_empty()
        || (kind == "initialize-store") != (seq == 1)
        || domain(CHANGE_DOMAIN, m).ok()? != link["changeDigest"].as_str()?
    {
        return None;
    }
    let prev = &m["predecessor"];
    if seq == 1 {
        return prev.is_null().then_some(());
    }
    (sequence(prev)? == seq - 1
        && prev["storageEpoch"] == link["storageEpoch"]
        && links.get(&(seq - 1)).is_none_or(|known| *known == prev))
    .then_some(())
}

impl Commitment {
    fn required_at(&self, seq: u64) -> bool {
        self.seq == seq
            || match &self.origin {
                Origin::Plan { approval, .. } => *approval == seq,
                Origin::Launch(steps) | Origin::Versions(steps) => steps.contains_key(&seq),
                _ => false,
            }
    }
}

fn check_changes(
    expected: &BTreeMap<RowKey, Commitment>,
    seq: u64,
    changes: &[Value],
    prior: &mut BTreeMap<RowKey, Value>,
) -> Option<()> {
    if changes.len() > 4096 {
        return None;
    }
    let mut previous = None;
    let mut remaining = expected.values().filter(|row| row.required_at(seq)).count();
    for change in changes {
        let (table, bytes) = super::proof::change_key(change)?;
        let ordered = (table.to_owned(), bytes);
        if previous.as_ref().is_some_and(|p| p >= &ordered) {
            return None;
        }
        let before = &change["beforeDigest"];
        if seq == 1 && !before.is_null() {
            return None;
        }
        if let Some(row) = expected.get(&ordered) {
            let after = &change["afterDigest"];
            if prior.get(&ordered).is_some_and(|known| known != before)
                || after.is_null()
                || row.seq < seq
            {
                return None;
            }
            match &row.origin {
                Origin::Plan {
                    approval,
                    reservation,
                    activated,
                } => {
                    if (seq == *approval && after != activated)
                        || (seq > *approval && seq <= *reservation)
                        || (seq >= *approval && before.is_null())
                    {
                        return None;
                    }
                }
                Origin::Launch(steps) => {
                    if steps.get(&seq) != Some(change) {
                        return None;
                    }
                }
                Origin::Versions(steps) => {
                    if let Some(required) = steps.get(&seq) {
                        if required != change {
                            return None;
                        }
                    } else if seq > *steps.first_key_value()?.0
                        && (table == "research_task_controls" || before.is_null())
                    {
                        // The task is exclusive to this launch. The shared run
                        // may advance elsewhere, but cannot be reinserted.
                        return None;
                    }
                }
                Origin::ImmutableInsert if row.seq != seq || !before.is_null() => return None,
                Origin::Mutable { can_insert: false } if row.seq == seq && before.is_null() => {
                    return None
                }
                _ => {}
            }
            if row.seq == seq && after != &row.digest {
                return None;
            }
            if row.required_at(seq) {
                remaining -= 1;
            }
            prior.insert(ordered.clone(), after.clone());
        }
        previous = Some(ordered);
    }
    (remaining == 0).then_some(())
}
