use super::super::super::super::super::super::{
    accounting::{Pool, RetainedUsage},
    first_report_codec::{
        publication::{check_scope, custody::Custody, Publication},
        registry::RegistryProof,
        Binding,
    },
    retained::Retained,
};
use super::*;

#[path = "report_custody_tests.rs"]
mod custody;

// Independently measured from the two checked-in component vectors. These
// are canonical keys plus committed bodies, excluding only outer lastCommit.
const REPORT_BYTES: u64 = 1554 + 483 + 745;

struct Example {
    custody: Custody,
    local: Packet,
    object: Value,
    retained: Retained,
    before: RetainedUsage,
    after: RetainedUsage,
}

fn capture<T>(view: &View, entries: Vec<T>) -> Vec<Page<T>> {
    if entries.is_empty() {
        vec![Page {
            view: view.clone(),
            offset: 0,
            entries,
        }]
    } else {
        pages(view, entries)
    }
}

fn example(rows: Vec<Row>, alter: impl Fn(&mut Value)) -> Example {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let stream = &registry["request"]["stream"];
    let source = &prefix["reportAssumption"]["source"];
    let mut object = json!({"table":"objects",
        "key":{"kind":"research-report","identity":source["reportIdentity"]},
        "value":{"body":registry["request"]["report"],"digest":source["contentDigest"]}});
    let mut effects = [&object, &registry["headRow"], &registry["receiptRow"]]
        .map(insert)
        .to_vec();
    let mut totals = Pool::default();
    for row in &rows {
        if row.table == "heads"
            || row.key["kind"] == "assignment-result"
            || row.key["kind"] == "assignment-evidence-source"
        {
            continue;
        }
        totals.workspace += retained_tests::size(row);
        if row.run["runId"] == stream["runId"] {
            totals.run += retained_tests::size(row);
        }
    }
    for (owner, used) in [
        (
            json!({"kind":"run","workspaceId":stream["workspaceId"],"runId":stream["runId"]}),
            totals.run,
        ),
        (
            json!({"kind":"workspace","workspaceId":stream["workspaceId"]}),
            totals.workspace,
        ),
    ] {
        let key = json!({"owner":owner,"resource":"report-retained-bytes"});
        let digest = |n: u64| {
            insert(&json!({"table":"quota_usage","key":key,
            "value":{"used":n.to_string(),"reserved":"0"}}))["afterDigest"]
                .clone()
        };
        effects.push(json!({"table":"quota_usage","key":key,
            "beforeDigest":digest(used),"afterDigest":digest(used + REPORT_BYTES)}));
    }
    effects.sort_by_key(|c| (c["table"].to_string(), canonical(&c["key"]).unwrap()));
    let local = packet(|seq, m| {
        if seq == 12 {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .splice(..0, effects.clone());
            alter(m);
        }
    });
    let h = &local.prior["objects"].owners[0].view;
    let c = &local.view.predecessor;
    object["value"]["lastCommit"] = c.clone();
    let usage = |link: &Value, delta| RetainedUsage {
        predecessor: link.clone(),
        source: Pool::default(),
        control: Pool::default(),
        preparation: Pool::default(),
        report: Pool {
            run: totals.run + delta,
            workspace: totals.workspace + delta,
        },
    };
    Example {
        custody: Custody {
            profiles: capture(h, vec![]),
            forward: capture(h, vec![]),
            reverse: capture(h, vec![]),
        },
        retained: Retained {
            index: capture(h, rows.iter().rev().map(retained_tests::entry).collect()),
            rows: capture(h, rows),
        },
        before: usage(&h.predecessor, 0),
        after: usage(c, REPORT_BYTES),
        object,
        local,
    }
}

