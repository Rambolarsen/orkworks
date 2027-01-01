//! Close the eight original launch proofs around the separately checked
//! attachment. Each operation has its own direct link. Unrelated sequence
//! numbers remain outside this check, even between two required steps.
use super::super::super::ledger::{reserved_kind, sequence};
use super::{BTreeMap, CustodyRow, ResearchPreparation, Value};

pub(super) struct Command<'a> {
    local: usize,
    // Other keys already validated by the immutable history and launch
    // ledger. Borrow the original identities, never the presented proof.
    other: Vec<(&'static str, &'a Value)>,
}

pub(super) fn commands<'a>(
    p: &'a ResearchPreparation,
    parent: &'a CustodyRow,
    pending: u64,
    started: &'a CustodyRow,
    local: &BTreeMap<u64, Vec<Value>>,
) -> Option<BTreeMap<u64, Command<'a>>> {
    let controls = &p.authorization["body"]["intent"]["controls"];
    let transition = [
        ("research_run_controls", &controls["run"]["key"]),
        ("research_task_controls", &controls["task"]["key"]),
        ("research_launch_controls", &controls["launch"]["key"]),
    ];
    let mut allocation = transition.to_vec();
    allocation.push(("research_allocations", &p.allocation_key));
    // Root replay supplies the attachment, the run and both pairs of
    // charges. The immutable history independently owns the runtime.
    let mut steps = BTreeMap::from([(
        sequence(&parent.origin)?,
        Command {
            local: 6,
            other: vec![(parent.table, &parent.key)],
        },
    )]);
    for (at, other) in [
        (sequence(&p.approved.plan_commit)?, vec![]),
        (
            sequence(&p.approved.approval["lastCommit"])?,
            vec![("research_plan_approvals", &p.approved.key)],
        ),
        (sequence(&p.reservation_commit)?, transition.to_vec()),
        (sequence(&p.history.allocation_intent)?, transition.to_vec()),
        (sequence(&p.allocation_commit)?, allocation),
        (pending, vec![]),
        (
            sequence(&started.origin)?,
            vec![(started.table, &started.key)],
        ),
    ] {
        let command = Command {
            local: local.get(&at).map_or(0, Vec::len),
            other,
        };
        if steps.insert(at, command).is_some() {
            return None;
        }
    }
    Some(steps)
}

impl Command<'_> {
    pub(super) fn check(mut self, local: &[Value], manifest: &Value) -> Option<()> {
        let kind = manifest["commandKind"].as_str()?;
        if kind == "report-publication" || reserved_kind(kind) {
            return None;
        }
        let changes = manifest["changes"].as_array()?;
        // Every local commitment must still match in the main proof pass.
        if local.len() != self.local || changes.len() != local.len() + self.other.len() {
            return None;
        }
        for change in changes {
            if local.contains(change) {
                continue;
            }
            let i = self
                .other
                .iter()
                .position(|(table, key)| change["table"] == *table && change["key"] == **key)?;
            self.other.swap_remove(i);
        }
        self.other.is_empty().then_some(())
    }
}
