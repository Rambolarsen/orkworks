//! Independent research initialization and root-summary examples. The
//! published roots use the same criteria and rubric as the producer.
use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::prepared::SummaryUsage;
use std::{collections::HashMap, sync::OnceLock};

const CONTROL: &str = "child-control-retained-bytes";
const REPORT: &str = "report-retained-bytes";
const SUMMARY: [&str; 3] = [
    "summary-row-count",
    "summary-row-bytes",
    "summary-lineage-bytes",
];

fn catalog() -> &'static Value {
    static CATALOG: OnceLock<Value> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/validation/research-initialization-components.json"
        )))
        .unwrap()
    })
}

fn summary(identity: &Value) -> Value {
    let mut body = roots::example_row("target-admitted", "summary_state", custody::owners::PEER);
    body.as_object_mut().unwrap().remove("lastCommit");
    body["checkpoint"]
        .as_object_mut()
        .unwrap()
        .remove("applied");
    body["row"]["assignmentIdentity"] = identity.clone();
    body["row"]["state"]["material"]["assignmentIdentity"] = identity.clone();
    body["checkpoint"]["material"]["assignmentIdentity"] = identity.clone();
    body
}

fn peer_controls(seed: &Row, source: &Value, selector: &Value) -> [Row; 2] {
    let mut run = catalog()["admissions"][0]["initialControl"]["value"].clone();
    run.as_object_mut().unwrap().remove("lastCommit");
    for field in [
        "workspaceId",
        "runId",
        "parentSessionId",
        "runDefinitionDigest",
        "bootstrapConfigurationDigest",
        "repositoryBindingDigest",
        "sourceWorktreeBindingDigest",
    ] {
        run["body"][field] = source["runDefinition"][field].clone();
    }
    let input = &mut run["body"]["currentInput"];
    input["runId"] = seed.key["runId"].clone();
    input["inputDigest"] = seed.committed["state"]["inputDigest"].clone();
    let mut lifecycle = selector["value"].clone();
    lifecycle["body"]["run"] = seed.key.clone();
    [
        ("research_run_controls", run),
        ("research_lifecycle_state", lifecycle),
    ]
    .map(|(table, committed)| Row {
        table,
        key: seed.key.clone(),
        run: seed.key.clone(),
        committed,
    })
}

