//! Preparation charges follow physical ownership. A retained source
//! replaces its draft without moving or recharging the artifact rows.
use super::{insertion, sequence, BTreeMap, Budget, Charge, CustodyRow, Expected, HashMap, Value};
use serde_json::json;

const BYTES: &str = "preparation-retained-bytes";
const COUNT: &str = "preparation-run-count";

pub(super) enum Operation {
    Prepare,
    Admit,
    Attach,
}

struct Step<'a> {
    run: &'a str,
    link: &'a Value,
    operation: Operation,
    charge: Charge,
}

#[derive(Default)]
pub(super) struct History<'a> {
    steps: BTreeMap<u64, Step<'a>>,
    stored: HashMap<&'a Value, &'a CustodyRow>,
}

impl<'a> History<'a> {
    pub(super) fn record(
        &mut self,
        run: &'a str,
        link: &'a Value,
        operation: Operation,
        charge: Charge,
    ) -> Option<()> {
        let step = Step {
            run,
            link,
            operation,
            charge,
        };
        self.steps
            .insert(sequence(link)?, step)
            .is_none()
            .then_some(())
    }

    pub(super) fn retain(&mut self, row: &'a CustodyRow) -> Option<()> {
        self.stored.insert(&row.key, row).is_none().then_some(())
    }

    pub(super) fn check(
        mut self,
        workspace: &Value,
        expected: &mut Expected,
        initialized: bool,
        budget: &mut Budget,
    ) -> Option<()> {
        let owner = json!({"kind":"workspace", "workspaceId":workspace});
        let bytes = json!({"owner":owner, "resource":BYTES});
        let count = json!({"owner":owner, "resource":COUNT});
        if initialized {
            for key in [&bytes, &count] {
                expected.entry(1).or_default().push(counter(key, 0)?);
            }
        }

        let mut latest = HashMap::new();
        let mut runs = HashMap::new();
        let mut pending = None;
        let mut total = 0;
        for (seq, step) in self.steps {
            let changes = expected.entry(seq).or_default();
            let prior = runs.get(step.run).copied();
            match step.operation {
                Operation::Prepare => {
                    if pending.replace(step.run).is_some() || prior.is_some() || runs.len() >= 32 {
                        return None;
                    }
                    let n = runs.len() as u64;
                    update(
                        &count,
                        Some(n),
                        n + 1,
                        step.link,
                        &mut latest,
                        changes,
                        budget,
                    )?;
                }
                Operation::Admit => {
                    if pending.take() != Some(step.run) {
                        return None;
                    }
                }
                Operation::Attach => {
                    if prior.is_none() || pending == Some(step.run) {
                        return None;
                    }
                }
            }
            let run = json!({"owner":{"kind":"run","workspaceId":workspace,"runId":step.run},"resource":BYTES});
            let used = step
                .charge
                .apply(prior.unwrap_or_default(), 8 * 1024 * 1024)?;
            let combined = step.charge.apply(total, 128 * 1024 * 1024)?;
            update(&run, prior, used, step.link, &mut latest, changes, budget)?;
            update(
                &bytes,
                Some(total),
                combined,
                step.link,
                &mut latest,
                changes,
                budget,
            )?;
            runs.insert(step.run, used);
            total = combined;
        }

        // No delta means no write. In particular, resuming with two new
        // generation digests of equal length keeps the earlier counter link.
        for (key, (used, link)) in latest {
            let stored = self.stored.remove(&key)?;
            if stored.origin != *link || stored.committed != counters(used) {
                return None;
            }
        }
        self.stored.is_empty().then_some(())
    }
}

fn counters(used: u64) -> Value {
    json!({"used":used.to_string(), "reserved":"0"})
}

fn counter(key: &Value, used: u64) -> Option<Value> {
    insertion("quota_usage", key, counters(used))
}

fn update<'a>(
    key: &Value,
    old: Option<u64>,
    used: u64,
    link: &'a Value,
    latest: &mut HashMap<Value, (u64, &'a Value)>,
    changes: &mut Vec<Value>,
    budget: &mut Budget,
) -> Option<()> {
    if old != Some(used) {
        let mut effect = counter(key, used)?;
        if let Some(before) = old {
            effect["beforeDigest"] = counter(key, before)?["afterDigest"].take();
        }
        budget.json(&effect)?;
        changes.push(effect);
        latest.insert(key.clone(), (used, link));
    }
    Some(())
}
