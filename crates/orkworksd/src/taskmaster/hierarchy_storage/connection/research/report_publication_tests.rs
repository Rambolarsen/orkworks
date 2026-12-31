use super::super::super::super::super::super::{
    accounting::RetainedUsage,
    first_report_codec::{
        publication::{check_scope, custody::Custody, Publication},
        registry::{ControlInputs, RegistryProof},
        Binding,
    },
    retained::Retained,
};
use super::*;

#[path = "report_custody_tests.rs"]
mod custody;
#[path = "report_origin_tests.rs"]
mod origins;
#[path = "report_physical_tests.rs"]
mod physical;

// Independently measured from the two checked-in component vectors. These
// are canonical keys plus committed bodies, excluding only outer lastCommit.
const REPORT_BYTES: u64 = 1554 + 483 + 745;

struct Example {
    custody: Custody,
    origins: Vec<(Value, Value)>,
    report_rows: ReportRows,
    initializer: Vec<u8>,
    local: Packet,
    object: Value,
    retained: Retained,
    before: RetainedUsage,
    after: RetainedUsage,
}

fn example(rows: Vec<Row>, alter: impl Fn(&mut Value)) -> Example {
    with_proofs(rows, |seq, m| {
        if seq == 12 {
            alter(m);
        }
    })
}

fn with_proofs(rows: Vec<Row>, mutate: impl Fn(u64, &mut Value)) -> Example {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let source = &prefix["reportAssumption"]["source"];
    let mut object = json!({"table":"objects",
        "key":{"kind":"research-report","identity":source["reportIdentity"]},
        "value":{"body":registry["request"]["report"],"digest":source["contentDigest"]}});
    let charges::Publication {
        origins,
        report_rows,
        initializer,
        packet: local,
        retained,
        before,
        after,
        ..
    } = charges::with_rows(rows, None, mutate);
    assert_eq!(after.report.run - before.report.run, REPORT_BYTES);
    assert_eq!(
        after.report.workspace - before.report.workspace,
        REPORT_BYTES
    );
    let h = &local.prior["objects"].owners[0].view;
    object["value"]["lastCommit"] = after.predecessor.clone();
    let request = &registry["request"];
    let profiles = retained.rows[0].entries.iter()
        .filter(|r| r.table == "objects" && r.key["kind"] == "research-report")
        .map(|row| {
            let id = &row.key["identity"];
            let mut stream = request["stream"].clone();
            for field in ["runId", "reservationId"] {
                stream[field] = id[field].clone();
            }
            (id.clone(), json!({"stream":stream,
                "lineage":{"sidecarGeneration":id["sidecarGeneration"],"launchGeneration":id["launchGeneration"]},
                "questionIds":request["report"]["questionIds"],"captures":[]}))
        }).collect();
    Example {
        custody: Custody {
            profiles: capture(h, profiles),
            forward: capture(h, vec![]),
            reverse: capture(h, vec![]),
        },
        origins,
        report_rows,
        initializer,
        retained,
        before,
        after,
        object,
        local,
    }
}

impl Example {
    fn read_at(
        &self,
        snapshot: &rusqlite::Transaction<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        let p = &self.local;
        let registry = &p.rows["registry"];
        let r = &registry["request"];
        let stored = StoredReport {
            descriptor: &canonical(&r["report"]).unwrap(),
            head_key: &canonical(&registry["headRow"]["key"]).unwrap(),
            head: &canonical(&registry["headRow"]["value"]).unwrap(),
            receipt_key: &canonical(&registry["receiptRow"]["key"]).unwrap(),
            receipt: &canonical(&registry["receiptRow"]["value"]).unwrap(),
        };
        let proof = RegistryProof {
            retained: &self.retained,
            object_key: &canonical(&self.object["key"]).unwrap(),
            object_value: &canonical(&self.object["value"]).unwrap(),
            manifest: p.proofs.get(&12)?,
            before: &self.before,
            after: &self.after,
        };
        let profile = json!({"stream":r["stream"],
            "lineage":{"sidecarGeneration":p.rows["child"]["sidecarGeneration"],
                "launchGeneration":p.rows["child"]["launchGeneration"]},
            "questionIds":r["report"]["questionIds"],"captures":[]});
        let mut manifests = p.proofs.clone();
        if !self.initializer.is_empty() {
            manifests.insert(1, self.initializer.clone());
        }
        let local = ControlInputs {
            preparation: &p.p,
            consumers: &p.consumers,
            selection: selected(&p.rows),
            evidence: Evidence {
                history: &p.history,
                prior: &p.prior,
                view: &p.view,
                manifests: &manifests,
            },
            balances: &self.origins,
            report_rows: &self.report_rows,
        };
        Publication {
            custody: &self.custody,
            registry: proof,
            stored,
            profile: &profile,
            task_version: 7,
        }
        .verify(snapshot, &local, budget)
    }
}

