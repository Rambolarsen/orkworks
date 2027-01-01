use super::super::super::super::{
    domain, first_report_codec::input::history::History, proof::CHANGE_DOMAIN,
};
use super::super::super::proofs::{
    origins::ReportRows, stream::PriorReports, Accounting, AdmissionBefore, Evidence,
};
use super::*;

#[path = "report_charge_tests.rs"]
mod charges;
#[path = "report_proposal_tests.rs"]
mod replacement;
#[path = "report_stream_tests.rs"]
mod stream;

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

struct Packet {
    p: ResearchPreparation,
    consumers: Consumers,
    prior: PriorReports,
    rows: Value,
    history: History,
    view: View,
    proofs: BTreeMap<u64, Vec<u8>>,
}

impl Packet {
    fn verify(&self) -> Option<[Value; 4]> {
        self.verify_with(&mut Budget::new())
    }

    fn verify_with(&self, budget: &mut Budget) -> Option<[Value; 4]> {
        Evidence {
            admissions: &BTreeMap::new(),
            selector: None,
            spawn_intent: None,
            history: &self.history,
            prior: &self.prior,
            view: &self.view,
            manifests: &self.proofs,
        }
        .verify(
            &self.p,
            &self.consumers,
            &binding(&self.rows),
            &selected(&self.rows),
            Accounting::SelectionOnly,
            budget,
        )
        .map(|(changes, _)| changes)
    }
}

fn insert(row: &Value) -> Value {
    let mut body = row["value"].clone();
    body.as_object_mut().unwrap().remove("lastCommit");
    let digest = domain(
        "orkworks.hierarchy-storage-row.v7",
        &json!({"table":row["table"],"key":row["key"],"body":body}),
    )
    .unwrap();
    json!({"table":row["table"],"key":row["key"],"beforeDigest":null,"afterDigest":digest})
}

fn proposal(plan: &Value, input: &Value, proposed: &Value) -> Vec<Value> {
    let rows = proposed["rows"].as_array().unwrap();
    let row = |table| insert(rows.iter().find(|row| row["table"] == table).unwrap());
    let key = &row("research_plan_controls")["key"];
    let source = insert(&json!({"table":"research_objects",
        "key":{"kind":"research-source-plan","identity":key},
        "value":{"body":plan,"digest":plan["planDefinitionDigest"]}}));
    vec![
        row("research_collections"),
        insert(input),
        row("research_expectations"),
        source,
        row("research_plan_controls"),
        row("research_task_controls"),
    ]
}

// Partial direct proofs, with room for intervening actions. The input,
// proposal and reservation use the example's independent proposed view.
// Recompute links after edits so a stale manifest hash cannot mask a bug.
fn packet(alter: impl Fn(u64, &mut Value)) -> Packet {
    with_history(false, alter)
}

fn with_history(replaced: bool, alter: impl Fn(u64, &mut Value)) -> Packet {
    timeline(replaced, ISOLATED, &[], alter)
}

// Isolated control tests start with a parent. Physical snapshots also
// supply the draft, admission and any earlier runs as distinct proofs.
#[derive(Clone, Copy)]
struct Timeline {
    admission: u64,
    parent: u64,
    plan: u64,
    child: u64,
    header: u64,
}

const ISOLATED: Timeline = Timeline {
    admission: 2,
    parent: 2,
    plan: 4,
    child: 11,
    header: 11,
};

impl Timeline {
    const fn reservation(self) -> u64 {
        self.plan + 2
    }
    const fn header(self) -> u64 {
        self.header
    }
    const fn report(self) -> u64 {
        self.header() + 1
    }
}

