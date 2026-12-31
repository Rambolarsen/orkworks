//! Build draft effects from the independent published examples. At each
//! transition, count the entire retained set again, including equal bytes.
use super::{roots::Root, *};
use std::collections::HashMap;

pub(super) fn link(bytes: &[u8]) -> Value {
    let m: Value = serde_json::from_slice(bytes).unwrap();
    json!({"storageEpoch":m["storageEpoch"],"commitSequence":m["commitSequence"],
        "changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()})
}

#[derive(Default)]
pub(super) struct History {
    pub(super) steps: BTreeMap<u64, Vec<Value>>,
    pub(super) origins: HashMap<Value, u64>,
    pub(super) balances: HashMap<Value, (u64, Value)>,
}

const BYTES: &str = "preparation-retained-bytes";
const COUNT: &str = "preparation-run-count";

impl History {
    pub(super) fn new(runs: &[(u64, Row)], sources: &[Root]) -> Self {
        let mut history = Self::default();
        let mut sizes = BTreeMap::new();
        for ((at, seed), root) in runs.iter().zip(sources) {
            let pending = root.pending_row();
            let run = pending.run.clone();
            let retained: u64 = root.artifacts.iter().map(retained_tests::size).sum();
            let prepare = history.steps.entry(root.draft_at).or_default();
            prepare.push(roots::effect(&pending));
            prepare.extend(root.artifacts.iter().map(roots::effect));
            history.origins.insert(run.clone(), root.draft_at);
            sizes.insert(
                root.draft_at,
                (run.clone(), retained + retained_tests::size(&pending)),
            );
            if root.pending {
                continue;
            }
            history
                .steps
                .entry(*at)
                .or_default()
                .extend(root.admission(seed));
            let base =
                retained + retained_tests::size(seed) + retained_tests::size(&root.source_row());
            for seq in std::iter::once(*at).chain(root.parents.iter().map(|(seq, _)| *seq)) {
                let parent = root.parent_at(&run, seq);
                sizes.insert(seq, (run.clone(), base + retained_tests::size(&parent)));
                if let Some(change) = root.replacement(seq) {
                    history.steps.entry(seq).or_default().push(change);
                }
            }
        }
        let workspace = json!({"kind":"workspace","workspaceId":"workspace-1"});
        history.set(1, &workspace, COUNT, 0);
        history.set(1, &workspace, BYTES, 0);
        let mut current = HashMap::new();
        for (seq, (run, size)) in sizes {
            let owner = json!({"kind":"run","workspaceId":run["workspaceId"],"runId":run["runId"]});
            current.insert(run, size);
            history.set(seq, &owner, BYTES, size);
            history.set(seq, &workspace, COUNT, current.len() as u64);
            history.set(seq, &workspace, BYTES, current.values().sum());
        }
        history
    }

    fn set(&mut self, seq: u64, owner: &Value, resource: &str, used: u64) {
        let key = json!({"owner":owner,"resource":resource});
        let value = json!({"used":used.to_string(),"reserved":"0"});
        let digest = |body: &Value| insert(&json!({"table":"quota_usage","key":key,"value":body}));
        let mut change = digest(&value);
        if let Some((_, old)) = self.balances.get(&key) {
            if old == &value {
                return;
            }
            change["beforeDigest"] = digest(old)["afterDigest"].take();
        }
        self.steps.entry(seq).or_default().push(change);
        self.balances.insert(key, (seq, value));
    }

    pub(super) fn apply(&self, seq: u64, m: &mut Value) {
        if let Some(changes) = self.steps.get(&seq) {
            if let Some(change) = changes.iter().find(|v| v["table"] == "root_drafts") {
                m["commandKind"] = if change["beforeDigest"].is_null() {
                    json!("root-draft-prepare")
                } else {
                    json!("subject-preparation")
                };
            }
            m["changes"]
                .as_array_mut()
                .unwrap()
                .extend_from_slice(changes);
        }
        if seq == 1 {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .sort_by_cached_key(|v| canonical(&v["key"]).unwrap());
        }
    }

    pub(super) fn usage(&self, run: &Value) -> Pool {
        let mut pool = Pool::default();
        for (key, (_, value)) in &self.balances {
            if key["resource"] == BYTES {
                let used = value["used"].as_str().unwrap().parse().unwrap();
                if key["owner"]["kind"] == "workspace" {
                    pool.workspace = used;
                } else if key["owner"]["runId"] == run["runId"] {
                    pool.run = used;
                }
            }
        }
        pool
    }
}