fn prior(table: &'static str, key: Value) -> Row {
    let run = report_keys()[1].1.clone();
    Row {
        table,
        key,
        run: json!({"workspaceId":run["workspaceId"],"runId":run["runId"]}),
        committed: json!({"schemaVersion":1,"value":table}),
    }
}

#[test]
fn a_verified_report_cannot_hide_an_extra_control_byte() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    e.after.control.run += 1;
    e.after.control.workspace += 1;
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn complete_custody_still_requires_the_original_quota_rows_and_proofs() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let row = e.origins.pop().unwrap();
    assert!(e.read(&mut Budget::new()).is_none());
    e.origins.push(row);
    assert!(e.read(&mut Budget::new()).is_some());
    e.initializer.clear();
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn balances_for_an_earlier_report_defeat_an_empty_stream_lookup() {
    assert!(example(vec![], |_| {}).read(&mut Budget::new()).is_some());
    // Same stream, different report ID, generations and version. The object
    // cannot collide with the exact insertion key checked by the registry.
    let (table, key) = report_keys()[0].clone();
    let e = example(vec![prior(table, key)], |_| {});
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_valid_descriptor_must_also_match_the_approved_scope() {
    use crate::taskmaster::child_sources::reports;
    let (prefix, registry) = vectors();
    let scope = &prefix["chain"]["startup"]["scope"];
    let request = &registry["registryComponents"]["request"];
    for case in 0..4 {
        let mut report = request["report"].clone();
        let mut reference = scope["excerpts"][0]["reference"].clone();
        if case == 1 {
            report["questionIds"] = json!(["q-a"]);
        }
        if case == 2 {
            reference["path"] = json!("unapproved.txt");
        }
        let questions = if case == 3 {
            json!(["q-b"])
        } else {
            report["questionIds"].clone()
        };
        report["findings"] = json!([{"questionIds":questions,"answer":"Synthetic excerpt",
            "evidenceReferenceIds":["e-a"],"classification":"established"}]);
        report["evidenceReferences"] = json!([reference]);
        report.as_object_mut().unwrap().remove("contentDigest");
        report["contentDigest"] = json!(domain("orkworks.research-report.v1", &report).unwrap());
        let profile = json!({"stream":request["stream"],"questionIds":report["questionIds"],
            "lineage":{"sidecarGeneration":report["sidecarGeneration"],"launchGeneration":report["launchGeneration"]},
            "captures":[{"reference":reference,"bytesBase64":"w6nwn5mC"}]});
        reports::validate_descriptor(&report, &profile).unwrap();
        let accepted = check_scope(&report, scope).is_some();
        assert_eq!(accepted, case == 0, "case {case}");
    }
}

#[test]
fn the_run_owners_and_the_retained_keys_must_agree_in_both_directions() {
    for (table, mut key) in report_keys() {
        let rows = if table == "heads" {
            key["identity"]["reservationId"] = json!("other");
            vec![prior(table, key.clone())]
        } else {
            origins::alternate("reservationId", "other")
        };
        let mut e = example(rows, |_| {});
        for row in &e.retained.rows[0].entries {
            if let Some(range) = e.local.prior.get_mut(row.table) {
                if row.table == table {
                    key = row.key.clone();
                } else {
                    range.owners = pages(&range.owners[0].view, vec![row.key.clone()]);
                }
            }
        }
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "{table} missing owner"
        );
        let set = |p: &mut Packet, key: Value| {
            let r = p.prior.get_mut(table).unwrap();
            r.owners = pages(&r.owners[0].view, vec![key]);
        };
        set(&mut e.local, key.clone());
        assert!(e.read(&mut Budget::new()).is_some(), "{table}");
        let mut missing = example(vec![], |_| {});
        set(&mut missing.local, key.clone());
        assert!(
            missing.read(&mut Budget::new()).is_none(),
            "{table} missing retained row"
        );
        match table {
            "objects" => key["identity"]["reportId"] = json!("another"),
            "heads" => key["identity"]["taskId"] = json!("another"),
            "report_receipts" => key["reportVersion"] = json!(6),
            _ => key["taskId"] = json!("another"),
        }
        set(&mut e.local, key);
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{table} same count");
    }
}