fn timeline(
    replaced: bool,
    at: Timeline,
    extra: &[u64],
    alter: impl Fn(u64, &mut Value),
) -> Packet {
    let (mut prefix, _) = vectors();
    let (mut p, mut consumers, mut rows) = selection_at(at.header());
    let earlier =
        replaced.then(|| replacement::prepare(&mut prefix, &mut p, &mut consumers, &mut rows));
    let mut runtimes = prefix["runtimeHistory"].as_array().unwrap().clone();
    let mut predecessor = p.inventory.as_ref().unwrap().view.predecessor.clone();
    predecessor["commitSequence"] = json!((at.reservation() + 2).to_string());
    p.history.allocation_intent["commitSequence"] = json!((at.reservation() + 1).to_string());
    p.allocation_commit = predecessor.clone();
    p.commit["commitSequence"] = json!((at.reservation() + 3).to_string());
    super::super::super::super::ledger_tests::bind_predecessor(&mut p, predecessor);
    let changes = check(&p, &consumers, &rows, &mut Budget::new()).unwrap();
    let mut proposed = proposal(&p.approved.plan, &rows["assessment"], &prefix["views"][1]);
    let prior = |i: usize| {
        json!({"table":changes[i]["table"],"key":changes[i]["key"],
        "beforeDigest":proposed[i]["afterDigest"],"afterDigest":changes[i]["beforeDigest"]})
    };
    let run = json!({"table":changes[3]["table"],"key":changes[3]["key"],
        "beforeDigest":"d".repeat(64),"afterDigest":changes[3]["beforeDigest"]});
    let mut proofs = BTreeMap::new();
    let mut commits = BTreeMap::new();
    let reservation = insert(
        &json!({"table":"research_reservations","key":p.reservation_key,
        "value":{"schemaVersion":1,"body":p.reservation}}),
    );
    let reserved = vec![prior(0), prior(2), reservation];
    let mut steps = BTreeMap::from([
        (at.parent, vec![insert(&runtimes[0])]),
        (at.reservation(), reserved),
        (at.child, vec![run, insert(&runtimes[1])]),
        (at.report(), changes.to_vec()),
    ]);
    steps.entry(at.admission).or_default();
    steps.entry(at.header()).or_default();
    for seq in extra {
        steps.entry(*seq).or_default();
    }
    if let Some(old) = &earlier {
        steps.insert(3, old.proposed.clone());
        proposed[0]["beforeDigest"] = old.proposed[0]["afterDigest"].clone();
        proposed.extend_from_slice(&old.retired);
        proposed.sort_by_cached_key(|v| {
            (
                v["table"].as_str().unwrap().to_owned(),
                canonical(&v["key"]).unwrap(),
            )
        });
    }
    steps.insert(at.plan, proposed);
    for (seq, effects) in steps {
        let prev = commits.get(&(seq - 1)).cloned().unwrap_or_else(|| {
            json!({
            "storageEpoch":p.commit["storageEpoch"],"commitSequence":(seq-1).to_string(),
            "changeDigest":format!("{:064x}",seq-1)})
        });
        let mut m = json!({"schemaVersion":7,"workspaceId":"workspace-1","storageEpoch":prev["storageEpoch"],
            "commitSequence":seq.to_string(),"predecessor":prev,"commandKind":"test-only","claim":null,"changes":effects});
        alter(seq, &mut m);
        let link = json!({"storageEpoch":prev["storageEpoch"],"commitSequence":seq.to_string(),"changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()});
        proofs.insert(seq, canonical(&m).unwrap());
        commits.insert(seq, link);
    }
    let (h, c) = (&commits[&at.header()], &commits[&at.report()]);
    p.approved.plan_commit = commits[&at.plan].clone();
    let approval = commits.get(&(at.plan + 1)).cloned().unwrap_or_else(|| {
        json!({"storageEpoch":h["storageEpoch"], "commitSequence":(at.plan+1).to_string(),
            "changeDigest":format!("{:064x}",at.plan+1)})
    });
    p.approved.approval["lastCommit"] = approval.clone();
    p.approved.approval["receipt"]["commit"] = approval;
    p.reservation_commit = commits[&at.reservation()].clone();
    assert!(p.check_approval().is_some());
    rows["assessment"]["value"]["lastCommit"] = commits[&at.plan].clone();
    runtimes[0]["value"]["lastCommit"] = commits[&at.parent].clone();
    runtimes[1]["value"]["lastCommit"] = commits[&at.child].clone();
    rows["header"] = h.clone();
    rows["run"]["value"]["lastCommit"] = commits[&at.child].clone();
    for key in ["headRow", "receiptRow"] {
        rows["registry"][key]["value"]["lastCommit"] = c.clone();
    }
    for row in rows["after"].as_object_mut().unwrap().values_mut() {
        row["value"]["lastCommit"] = c.clone();
    }
    for pages in [&mut consumers.collections, &mut consumers.expectations] {
        pages[0].entries[0]["value"]["lastCommit"] = p.reservation_commit.clone();
        for page in pages {
            page.view.predecessor = h.clone();
        }
    }
    for page in consumers
        .by_collection
        .iter_mut()
        .chain(&mut consumers.collecting)
    {
        page.view.predecessor = h.clone();
    }
    for page in &mut consumers.by_stream {
        page.view.predecessor = h.clone();
    }
    let view = View {
        workspace: "workspace-1".into(),
        predecessor: c.clone(),
    };
    let input = &rows["after"]["research_control_inputs"];
    let mut inputs = vec![rows["assessment"].clone(), input.clone()];
    if let Some(mut old) = earlier {
        old.input["value"]["lastCommit"] = commits[&3].clone();
        inputs.push(old.input);
        consumers.expectations[0].entries[1]["value"]["lastCommit"] = commits[&at.plan].clone();
    }
    let history = History {
        inputs: pages(&view, inputs),
        consumers: pages(
            &view,
            vec![(
                prefix["reportAssumption"]["source"].clone(),
                input["key"].clone(),
            )],
        ),
        runtimes: pages(&view, runtimes),
        root_assignment: "root-1".into(),
        current: rows["after"]["research_run_controls"]["value"]["body"]["currentInput"].clone(),
    };
    Packet {
        p,
        consumers,
        prior: stream::empty(&rows),
        rows,
        history,
        view,
        proofs,
    }
}

#[test]
fn proposal_and_reservation_agree_with_the_prefix_example() {
    use sha2::{Digest, Sha256};
    let p = packet(|_, _| {});
    let effects = [4, 6].map(|seq| {
        let m: Value = serde_json::from_slice(&p.proofs[&seq]).unwrap();
        m["changes"].clone()
    });
    // Independent Python SHA-256 of the two sorted change arrays. Use
    // prefix views 1 and 2, input 2, the source plan and reservation metadata,
    // omitting each value's outer lastCommit in the format-7 row commitment.
    let bytes = canonical(&json!(effects)).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(bytes)),
        "caffe9cd7056b8dfbb8efc363b3fb951a0169374a1afe6666f369ee7c029ed28"
    );
    assert!(p.verify().is_some());
}