impl Example {
    fn read(&self, budget: &mut Budget) -> Option<Binding> {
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
        let evidence = Evidence {
            history: &p.history,
            prior: &p.prior,
            view: &p.view,
            manifests: &p.proofs,
        };
        Publication {
            custody: &self.custody,
            registry: proof,
            stored,
            profile: &profile,
            task_version: 7,
        }
        .verify(&p.p, &p.consumers, &selected(&p.rows), &evidence, budget)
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
        let stream = match table {
            "objects" | "heads" => &mut key["identity"],
            "report_receipts" => &mut key["stream"],
            _ => &mut key,
        };
        stream["reservationId"] = json!("other");
        let mut e = example(vec![prior(table, key.clone())], |_| {});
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
    let (table, key) = report_keys()[0].clone();
    let mut foreign = prior(table, key);
    foreign.key["identity"]["runId"] = json!("other");
    foreign.run["runId"] = json!("other");
    let unrelated = prior(
        "objects",
        json!({"kind":"assignment-result","identity":report_keys()[1].1}),
    );
    let e = example(vec![foreign, unrelated], |_| {});
    assert_eq!(e.before.report.run, 0);
    assert!(e.before.report.workspace > 0);
    assert!(e.read(&mut Budget::new()).is_some());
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
fn one_resealed_manifest_must_contain_both_sets_of_effects() {
    for i in 0..9 {
        let e = example(vec![], |m| {
            assert_eq!(m["changes"].as_array().unwrap().len(), 9);
            m["changes"][i]["afterDigest"] = json!("e".repeat(64));
        });
        assert!(e.read(&mut Budget::new()).is_none(), "effect {i}");
    }
}

#[test]
fn one_allowance_covers_the_last_probe_of_both_projections() {
    let e = example(vec![], |_| {});
    let mut exact = Budget::new();
    // 67 selection probes, the descriptor and profile, three registry
    // rows, two retained ranges, the registry manifest and three custody probes.
    for _ in 0..4096 - (67 + 2 + 3 + 2 + 1 + 3) {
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

    let (prefix, _) = vectors();
    let mut next = prefix["inputs"][1].clone();
    let mut value = next["value"].take();
    value["producer"] = p.rows["parent"].clone();
    let body = &mut value["body"];
    for field in ["preparationRevision", "inputRevision"] {
        next["key"][field] = json!(4);
        body[field] = json!(4);
    }
    body["decision"]["inputRevision"] = json!(4);
    body.as_object_mut().unwrap().remove("inputDigest");
    body["inputDigest"] = json!(domain("orkworks.preparation-input.v1", body).unwrap());
    next["value"] = value;
    let mut current = next["key"].clone();
    current["inputDigest"] = next["value"]["body"]["inputDigest"].clone();
    let manifest = json!({"schemaVersion":7,"workspaceId":p.view.workspace,
        "storageEpoch":e.after.predecessor["storageEpoch"],"commitSequence":"13",
        "predecessor":e.after.predecessor,"commandKind":"test-only","claim":null,
        "changes":[insert(&next)]});
    p.view.predecessor = json!({"storageEpoch":manifest["storageEpoch"],"commitSequence":"13",
        "changeDigest":domain(CHANGE_DOMAIN,&manifest).unwrap()});
    next["value"]["lastCommit"] = p.view.predecessor.clone();
    let h = &mut p.history;
    h.current = current.clone();
    h.consumers[0]
        .entries
        .push((original.source.clone(), next["key"].clone()));
    h.consumers[1].offset += 1;
    h.inputs[0].entries.push(next);
    h.inputs[1].offset += 1;
    for page in h.inputs.iter_mut().chain(&mut h.runtimes) {
        page.view = p.view.clone();
    }
    for page in &mut h.consumers {
        page.view = p.view.clone();
    }
    assert!(e.read(&mut Budget::new()).is_none());
    e.local.proofs.insert(13, canonical(&manifest).unwrap());
    for _ in 0..2 {
        let checked = e.read(&mut Budget::new()).unwrap();
        assert_eq!(checked.request, original.request);
        assert_eq!(checked.response, original.response);
        assert_eq!(checked.source, original.source);
        assert_eq!(e.local.history.current, current);
    }
    e.after.predecessor = e.local.view.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
}