#[test]
fn check_the_local_run_while_counting_the_entire_workspace() {
    let mut rows = origins::other_run();
    let unrelated = prior(
        "objects",
        json!({"kind":"assignment-result","identity":report_keys()[1].1}),
    );
    rows.push(unrelated);
    let e = example(rows, |_| {});
    assert_eq!(e.before.report.run, 0);
    assert_eq!(e.after.report.run, REPORT_BYTES);
    assert!(e.before.report.workspace > 0);
    assert!(e.read(&mut Budget::new()).is_some());

    // These empty custody ranges were valid for a different set of balances.
    let mut other = example(vec![], |_| {});
    assert!(other.read(&mut Budget::new()).is_some());
    assert_ne!(e.before.predecessor, other.before.predecessor);
    other.custody = e.custody;
    assert!(other.read(&mut Budget::new()).is_none());

    let (table, key) = report_keys()[3].clone();
    let e = example(vec![prior(table, key)], |_| {});
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn generic_heads_belong_to_their_own_run_and_stream() {
    let (table, mut key) = report_keys()[3].clone();
    key["identity"]["runId"] = json!("other");
    let mut foreign = prior(table, key);
    foreign.run["runId"] = json!("other");
    let e = example(vec![foreign], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
}

#[test]
fn one_resealed_manifest_must_cover_registry_controls_and_balances() {
    for i in 0..11 {
        let e = example(vec![], |m| {
            assert_eq!(m["changes"].as_array().unwrap().len(), 11);
            m["changes"][i]["afterDigest"] = json!("e".repeat(64));
        });
        assert!(e.read(&mut Budget::new()).is_none(), "effect {i}");
    }
}

#[test]
fn one_budget_covers_selection_accounting_and_custody() {
    let e = example(vec![], |_| {});
    let mut exact = Budget::new();
    // The 97 observations in the accounting proof include selection,
    // the retained rows and the original quota and report bytes. Custody adds three
    // terminal probes. The physical layer checks five table definitions
    // (5 lookups + 21 columns + 10 page/end probes), scans one header
    // (3 observations), then exhausts four empty cursors (4 probes).
    // Quotas and proofs add 13 schema observations, four balance seeks,
    // five distinct proof seeks and the empty range above H.
    // Five control schemas (7 each), five pages and EOF probes,
    // six original rows and another pass over the five proofs through H.
    // The dependency table adds seven schema observations and an EOF.
    for _ in 0..4096 - (97 + 3 + 43 + 13 + 4 + 5 + 1 + 35 + 10 + 6 + 5 + 8) {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(e.read(&mut exact).is_some());
    assert!(exact.observe().is_none());
    assert!(e.read(&mut short).is_none());
}

#[test]
fn rereading_after_a_later_parent_assessment_preserves_the_original_receipt() {
    let mut e = example(vec![], |_| {});
    let original = e.read(&mut Budget::new()).unwrap();
    let p = &mut e.local;
    let registry = &p.rows["registry"];
    assert_eq!(original.request, canonical(&registry["request"]).unwrap());
    assert_eq!(
        original.response,
        canonical(&registry["receiptRow"]["value"]["response"]).unwrap()
    );

    let later = reassess(p);
    let current = p.history.current.clone();
    assert_eq!(current["inputRevision"], 4);
    assert!(e.read(&mut Budget::new()).is_none());
    e.local.proofs.insert(13, later);
    for _ in 0..2 {
        let checked = e.read(&mut Budget::new()).unwrap();
        assert_eq!(checked.request, original.request);
        assert_eq!(checked.response, original.response);
        assert_eq!(checked.source, original.source);
        assert_eq!(e.local.history.current, current);
    }
    // The new assessment cannot supply an origin for a balance at H.
    let original_link = e.origins[0].1["lastCommit"].take();
    e.origins[0].1["lastCommit"] = e.local.view.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
    e.origins[0].1["lastCommit"] = original_link;
    assert!(e.read(&mut Budget::new()).is_some());
    e.after.predecessor = e.local.view.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
}