#[derive(Default)]
pub(super) struct History {
    pub(super) before: BTreeMap<u64, AdmissionBefore>,
    pub(super) stored: HashMap<(&'static str, Value), (u64, Value)>,
    steps: BTreeMap<u64, Vec<Value>>,
    control: u64,
    pub(super) prior_peer_controls: u64,
    summary: [u64; 3],
    child_before: Option<[u64; 3]>,
}

impl History {
    pub(super) fn new(
        runs: &[(u64, Row)],
        roots: &[roots::Root],
        selector: &Value,
        rows: &mut Vec<Row>,
    ) -> Self {
        let mut h = Self::default();
        for row in catalog()["workspaceInitialization"].as_array().unwrap() {
            let key = &row["key"];
            let resource = key["resource"].as_str().unwrap();
            // The draft and publication fixtures supply the other four.
            if !matches!(
                resource,
                CONTROL | REPORT | "preparation-retained-bytes" | "preparation-run-count"
            ) {
                let mut body = row["value"].clone();
                body.as_object_mut().unwrap().remove("lastCommit");
                h.store(1, "quota_usage", key, body);
            }
        }
        let mut ordered: Vec<_> = runs.iter().zip(roots).collect();
        ordered.sort_by_key(|((at, _), _)| *at);
        for ((at, seed), root) in ordered {
            if root.pending {
                continue;
            }
            let local = seed.key == selector["key"];
            let size = if local {
                1190 + 388
            } else {
                let controls = peer_controls(seed, &root.source, selector);
                let size = controls.iter().map(retained_tests::size).sum();
                for row in controls {
                    h.store(*at, row.table, &row.key, row.committed.clone());
                    rows.push(row);
                }
                size
            };
            if let Some(usage) = root.summary_before {
                // A peer admitted after a gap can encounter an already
                // populated workspace. Give the counters their own origin.
                h.set_summary(EARLY, usage);
            }
            if *at > ATTACH {
                h.child_summary();
                h.control = 15500 + h.prior_peer_controls;
            }
            let [count, row_bytes, lineage_bytes] = h.summary;
            h.before.insert(
                *at,
                AdmissionBefore {
                    run: seed.key.clone(),
                    workspace_control: h.control,
                    summary: SummaryUsage {
                        predecessor: Value::Null,
                        count,
                        row_bytes,
                        lineage_bytes,
                    },
                },
            );
            let identity = &root.source["receipt"]["rootAssignmentIdentity"];
            for row in catalog()["admissions"][0]["newResourceRows"]
                .as_array()
                .unwrap()
            {
                let mut key = row["key"].clone();
                let mut body = row["value"].clone();
                body.as_object_mut().unwrap().remove("lastCommit");
                if key["owner"]["kind"] == "assignment" {
                    key["owner"]["assignmentIdentity"] = identity.clone();
                } else {
                    if local && matches!(key["resource"].as_str().unwrap(), CONTROL | REPORT) {
                        continue;
                    }
                    key["owner"]["runId"] = seed.key["runId"].clone();
                    if key["resource"] == CONTROL {
                        body["used"] = json!(size.to_string());
                    }
                }
                h.store(*at, "quota_usage", &key, body);
            }
            // Two negative cases admit at H itself. The charge fixture
            // already writes the combined workspace balance at H.
            if *at != H {
                h.replace(*at, CONTROL, h.control, h.control + size);
            }
            h.control += size;
            if local {
                // The parent attachment precedes all peer admissions.
                // The runtime adds 936 bytes and the control grows by 400.
                h.control += 1336;
            } else if *at < PLAN {
                h.prior_peer_controls += size;
                if let Some((_, parent)) = root.parents.iter().find(|(n, _)| *n == PEER_START) {
                    let extra = retained_tests::size(&roots::Root::peer_runtime(&seed.key, parent));
                    h.replace(PEER_START, CONTROL, h.control, h.control + extra);
                    h.control += extra;
                    h.prior_peer_controls += extra;
                    let key = json!({"owner":{"kind":"run","workspaceId":seed.key["workspaceId"],"runId":seed.key["runId"]},"resource":CONTROL});
                    h.replace_usage(PEER_START, key, size, size + extra);
                }
            }
            let mut body = summary(identity);
            let row = canonical(&body["row"]).unwrap().len() as u64;
            let lineage = canonical(&body["checkpoint"]["material"]).unwrap().len() as u64;
            if count < 4096
                && row_bytes + row <= 268_435_456
                && lineage_bytes + lineage <= 67_108_864
            {
                h.set_summary(*at, [count + 1, row_bytes + row, lineage_bytes + lineage]);
            } else {
                body = json!({"subjectRevision":"1","admission":"never-initialized","row":null,"checkpoint":null});
            }
            h.store(*at, "summary_state", identity, body);
        }
        h.child_summary();
        // A later collection or parent attachment also grows the peer's
        // control balance. The workspace fixture separately measures both runs.
        let key = json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},
            "resource":CONTROL});
        if let Some((_, body)) = h.stored.get(&("quota_usage", key.clone())) {
            let old = body["used"].as_str().unwrap().parse::<u64>().unwrap();
            let total = rows
                .iter()
                .filter(|row| {
                    row.run["runId"] == custody::owners::PEER
                        && matches!(
                            row.table,
                            "research_run_controls"
                                | "research_lifecycle_state"
                                | "research_runtime_attachments"
                                | "research_collections"
                        )
                })
                .map(retained_tests::size)
                .sum::<u64>();
            if old != total {
                h.replace_usage(H, key, old, total);
            }
        }
        h
    }

    // Independent material and sizes from research-authorization-components.
    // A later root sees the child's charge if and only if the summary fit.
    fn child_summary(&mut self) {
        if self.child_before.is_some() {
            return;
        }
        self.child_before = Some(self.summary);
        let (prefix, _) = vectors();
        let id = &prefix["chain"]["assignment"]["assignmentIdentity"];
        let [count, rows, lineage] = self.summary;
        let body = if count < 4096 && rows + 1485 <= 268_435_456 && lineage + 955 <= 67_108_864 {
            let material = json!({
                "schemaVersion":1,"assignmentIdentity":id,"accepted":{"kind":"none"},
                "criteriaSnapshotDigest":"63aac4ac7db337c6b11fc8e93160eebbc84f93397e2bcfedf06a22e75aa49ad7",
                "rubricSnapshotDigest":"558e8a4028f0f03077426949895a71b7cdfb4d38b32227d790fa9f4b6ba1ff59",
                "overall":"unassessed","requiredFindings":[],"requiredOutcomes":[
                    {"target":{"kind":"criterion","id":"C1"},"disposition":"unassessed"},
                    {"target":{"kind":"quality-dimension","id":"correctness"},"disposition":"unassessed"},
                    {"target":{"kind":"rating"},"disposition":"unassessed"}
                ]
            });
            let row = json!({"schemaVersion":1,"assignmentIdentity":id,"summaryRevision":"1",
                "state":{"kind":"current","material":material}});
            assert_eq!(canonical(&row).unwrap().len(), 1485);
            assert_eq!(canonical(&material).unwrap().len(), 955);
            self.set_summary(ATTACH, [count + 1, rows + 1485, lineage + 955]);
            json!({"subjectRevision":"1","admission":"initialized","row":row,
                "checkpoint":{"summaryRevision":"1","material":material}})
        } else {
            json!({"subjectRevision":"1","admission":"never-initialized","row":null,"checkpoint":null})
        };
        self.store(ATTACH, "summary_state", id, body);
        for resource in [
            "assignment-record-bytes",
            "evaluation-artifact-bytes",
            "evaluation-artifact-read-bytes",
            "reporting-receipt-bytes",
            "result-payload-bytes",
        ] {
            let key =
                json!({"owner":{"kind":"assignment","assignmentIdentity":id},"resource":resource});
            self.store(
                ATTACH,
                "quota_usage",
                &key,
                json!({"used":"0","reserved":"0"}),
            );
        }
    }

    pub(super) fn summary_at_attachment(&self, predecessor: Value) -> SummaryUsage {
        let [count, row_bytes, lineage_bytes] = self.child_before.unwrap();
        SummaryUsage {
            predecessor,
            count,
            row_bytes,
            lineage_bytes,
        }
    }

    fn store(&mut self, at: u64, table: &'static str, key: &Value, body: Value) {
        let change = insert(&json!({"table":table, "key":key,"value":body}));
        self.steps.entry(at).or_default().push(change);
        self.stored.insert((table, key.clone()), (at, body));
    }

    fn replace(&mut self, at: u64, resource: &str, old: u64, next: u64) {
        let key =
            json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},"resource":resource});
        self.replace_usage(at, key, old, next);
    }

    pub(super) fn replace_usage(&mut self, at: u64, key: Value, old: u64, next: u64) {
        let body = |n: u64| json!({"used":n.to_string(),"reserved":"0"});
        let effect = |n| insert(&json!({"table":"quota_usage","key":key,"value":body(n)}));
        let mut change = effect(next);
        change["beforeDigest"] = effect(old)["afterDigest"].take();
        self.steps.entry(at).or_default().push(change);
        if key["resource"] != CONTROL || key["owner"]["kind"] == "run" {
            self.stored.insert(("quota_usage", key), (at, body(next)));
        }
    }

    // Use the object keys from the fixture's write schedule and measure only
    // source bodies. Heads and provenance links have no record charge.
    pub(super) fn record_charges(&mut self, rows: &[Row], writes: &BTreeMap<u64, Vec<Value>>) {
        for (&seq, changes) in writes {
            let mut deltas = HashMap::new();
            for c in changes.iter().filter(|c| c["table"] == "objects") {
                let key = &c["key"];
                if !matches!(
                    key["kind"].as_str(),
                    Some(
                        "assignment-result-candidate"
                            | "assignment-result"
                            | "assignment-evaluation"
                    )
                ) {
                    continue;
                }
                // Some negative examples deliberately omit the body.
                let Some(row) = rows.iter().find(|r| r.table == "objects" && r.key == *key) else {
                    continue;
                };
                let subject = &key["identity"]["assignmentIdentity"];
                let size = serde_json::to_vec(&row.committed["body"]).unwrap().len() as u64;
                for owner in [
                    json!({"kind":"assignment","assignmentIdentity":subject}),
                    json!({"kind":"run","workspaceId":subject["workspaceId"],"runId":subject["runId"]}),
                    json!({"kind":"workspace","workspaceId":subject["workspaceId"]}),
                ] {
                    *deltas.entry(owner).or_insert(0u64) += size;
                }
            }
            for (owner, amount) in deltas {
                let key = json!({"owner":owner,"resource":"assignment-record-bytes"});
                let Some((_, body)) = self.stored.get(&("quota_usage", key.clone())) else {
                    continue;
                };
                let before = body["used"].as_str().unwrap().parse::<u64>().unwrap();
                self.replace_usage(seq, key, before, before + amount);
            }
        }
    }

    fn set_summary(&mut self, at: u64, next: [u64; 3]) {
        for (i, resource) in SUMMARY.iter().enumerate() {
            if next[i] != self.summary[i] {
                self.replace(at, resource, self.summary[i], next[i]);
            }
        }
        self.summary = next;
    }

    pub(super) fn apply(&self, seq: u64, m: &mut Value) {
        let changes = m["changes"].as_array_mut().unwrap();
        if let Some(effects) = self.steps.get(&seq) {
            changes.extend_from_slice(effects);
        }
    }

    pub(super) fn bind(&mut self, proofs: &BTreeMap<u64, Vec<u8>>) {
        for (seq, before) in &mut self.before {
            let m: Value = serde_json::from_slice(&proofs[seq]).unwrap();
            before.summary.predecessor = m["predecessor"].clone();
        }
    }
}