#[test]
fn an_input_proof_alone_cannot_establish_the_original_proposal() {
    let p = packet(|seq, m| {
        if seq == 4 {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .retain(|c| c["table"] == "research_control_inputs");
        }
    });
    assert!(p.verify().is_none());
}

#[test]
fn the_assessment_and_the_plan_it_created_share_one_original_commit() {
    let mut p = packet(|_, _| {});
    p.p.approved.plan_commit = p.history.runtimes[0].entries[0]["value"]["lastCommit"].clone();
    assert!(p.verify().is_none());
}

#[test]
fn a_reservation_needs_the_original_unreserved_membership() {
    for index in 0..2 {
        let p = packet(|seq, m| {
            if seq == 6 {
                m["changes"][index]["beforeDigest"] = json!("d".repeat(64));
            }
        });
        assert!(p.verify().is_none(), "control {index}");
    }
}

#[test]
fn resolves_local_changes_and_immutable_origins() {
    let packet = packet(|_, _| {});
    let expected = check(
        &packet.p,
        &packet.consumers,
        &packet.rows,
        &mut Budget::new(),
    )
    .unwrap();
    assert_eq!(packet.verify().unwrap(), expected);
    assert_eq!(packet.verify().unwrap(), expected);
}

fn reassess(p: &mut Packet) -> Vec<u8> {
    reassess_with(p, |_| {})
}

fn reassess_with(p: &mut Packet, alter: impl FnOnce(&mut Vec<Value>)) -> Vec<u8> {
    reassess_input(p, |_, proof| {
        alter(proof["changes"].as_array_mut().unwrap())
    })
}

