use super::super::super::super::{
    domain, first_report_codec::input::history::History, proof::CHANGE_DOMAIN,
};
use super::super::super::proofs::Evidence;
use super::*;

struct Packet {
    p: ResearchPreparation,
    consumers: Consumers,
    rows: Value,
    history: History,
    view: View,
    proofs: BTreeMap<u64, Vec<u8>>,
}

impl Packet {
    fn verify(&self) -> Option<[Value; 4]> {
        Evidence {
            history: &self.history,
            view: &self.view,
            manifests: &self.proofs,
        }
        .verify(
            &self.p,
            &self.consumers,
            &binding(&self.rows),
            &selected(&self.rows),
            &mut Budget::new(),
        )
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

// Synthetic, deliberately partial manifests. Reseal every downstream link
// after mutation so a digest mismatch cannot mask an incorrect effect.
fn packet(alter: impl Fn(u64, &mut Value)) -> Packet {
    let (p, mut consumers, mut rows) = selection();
    let (prefix, _) = vectors();
    let mut runtimes = prefix["runtimeHistory"].as_array().unwrap().clone();
    let changes = check(&p, &consumers, &rows, &mut Budget::new()).unwrap();
    let mut proofs = BTreeMap::new();
    let mut prev = p.commit.clone();
    let mut commits = vec![];
    let prior = |i: usize| json!({"table":changes[i]["table"],"key":changes[i]["key"],"beforeDigest":"d".repeat(64),"afterDigest":changes[i]["beforeDigest"]});
    for (seq, effects) in [
        (
            8,
            vec![
                prior(0),
                insert(&rows["assessment"]),
                prior(2),
                insert(&runtimes[0]),
            ],
        ),
        (9, vec![prior(3), insert(&runtimes[1])]),
        (10, changes.to_vec()),
    ] {
        let mut m = json!({"schemaVersion":7,"workspaceId":"workspace-1","storageEpoch":prev["storageEpoch"],
            "commitSequence":seq.to_string(),"predecessor":prev,"commandKind":"test-only","claim":null,"changes":effects});
        alter(seq, &mut m);
        prev = json!({"storageEpoch":prev["storageEpoch"],"commitSequence":seq.to_string(),"changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()});
        proofs.insert(seq, canonical(&m).unwrap());
        commits.push(prev.clone());
    }
    let (a, h, c) = (&commits[0], &commits[1], &commits[2]);
    rows["assessment"]["value"]["lastCommit"] = a.clone();
    runtimes[0]["value"]["lastCommit"] = a.clone();
    runtimes[1]["value"]["lastCommit"] = h.clone();
    rows["header"] = h.clone();
    rows["run"]["value"]["lastCommit"] = h.clone();
    for key in ["headRow", "receiptRow"] {
        rows["registry"][key]["value"]["lastCommit"] = c.clone();
    }
    for row in rows["after"].as_object_mut().unwrap().values_mut() {
        row["value"]["lastCommit"] = c.clone();
    }
    for pages in [&mut consumers.collections, &mut consumers.expectations] {
        pages[0].entries[0]["value"]["lastCommit"] = a.clone();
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
    let history = History {
        inputs: pages(&view, vec![rows["assessment"].clone(), input.clone()]),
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
        rows,
        history,
        view,
        proofs,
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

#[test]
fn later_reassessment_requires_its_own_proof_and_preserves_original_changes() {
    let mut p = packet(|_, _| {});
    let expected = p.verify().unwrap();
    let mut inputs = p.history.inputs[0].entries.clone();
    let mut fresh = inputs[1].clone();
    for field in ["inputRevision", "preparationRevision"] {
        fresh["key"][field] = json!(4);
        fresh["value"]["body"][field] = json!(4);
    }
    fresh["value"]["producer"] = p.rows["parent"].clone();
    let body = &mut fresh["value"]["body"];
    body["decision"]["inputRevision"] = json!(4);
    body.as_object_mut().unwrap().remove("inputDigest");
    body["inputDigest"] = json!(domain("orkworks.preparation-input.v1", body).unwrap());
    p.history.current = fresh["key"].clone();
    p.history.current["inputDigest"] = fresh["value"]["body"]["inputDigest"].clone();
    let m = json!({"schemaVersion":7,"workspaceId":p.view.workspace,
        "storageEpoch":p.view.predecessor["storageEpoch"],"commitSequence":"11",
        "predecessor":p.view.predecessor,"commandKind":"test-only","claim":null,
        "changes":[insert(&fresh)]});
    p.view.predecessor = json!({"storageEpoch":m["storageEpoch"],"commitSequence":"11",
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
    assert!(p.verify().is_none());
    p.proofs.insert(11, canonical(&m).unwrap());
    assert_eq!(p.verify().unwrap(), expected);
    assert_eq!(p.verify().unwrap(), expected);
}

#[test]
fn resealed_proofs_reject_wrong_links_order_and_extra_history() {
    for case in 0..5 {
        let p = packet(|seq, m| {
            if seq != 8 {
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
                    let mut runtime = changes[3].clone();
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
            if seq == 10 {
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
    for seq in 8..=10 {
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
    for (seq, count) in [(8, 4), (9, 2), (10, 4)] {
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
