//! Synthetic owner projections. Fields inside owner-validated source bodies
//! are small stand-ins, not a writer for the source or registration codecs.
use super::*;
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const CREATED: &str = "2027-01-02T00:00:00Z";
pub const CAPTURED_EPOCH: uuid::Uuid = uuid::uuid!("a13705af-a66b-4012-ad67-559e75c71b38");

pub struct Packet {
    pub expected: Recipe,
    pub records: Records,
    pub header: Id,
}

pub fn bytes(value: &Value) -> Vec<u8> {
    canonical(value).unwrap()
}

pub fn parse(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap()
}

pub fn hash(domain: &str, value: &Value) -> Id {
    Id(Sha256::new()
        .chain_update(domain)
        .chain_update(b"\n")
        .chain_update(bytes(value))
        .finalize()
        .into())
}

fn hex_id(n: u8) -> String {
    hex::encode([n; 32])
}

fn predecessor() -> Value {
    json!({"storageEpoch":hex_id(31),"commitSequence":"14","changeDigest":hex_id(33)})
}

fn item(table: Table, key: &Value, before: Option<Value>, after: Value) -> Projection {
    Projection {
        table,
        key: bytes(key),
        before: before.as_ref().map(bytes),
        after: bytes(&after),
    }
}

pub fn ordinary() -> Value {
    json!({"databaseEpoch":"a13705af-a66b-4012-ad67-559e75c71b38",
        "createdAt":CREATED,"historyGeneration":"81"})
}

pub fn recipe(
    run: &str,
    parent: &str,
    child: &str,
    attachment: &str,
    initialized: bool,
    ordinary: &Value,
    edit_material: impl FnOnce(&mut Value),
) -> Recipe {
    let p = json!({"kind":"child","workspaceId":"workspace","runId":run,"planId":"plan",
        "planRevision":1,"taskId":"challenge","taskVersion":2,"reservationId":"reservation-1",
        "parentSessionId":parent,"childSessionId":child,"configurationId":"config",
        "configurationDigest":hex_id(12)});
    let task = json!({"workspaceId":"workspace","runId":run,"planId":"plan","planRevision":1,"taskId":"challenge"});
    let run_key = json!({"workspaceId":"workspace","runId":run});
    let source = json!({"schemaVersion":1,"assignmentIdentity":p,"attachmentId":attachment});
    let source_digest = hash("orkworks.one-file.one-file-assignment-source.v1", &source);
    let object = json!({"kind":"one-file-assignment-source","identity":p});
    let link = json!({"schemaVersion":1,"assignmentIdentity":p,"attachmentId":attachment,
        "assignmentSourceDigest":hex::encode(source_digest.0)});
    let auth = json!({"schemaVersion":1,"permit":{"sidecarGeneration":hex_id(4),"sequence":"8"},
        "intent":{"expectedCommit":predecessor(),"assignmentIdentity":p,
            "ordinary":ordinary,
            "producerSource":{"key":object,"digest":hex::encode(source_digest.0)},
            "attachment":{"childSessionId":child,"attachmentId":attachment}},
        "reads":{"origin":predecessor()}});
    let seal = hash("orkworks.one-file.authorization.v1", &auth);
    let wrap = |body: Value| json!({"schemaVersion":1,"body":body});
    let criteria = json!([
        {"id":"match","requirement":"required","description":"Verify the answer."},
        {"id":"evidence","requirement":"optional","description":"Explain the evidence."}
    ]);
    let rubric = json!({"id":"quality","version":1,"evaluatorRole":"review",
        "dimensions":[{"id":"source","description":"Use the named source."}]});
    // Construct this independently of the reader. Criteria are snapshotted
    // by stable ID. Only required criteria have initial outcomes.
    let sorted = json!([criteria[1], criteria[0]]);
    let mut material = json!({
        "schemaVersion":1,"assignmentIdentity":p,"accepted":{"kind":"none"},"overall":"unassessed",
        "criteriaSnapshotDigest":hex::encode(hash("orkworks.criteria-snapshot.v1", &sorted).0),
        "rubricSnapshotDigest":hex::encode(hash("orkworks.rubric-snapshot.v1", &rubric).0),
        "requiredFindings":[],
        "requiredOutcomes":[
            {"target":{"kind":"criterion","id":"match"},"disposition":"unassessed"},
            {"target":{"kind":"quality-dimension","id":"source"},"disposition":"unassessed"},
            {"target":{"kind":"rating"},"disposition":"unassessed"}
        ]
    });
    edit_material(&mut material);
    let summary = if initialized {
        json!({"subjectRevision":"1","admission":"initialized",
            "row":{"schemaVersion":1,"assignmentIdentity":p,"summaryRevision":"1","state":{"kind":"current","material":material}},
            "checkpoint":{"summaryRevision":"1","material":material}})
    } else {
        json!({"subjectRevision":"1","admission":"never-initialized","row":null,"checkpoint":null})
    };
    let summary_row_bytes = bytes(&summary["row"]).len() as u64;
    let mut changes = vec![
        item(
            Table::Lineage,
            &p,
            None,
            json!({"createdAt":CREATED,"linkage":link}),
        ),
        item(
            Table::Object,
            &object,
            None,
            json!({"body":source,"digest":hex::encode(source_digest.0)}),
        ),
        item(
            Table::Authorization,
            &p,
            None,
            json!({"body":auth,"digest":hex::encode(seal.0)}),
        ),
        item(
            Table::Attachment,
            &p["childSessionId"],
            None,
            wrap(json!({"schemaVersion":1,"assignmentIdentity":p,"attachmentId":attachment})),
        ),
        item(
            Table::Session,
            &task,
            None,
            wrap(json!({"schemaVersion":1,"task":task,"assignmentIdentity":p,
            "attachmentId":attachment,"sessionId":child,"state":"prepared","producerRevision":"1","runtime":null})),
        ),
        item(Table::Summary, &p, None, summary),
        item(
            Table::Run,
            &run_key,
            Some(wrap(json!({"runVersion":7}))),
            wrap(json!({"runVersion":8})),
        ),
        item(
            Table::Task,
            &task,
            Some(wrap(json!({"taskVersion":4}))),
            wrap(json!({"taskVersion":5})),
        ),
        item(
            Table::Launch,
            &task,
            Some(wrap(json!({"phase":"allocated","attachmentId":null}))),
            wrap(json!({"phase":"prepared","attachmentId":attachment})),
        ),
    ];
    let balance = |used: u64| json!({"used":used.to_string(),"reserved":"0"});
    let assignment = json!({"kind":"assignment","assignmentIdentity":p});
    for name in [
        "assignment-record-bytes",
        "evaluation-artifact-bytes",
        "evaluation-artifact-read-bytes",
        "reporting-receipt-bytes",
        "result-payload-bytes",
    ] {
        changes.push(item(
            Table::Quota,
            &json!({"owner":assignment,"resource":name}),
            None,
            balance(0),
        ));
    }
    let workspace = json!({"kind":"workspace","workspaceId":"workspace"});
    // Independently measure the serialized fixture. Replacement keys
    // cancel. Newly inserted objects and controls also consume their key.
    let mut source_total = 12000;
    let mut control_total = 12000;
    for item in &changes {
        let total = match item.table {
            Table::Lineage | Table::Object | Table::Attachment | Table::Authorization => {
                &mut source_total
            }
            Table::Session | Table::Run | Table::Task | Table::Launch => &mut control_total,
            _ => continue,
        };
        *total += item.after.len();
        if let Some(old) = &item.before {
            *total -= old.len();
        } else {
            *total += item.key.len();
        }
    }
    for owner in [
        &workspace,
        &json!({"kind":"run","workspaceId":"workspace","runId":run}),
    ] {
        for (name, total) in [
            ("child-source-retained-bytes", source_total),
            ("child-control-retained-bytes", control_total),
        ] {
            changes.push(item(
                Table::Quota,
                &json!({"owner":owner,"resource":name}),
                Some(balance(12000)),
                balance(total as u64),
            ));
        }
    }
    if initialized {
        for (name, delta) in [
            ("summary-row-count", 1),
            ("summary-row-bytes", summary_row_bytes),
            ("summary-lineage-bytes", bytes(&material).len() as u64),
        ] {
            changes.push(item(
                Table::Quota,
                &json!({"owner":workspace,"resource":name}),
                Some(balance(1)),
                balance(1 + delta),
            ));
        }
    }
    Recipe {
        assignment: bytes(&p),
        criteria: bytes(&criteria),
        rubric: bytes(&rubric),
        created_at: CREATED.into(),
        attachment_id: attachment.into(),
        source_digest,
        changes,
    }
}

