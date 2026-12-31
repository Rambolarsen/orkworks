use super::*;

#[test]
fn the_predecessor_cannot_record_a_different_control_balance() {
    let valid = publication(|_| {});
    assert!(valid.verify().is_some());
    for kind in ["run", "workspace"] {
        let p = with_origins(
            None,
            |_| {},
            |seq, m| {
                if seq == 11 {
                    let row = m["changes"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|c| c["key"]["owner"]["kind"] == kind)
                        .unwrap();
                    row["afterDigest"] = json!("b".repeat(64));
                }
            },
        );
        assert!(p.packet.verify().is_some());
        assert!(p.verify().is_none(), "{kind}");
    }
}

#[test]
fn each_origin_needs_the_exact_row_at_h_and_its_own_link() {
    let mut p = publication(|_| {});
    p.origins.reverse();
    assert!(p.verify().is_some());
    for i in 0..4 {
        let original = p.origins.remove(i);
        assert!(p.verify().is_none(), "missing {i}");
        p.origins.insert(i, original.clone());
        for case in 0..8 {
            let (key, value) = &mut p.origins[i];
            match case {
                0 => key["owner"]["workspaceId"] = json!("other"),
                1 => key["resource"] = json!("child-source-retained-bytes"),
                2 => value["used"] = json!("1"),
                3 => value["reserved"] = json!("1"),
                4 => value["lastCommit"]["changeDigest"] = json!("f".repeat(64)),
                5 => value["lastCommit"]["storageEpoch"] = json!("b".repeat(64)),
                6 => value["lastCommit"] = p.after.predecessor.clone(),
                _ => value["extra"] = Value::Null,
            }
            assert!(p.verify().is_none(), "origin {i} case {case}");
            p.origins[i] = original.clone();
        }
    }
    p.origins[0] = p.origins[1].clone();
    assert!(p.verify().is_none());
}

#[test]
fn direct_proofs_cannot_omit_or_reinsert_an_existing_balance() {
    for at in [1, 2, 11] {
        for omit in [true, false] {
            let p = with_origins(
                None,
                |_| {},
                |seq, m| {
                    if seq != at {
                        return;
                    }
                    let changes = m["changes"].as_array_mut().unwrap();
                    // Run control at admission may already carry a charge.
                    // Only the report balance must start at zero for both owners.
                    let resource = if at == 11 || omit {
                        "child-control-retained-bytes"
                    } else {
                        "report-retained-bytes"
                    };
                    let i = changes
                        .iter()
                        .position(|c| {
                            c["table"] == "quota_usage" && c["key"]["resource"] == resource
                        })
                        .unwrap();
                    if omit {
                        changes.remove(i);
                    } else if at == 11 {
                        changes[i]["beforeDigest"] = Value::Null;
                    } else {
                        changes[i]["afterDigest"] = json!("f".repeat(64));
                    }
                },
            );
            assert!(p.packet.verify().is_some());
            assert!(p.verify().is_none(), "at {at} omit={omit}");
        }
    }
}

#[test]
fn a_newer_change_at_a_known_origin_contradicts_the_supplied_balance() {
    let baseline = publication(|_| {});
    let key = &baseline
        .origins
        .iter()
        .find(|(k, _)| k["resource"] == "report-retained-bytes" && k["owner"]["kind"] == "run")
        .unwrap()
        .0;
    let p = with_origins(
        None,
        |_| {},
        |seq, m| {
            if seq == 6 {
                m["changes"].as_array_mut().unwrap().push(json!({"table":"quota_usage","key":key,"beforeDigest":"a".repeat(64),"afterDigest":"b".repeat(64)}));
            }
        },
    );
    assert!(p.packet.verify().is_some());
    assert!(p.verify().is_none());
}

#[test]
fn the_workspace_initializer_cannot_carry_a_claim() {
    let p = with_origins(
        None,
        |_| {},
        |seq, m| {
            if seq == 1 {
                m["claim"] = json!({"unexpected":true});
            }
        },
    );
    assert!(p.packet.verify().is_some());
    assert!(p.verify().is_none());
}

#[test]
fn the_first_run_balances_cannot_replace_rows_absent_at_initialization() {
    let p = with_origins(
        None,
        |_| {},
        |seq, m| {
            if seq == 2 {
                for change in m["changes"].as_array_mut().unwrap() {
                    if change["table"] == "quota_usage" {
                        change["beforeDigest"] = json!("a".repeat(64));
                    }
                }
            }
        },
    );
    assert!(p.packet.verify().is_some());
    assert!(p.verify().is_none());
}

#[test]
fn later_assessment_does_not_replace_the_original_ledger_proofs() {
    let mut p = publication(|_| {});
    let original = p.verify().unwrap();
    let later = reassess(&mut p.packet);
    assert!(p.verify().is_none());
    p.packet.proofs.insert(13, later);
    for _ in 0..2 {
        let b = p.verify().unwrap();
        assert_eq!(original.request, b.request);
        assert_eq!(original.response, b.response);
    }
    p.initializer.clear();
    assert!(p.verify().is_none());
}

#[test]
fn accounting_and_selection_share_the_discovery_budget() {
    // Selection 67, initializer 1, balances 4, descriptor/profile 2,
    // registry rows and repeated publication proof 4, retained ranges 16,
    // report link probes 3.
    let p = publication(|_| {});
    let mut exact = Budget::new();
    for _ in 0..4096 - 97 {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(p.verify_with(&mut exact).is_some());
    assert!(exact.observe().is_none());
    assert!(p.verify_with(&mut short).is_none());
}

#[test]
fn unchanged_intermediate_proof_preserves_the_last_known_balance() {
    let baseline = publication(|_| {});
    let index = baseline
        .origins
        .iter()
        .position(|(key, _)| {
            key["owner"]["kind"] == "workspace" && key["resource"] == "child-control-retained-bytes"
        })
        .unwrap();
    let (key, value) = &baseline.origins[index];
    let quota = |v: &Value| insert(&json!({"table":"quota_usage","key":key,"value":v}));
    let zero = quota(&json!({"used":"0","reserved":"0"}));
    let prev = &baseline.packet.history.runtimes[0].entries[0]["value"]["lastCommit"];
    // Move the workspace control origin from H to commit 3. Commit 2
    // is fully supplied and leaves this row at the initializer's zero.
    for valid in [true, false] {
        let mut change = quota(value);
        change["beforeDigest"] = if valid {
            zero["afterDigest"].clone()
        } else {
            json!("a".repeat(64))
        };
        let m = json!({"schemaVersion":7,"workspaceId":key["owner"]["workspaceId"],
            "storageEpoch":prev["storageEpoch"],"commitSequence":"3","predecessor":prev,
            "commandKind":"test-only","claim":null,"changes":[change]});
        let link = json!({"storageEpoch":prev["storageEpoch"],"commitSequence":"3",
            "changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()});
        let mut p = with_origins(
            None,
            |_| {},
            |seq, proof| {
                if seq == 4 {
                    proof["predecessor"] = link.clone();
                }
                if seq == 11 {
                    proof["changes"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|c| c["key"] != *key);
                }
            },
        );
        assert!(p.packet.verify().is_some());
        p.origins[index].1["lastCommit"] = link;
        p.packet.proofs.insert(3, canonical(&m).unwrap());
        assert_eq!(p.verify().is_some(), valid);
    }
}
