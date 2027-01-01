//! Original root admission is one command. Other writes at the same
//! sequence cannot complete a missing effect or share its authority.
use super::super::super::super::insert as insertion_of;
use super::*;

#[test]
fn an_extra_effect_cannot_ride_on_an_otherwise_valid_admission() {
    let e = with_proofs(vec![], |seq, m| {
        if seq == ADMIT {
            m["changes"].as_array_mut().unwrap().push(json!({
                "table":"payloads","key":"unrelated","beforeDigest":null,
                "afterDigest":"a".repeat(64)
            }));
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn an_admitted_peer_needs_its_own_initial_controls() {
    let mut runs = initial_runs(&[]);
    runs.push((PEER_ADMIT, custody::owners::peer()));
    let e = with_runs(vec![], runs, |seq, m| {
        if seq == PEER_ADMIT {
            m["changes"]
                .as_array_mut()
                .unwrap()
                .retain(|c| c["table"] != "research_run_controls");
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_missing_zero_assignment_ledger_is_not_a_fresh_admission() {
    let e = with_proofs(vec![], |seq, m| {
        if seq == ADMIT {
            m["changes"].as_array_mut().unwrap().retain(|c| {
                c["key"]["owner"]["kind"] != "assignment"
                    || c["key"]["resource"] != "evaluation-artifact-read-bytes"
            });
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn no_physical_summary_is_not_a_never_initialized_marker() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute_batch("DROP TABLE main.summary_state").unwrap();
    assert!(!accepted(&e, &mut db));
}

fn peer_at_capacity(usage: [u64; 3]) -> Example {
    peer_with_history(usage, |_, _| {})
}

fn peer_with_history(usage: [u64; 3], mutate: impl Fn(u64, &mut Value)) -> Example {
    let mut runs = initial_runs(&[]);
    runs.push((PRIOR, custody::owners::peer()));
    with_sources(
        vec![],
        runs,
        |seed, root| {
            if seed.key["runId"] == custody::owners::PEER {
                root.summary_before = Some(usage);
            }
        },
        mutate,
    )
}

fn summary_key(e: &Example, at: u64) -> &Value {
    &e.admissions
        .stored
        .iter()
        .find(|((table, _), (seq, _))| *table == "summary_state" && *seq == at)
        .unwrap()
        .0
         .1
}

#[test]
fn the_published_summary_deltas_fit_exactly_but_each_limit_can_prevent_initialization() {
    // Independently measured for the target in research-initialization-components.json.
    let exact = [4095, 268_435_456 - 1307, 67_108_864 - 866];
    for full in [None, Some(0), Some(1), Some(2)] {
        let mut usage = exact;
        if let Some(i) = full {
            usage[i] += 1;
        }
        let e = peer_at_capacity(usage);
        let proof: Value = serde_json::from_slice(&e.roots[&PRIOR]).unwrap();
        let changes = proof["changes"].as_array().unwrap();
        assert_eq!(changes.len(), if full.is_none() { 26 } else { 23 });
        let key = summary_key(&e, PRIOR);
        let body = &e.admissions.stored[&("summary_state", key.clone())].1;
        assert_eq!(
            body["admission"],
            if full.is_none() {
                "initialized"
            } else {
                "never-initialized"
            }
        );
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db), "{full:?}");
        assert_eq!(
            db.execute(
                "DELETE FROM summary_state WHERE key=?1",
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db));
    }
}

#[test]
fn a_capacity_marker_still_needs_the_actual_predecessor_balances() {
    let mut e = peer_at_capacity([4096, 8_000_000, 4_000_000]);
    assert!(e.read(&mut Budget::new()).is_some());
    let before = e.admissions.before.get_mut(&PRIOR).unwrap();
    before.summary.row_bytes += 1;
    // The count alone still forces the same marker and no summary writes.
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_marker_after_a_gap_binds_the_next_summary_write() {
    let key = json!({"owner":{"kind":"workspace","workspaceId":"workspace-1"},
        "resource":"summary-row-bytes"});
    let value = |used: u64| json!({"used":used.to_string(),"reserved":"0"});
    let effect = |used| insertion_of(&json!({"table":"quota_usage","key":key,"value":value(used)}));
    for prior in [8_000_000, 8_000_001] {
        // A peer at PRIOR sees the full workspace count after a proof gap.
        // Its marker leaves all counters unchanged. H immediately follows.
        let mut e = peer_with_history([4096, 8_000_000, 4_000_000], |seq, m| {
            if seq == H {
                let mut change = effect(8_000_002);
                change["beforeDigest"] = effect(prior)["afterDigest"].take();
                m["changes"].as_array_mut().unwrap().push(change);
            }
        });
        let entry = e
            .admissions
            .stored
            .get_mut(&("quota_usage", key.clone()))
            .unwrap();
        assert_eq!(*entry, (EARLY, value(8_000_000)));
        *entry = (H, value(8_000_002));
        assert!(e.local.verify().is_some());
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            prior == 8_000_000,
            "before {prior}"
        );
    }
}

#[test]
fn each_predecessor_belongs_to_one_original_admission() {
    let mut e = example(origins::other_run(), |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let mut before = e.admissions.before.remove(&PEER_ADMIT).unwrap();
    assert!(e.read(&mut Budget::new()).is_none());
    let original = before.summary.predecessor.clone();
    before.summary.predecessor = e.proof_link(DRAFT);
    e.admissions.before.insert(PEER_ADMIT, before);
    assert!(e.read(&mut Budget::new()).is_none());
    e.admissions
        .before
        .get_mut(&PEER_ADMIT)
        .unwrap()
        .summary
        .predecessor = original;
    assert!(e.read(&mut Budget::new()).is_some());
    e.admissions.before.get_mut(&PEER_ADMIT).unwrap().run = e.selector["key"].clone();
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn the_summary_body_and_both_embedded_links_are_original() {
    let e = example(vec![], |_| {});
    let key = summary_key(&e, ADMIT);
    for field in ["checkpoint", "row", "link", "applied", "missing", "extra"] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        evidence::replace(&db, "summary_state", key, |v| match field {
            "checkpoint" => v["checkpoint"]["material"]["overall"] = json!("satisfied"),
            "row" => {
                v["row"]["state"]["material"]["criteriaSnapshotDigest"] = json!("8".repeat(64))
            }
            "link" => v["lastCommit"] = e.proof_link(H),
            "applied" => v["checkpoint"]["applied"] = e.proof_link(START),
            "missing" => {
                v["checkpoint"].as_object_mut().unwrap().remove("applied");
            }
            "extra" => v["extra"] = Value::Null,
            _ => unreachable!(),
        });
        assert!(!accepted(&e, &mut db), "{field}");
    }
}

#[test]
fn immutable_admission_effects_are_not_interchangeable_after_resealing() {
    for i in 0..26 {
        let e = with_proofs(vec![], |seq, m| {
            if seq == ADMIT {
                let changes = m["changes"].as_array_mut().unwrap();
                assert_eq!(changes.len(), 26);
                let c = &mut changes[i];
                let digest = if c["afterDigest"].is_null() {
                    "beforeDigest"
                } else {
                    "afterDigest"
                };
                c[digest] = json!("8".repeat(64));
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "effect {i}");
    }
}

#[test]
fn initialization_must_create_the_workspace_catalog_once() {
    for case in ["missing", "extra", "nonzero", "replacement"] {
        let e = with_proofs(vec![], |seq, m| {
            if seq != 1 {
                return;
            }
            let changes = m["changes"].as_array_mut().unwrap();
            assert_eq!(changes.len(), 15);
            assert_eq!(
                changes
                    .iter()
                    .filter(|c| c["table"] == "quota_usage")
                    .count(),
                14
            );
            let index = changes
                .iter()
                .position(|c| c["key"]["resource"] == "summary-pending-count")
                .unwrap();
            match case {
                "missing" => { changes.remove(index); },
                "extra" => changes.push(json!({"table":"quota_usage","key":{"owner":{"kind":"workspace","workspaceId":"workspace-1"},"resource":"unknown"},"beforeDigest":null,"afterDigest":"0".repeat(64)})),
                "nonzero" => changes[index]["afterDigest"] = json!("7".repeat(64)),
                "replacement" => changes[index]["beforeDigest"] = json!("7".repeat(64)),
                _ => unreachable!(),
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn a_fresh_ledger_must_survive_at_its_last_proven_value() {
    let e = example(origins::other_run(), |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    for (table, key) in e.admissions.stored.keys() {
        if *table != "quota_usage" {
            continue;
        }
        let mut db = snapshot(&e);
        assert_eq!(
            db.execute(
                "DELETE FROM quota_usage WHERE key=?1",
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "missing {key}");
        let mut db = snapshot(&e);
        evidence::replace(&db, "quota_usage", key, |v| v["used"] = json!("17"));
        assert!(!accepted(&e, &mut db), "changed {key}");
    }
}

pub(super) fn assignment_charge(original: &Example) -> (Value, Value, Value) {
    let key = json!({"owner":{"kind":"assignment","assignmentIdentity":summary_key(original,ADMIT)},
        "resource":"evaluation-artifact-read-bytes"});
    let body = json!({"used":"256","reserved":"0"});
    let effect =
        |value: &Value| insertion_of(&json!({"table":"quota_usage","key":key,"value":value}));
    let mut charge = effect(&body);
    charge["beforeDigest"] = effect(&json!({"used":"0","reserved":"0"}))["afterDigest"].take();
    (key, body, charge)
}

pub(super) fn with_later_charge(extra: impl Fn(&mut Value)) -> (Example, Value) {
    let original = example(vec![], |_| {});
    let assignment = summary_key(&original, ADMIT);
    let key = json!({"owner":{"kind":"assignment","assignmentIdentity":assignment},"resource":"assignment-record-bytes"});
    let (mut rows, changes) = with_prior_result(assignment, |_| {});
    rows.retain(|row| row.key["kind"] == "assignment-result");
    let candidate = add_candidate(&mut rows);
    let e = with_steps(
        rows,
        initial_runs(&[]),
        EARLY_START,
        &BTreeMap::from([(PRIOR, vec![candidate]), (H, changes)]),
        |_, _| {},
        |seq, m| {
            if seq == H {
                extra(m);
            }
        },
    );
    assert_eq!(e.admissions.stored[&("quota_usage", key.clone())].0, H);
    (e, key)
}

#[test]
fn an_assignment_debit_needs_a_retained_artifact_read() {
    let clean = example(vec![], |_| {});
    let (key, body, charge) = assignment_charge(&clean);
    let (mut e, _) = with_later_charge(|m| {
        m["changes"].as_array_mut().unwrap().push(charge.clone());
    });
    let previous = e.admissions.stored.insert(("quota_usage", key), (H, body));
    assert_eq!(previous, Some((ADMIT, json!({"used":"0","reserved":"0"}))));
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn the_result_and_candidate_must_charge_their_actual_body_lengths_at_all_three_scopes() {
    let (clean, _) = with_later_charge(|_| {});
    assert!(clean.read(&mut Budget::new()).is_some());
    let bytes: u64 = clean
        .retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .filter(|row| row.table == "objects")
        .map(|row| canonical(&row.committed["body"]).unwrap().len() as u64)
        .sum();
    for owner in ["assignment", "run", "workspace"] {
        let body = json!({"used":(bytes - 1).to_string(),"reserved":"0"});
        let (mut e, _) = with_later_charge(|m| {
            let change = m["changes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|c| {
                    c["key"]["owner"]["kind"] == owner
                        && c["key"]["resource"] == "assignment-record-bytes"
                })
                .unwrap();
            change["afterDigest"] =
                insertion_of(&json!({"table":"quota_usage","key":change["key"],"value":body}))
                    ["afterDigest"]
                    .take();
        });
        let (_, (at, value)) = e
            .admissions
            .stored
            .iter_mut()
            .find(|((table, key), (at, _))| {
                *table == "quota_usage"
                    && *at == H
                    && key["resource"] == "assignment-record-bytes"
                    && key["owner"]["kind"] == owner
            })
            .unwrap();
        assert_eq!(*at, H);
        assert_eq!(*value, json!({"used":bytes.to_string(),"reserved":"0"}));
        *value = body;
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "undercharged {owner}");
    }
}

#[test]
fn a_later_balance_needs_its_own_proof_without_changing_the_fresh_insertion() {
    let (mut e, key) = with_later_charge(|_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let mut db = snapshot(&e);
    evidence::replace(&db, "quota_usage", &key, |value| {
        value["lastCommit"] = e.proof_link(ADMIT)
    });
    assert!(!accepted(&e, &mut db));

    // An unchanged SQL row omits the later write listed in the proof.
    e.admissions.stored.insert(
        ("quota_usage", key),
        (ADMIT, json!({"used":"0","reserved":"0"})),
    );
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_resealed_workspace_control_charge_must_count_both_new_keys_and_bodies() {
    let e = with_proofs(vec![], |seq, m| {
        if seq != ADMIT {
            return;
        }
        let control = m["changes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|change| {
                change["key"]["resource"] == "child-control-retained-bytes"
                    && change["key"]["owner"]["kind"] == "workspace"
            })
            .unwrap();
        // Keep the run charge and the two controls intact. Omit only the
        // selector's 388 bytes from the workspace charge.
        control["afterDigest"] = insertion_of(&json!({
            "table":"quota_usage","key":control["key"],
            "value":{"used":"1190","reserved":"0"}
        }))["afterDigest"]
            .take();
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}