fn reassess_input(p: &mut Packet, alter: impl FnOnce(&Value, &mut Value)) -> Vec<u8> {
    let next = (super::super::super::super::ledger::sequence(&p.view.predecessor).unwrap() + 1)
        .to_string();
    let mut inputs = p.history.inputs[0].entries.clone();
    let mut fresh = inputs[1].clone();
    let revision = p.history.current["inputRevision"].as_u64().unwrap() + 1;
    for field in ["inputRevision", "preparationRevision"] {
        fresh["key"][field] = json!(revision);
        fresh["value"]["body"][field] = json!(revision);
    }
    fresh["value"]["producer"] = p.rows["parent"].clone();
    let body = &mut fresh["value"]["body"];
    body["decision"]["inputRevision"] = json!(revision);
    body.as_object_mut().unwrap().remove("inputDigest");
    body["inputDigest"] = json!(domain("orkworks.preparation-input.v1", body).unwrap());
    p.history.current = fresh["key"].clone();
    p.history.current["inputDigest"] = fresh["value"]["body"]["inputDigest"].clone();
    let mut m = json!({"schemaVersion":7,"workspaceId":p.view.workspace,
        "storageEpoch":p.view.predecessor["storageEpoch"],"commitSequence":next,
        "predecessor":p.view.predecessor,"commandKind":"test-only","claim":null,
        "changes":[insert(&fresh)]});
    alter(&fresh, &mut m);
    p.view.predecessor = json!({"storageEpoch":m["storageEpoch"],"commitSequence":m["commitSequence"],
        "changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()});
    fresh["value"]["lastCommit"] = p.view.predecessor.clone();
    let mut pairs = p.history.consumers[0].entries.clone();
    pairs.push((pairs[0].0.clone(), fresh["key"].clone()));
    inputs.push(fresh);
    p.history.inputs = pages(&p.view, inputs);
    p.history.consumers = pages(&p.view, pairs);
    for page in &mut p.history.runtimes {
        page.view = p.view.clone();
    }
    canonical(&m).unwrap()
}

#[test]
fn later_reassessment_requires_its_own_proof_and_preserves_original_changes() {
    let mut p = packet(|_, _| {});
    let expected = p.verify().unwrap();
    let later = reassess(&mut p);
    assert!(p.verify().is_none());
    p.proofs.insert(13, later);
    assert_eq!(p.verify().unwrap(), expected);
    assert_eq!(p.verify().unwrap(), expected);
}

#[test]
fn resealed_proofs_reject_wrong_links_order_and_extra_history() {
    for (case, at) in [12, 4, 4, 4, 11].into_iter().enumerate() {
        let p = packet(|seq, m| {
            if seq != at {
                return;
            }
            let mut extra = m["changes"][1].clone();
            let changes = m["changes"].as_array_mut().unwrap();
            match case {
                0 => m["predecessor"]["changeDigest"] = json!("b".repeat(64)),
                1 => changes.swap(0, 1),
                2 => changes.insert(1, extra),
                3 => {
                    extra["key"]["inputRevision"] = json!(5);
                    changes.insert(2, extra);
                }
                _ => {
                    let mut runtime = changes[1].clone();
                    runtime["key"]["launchGeneration"] = json!("f".repeat(64));
                    changes.push(runtime);
                }
            }
        });
        assert!(p.verify().is_none(), "case {case}");
    }
}

#[test]
fn publication_requires_exact_unclaimed_local_effects() {
    for case in 0..3 {
        let p = packet(|seq, m| {
            if seq == 12 {
                match case {
                    0 => m["claim"] = json!({}),
                    1 => m["changes"][0]["beforeDigest"] = json!("b".repeat(64)),
                    _ => {
                        let mut extra = m["changes"][3].clone();
                        extra["key"]["runId"] = json!("z");
                        m["changes"].as_array_mut().unwrap().push(extra);
                    }
                }
            }
        });
        assert!(p.verify().is_none(), "case {case}");
    }
}

#[test]
fn missing_or_noncanonical_proofs_are_unavailable() {
    for seq in [2, 4, 6, 11, 12] {
        let mut p = packet(|_, _| {});
        let proof = p.proofs.get_mut(&seq).unwrap();
        proof.push(b' ');
        assert!(p.verify().is_none());
        p.proofs.remove(&seq);
        assert!(p.verify().is_none());
    }
}

#[test]
fn resealed_manifests_cannot_drop_or_change_a_required_row() {
    for (seq, count) in [(2, 1), (4, 6), (6, 3), (11, 2), (12, 4)] {
        for i in 0..count {
            let p = packet(|n, m| {
                if n == seq {
                    m["changes"].as_array_mut().unwrap().remove(i);
                }
            });
            assert!(p.verify().is_none(), "missing {seq}:{i}");
            let p = packet(|n, m| {
                if n == seq {
                    m["changes"][i]["afterDigest"] = json!("a".repeat(64));
                }
            });
            assert!(p.verify().is_none(), "altered {seq}:{i}");
        }
    }
}

#[test]
fn approval_must_fall_between_proposal_and_reservation() {
    let mut p = packet(|_, _| {});
    for invalid in [
        p.history.runtimes[0].entries[0]["value"]["lastCommit"].clone(),
        p.p.approved.plan_commit.clone(),
        p.p.reservation_commit.clone(),
        p.p.allocation_commit.clone(),
    ] {
        p.p.approved.approval["lastCommit"] = invalid.clone();
        p.p.approved.approval["receipt"]["commit"] = invalid;
        assert!(p.verify().is_none());
    }
}

#[test]
fn proposal_and_reservation_are_not_claim_commands() {
    for at in [3, 4, 6] {
        let p = with_history(true, |seq, m| {
            if seq == at {
                m["claim"] = json!({});
            }
        });
        assert!(p.verify().is_none(), "{at}");
    }
}

#[test]
fn one_discovery_budget_covers_the_last_direct_proof() {
    // Selection 43/55, prior report ranges 8, history 11/12, distinct proofs 5/6.
    for (replaced, needed) in [(false, 67), (true, 81)] {
        let p = with_history(replaced, |_, _| {});
        let mut exact = Budget::new();
        for _ in 0..4096 - needed {
            exact.observe().unwrap();
        }
        let mut short = exact;
        short.observe().unwrap();
        assert!(p.verify_with(&mut exact).is_some());
        assert!(exact.observe().is_none());
        assert!(p.verify_with(&mut short).is_none());
    }
}