// Build the supplied record side without going through the verifier. Tests
// can rewrite this history and update every outer link, leaving the original
// request and its independent preimages alone.
impl Packet {
    pub fn new(expected: Recipe, mut observed: Recipe) -> Self {
        observed
            .changes
            .sort_by(|a, b| (a.table.name(), &a.key).cmp(&(b.table.name(), &b.key)));
        let changes: Vec<_> = observed.changes.iter().map(|item| {
            let key = parse(&item.key);
            let row_digest = |raw: &[u8]| hex::encode(hash("orkworks.hierarchy-storage-row.v8",
                &json!({"table":item.table.name(),"key":key,"body":parse(raw)})).0);
            json!({"table":item.table.name(),"key":key,
                "beforeDigest":item.before.as_deref().map(row_digest),"afterDigest":row_digest(&item.after)})
        }).collect();
        let manifest = json!({"schemaVersion":8,"workspaceId":"workspace","storageEpoch":hex_id(31),
            "commitSequence":"15","predecessor":predecessor(),"commandKind":"one-file-source-attach-v1",
            "claim":null,"changes":changes});
        let rows = observed
            .changes
            .into_iter()
            .map(|c| Record {
                table: c.table,
                key: c.key,
                value: c.after,
            })
            .collect();
        let mut packet = Self {
            expected,
            records: Records {
                manifest: vec![],
                commit: vec![],
                rows,
            },
            header: Id([0; 32]),
        };
        packet.reseal(&manifest);
        packet
    }

    pub fn reseal(&mut self, manifest: &Value) {
        self.header = hash("orkworks.hierarchy-storage-change.v8", manifest);
        let c = json!({"storageEpoch":hex_id(31),"commitSequence":"15","changeDigest":hex::encode(self.header.0)});
        self.records.manifest = bytes(manifest);
        self.records.commit = bytes(&c);
        for row in &mut self.records.rows {
            let mut wrapped = parse(&row.value);
            if row.table == Table::Lineage {
                wrapped["linkage"]["preparationCommit"] = c.clone();
            } else {
                wrapped["lastCommit"] = c.clone();
                if row.table == Table::Summary && !wrapped["checkpoint"].is_null() {
                    wrapped["checkpoint"]["applied"] = c.clone();
                }
            }
            row.value = bytes(&wrapped);
        }
    }

    pub fn proof(&self, retained_at: Pair) -> Proof<'_> {
        Proof {
            retained_at,
            expected: &self.expected,
            original: &self.records,
        }
    }
}
