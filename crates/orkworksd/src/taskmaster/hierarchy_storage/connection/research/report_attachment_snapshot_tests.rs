//! Original preparation is an independent command, even if every
//! later projection of the publisher agrees on its frozen identity.
use super::*;

#[test]
fn the_report_cannot_stand_in_for_the_original_attachment_proof() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let at = sequence(&e.local.p.commit).unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM main.commit_proof WHERE sequence=?1",
            [at as i64],
        )
        .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_original_ordinary_member_and_each_independent_origin_must_agree() {
    for case in 0..7 {
        let mut e = example(vec![], |_| {});
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        let p = &mut e.local.p;
        let other = p.allocation_commit.clone();
        match case {
            0 => p.member["preparationCommit"] = other,
            1 => p.lineage["createdAt"] = json!("different creation"),
            2 => p.source_commit = other,
            3 => p.attachment_commit = other,
            4 => p.authorization["lastCommit"] = other,
            5 => p.command = "child-source-attach".into(),
            _ => p.manifest.clear(),
        }
        assert!(!accepted(&e, &mut db), "case {case}");
    }
}

#[test]
fn an_unrelated_effect_cannot_share_the_preparation_outcome() {
    let e = with_proofs(vec![], |seq, m| {
        if seq == RESERVE + 3 {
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
fn an_assignment_source_requires_its_own_physical_family() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute_batch("DROP TABLE main.research_objects")
        .unwrap();
    assert!(!accepted(&e, &mut db));
}

fn originals(e: &Example) -> [(&'static str, &Value); 5] {
    let p = &e.local.p;
    [
        ("ordinary_child_lineage", &p.frozen),
        ("research_attachments", &p.frozen["childSessionId"]),
        (
            "research_objects",
            &p.authorization["body"]["intent"]["producerSource"]["key"],
        ),
        ("research_preparation_authorizations", &p.frozen),
        ("summary_state", &p.frozen),
    ]
}

#[test]
fn each_child_row_requires_the_original_bytes_and_commit_in_main() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    for (table, key) in originals(&e) {
        for case in 0..4 {
            let mut db = snapshot(&e);
            match case {
                0 => assert_eq!(
                    db.execute(
                        &format!("DELETE FROM main.{table} WHERE key=?1"),
                        [canonical(key).unwrap()]
                    )
                    .unwrap(),
                    1
                ),
                1 => evidence::replace(&db, table, key, |v| v["extra"] = json!(true)),
                2 => evidence::replace(&db, table, key, |v| {
                    v["lastCommit"] = e.local.p.allocation_commit.clone()
                }),
                _ => assert_eq!(
                    db.execute(
                        &format!("UPDATE main.{table} SET sequence=sequence+1 WHERE key=?1"),
                        [canonical(key).unwrap()]
                    )
                    .unwrap(),
                    1
                ),
            }
            assert!(!accepted(&e, &mut db), "{table} case {case}");
        }
    }
}

#[test]
fn excluded_child_links_are_checked_even_when_the_committed_body_is_unchanged() {
    let e = example(vec![], |_| {});
    for (table, path) in [
        ("ordinary_child_lineage", "/linkage/preparationCommit"),
        ("summary_state", "/checkpoint/applied"),
    ] {
        let mut db = snapshot(&e);
        evidence::replace(&db, table, &e.local.p.frozen, |v| {
            *v.pointer_mut(path).unwrap() = e.local.p.allocation_commit.clone();
        });
        assert!(!accepted(&e, &mut db), "{path}");
    }
}

#[test]
fn a_second_source_or_authorization_cannot_claim_the_assignment() {
    let e = example(vec![], |_| {});
    let p = &e.local.p;
    for (table, key, value) in [
        (
            "child_preparation_authorizations",
            p.frozen.clone(),
            p.authorization.clone(),
        ),
        (
            "child_attachments",
            p.frozen["childSessionId"].clone(),
            json!({"schemaVersion":1,"body":p.attachment,"lastCommit":p.commit}),
        ),
        (
            "research_objects",
            json!({"kind":"research-execution-assignment-source","identity":p.frozen}),
            json!({"body":p.source,"lastCommit":p.commit}),
        ),
        (
            "objects",
            json!({"kind":"child-assignment-source","identity":p.frozen}),
            json!({"body":p.source,"lastCommit":p.commit}),
        ),
    ] {
        let mut db = snapshot(&e);
        insert(
            &db,
            table,
            &canonical(&key).unwrap(),
            &canonical(&value).unwrap(),
            &p.commit,
        );
        assert!(!accepted(&e, &mut db), "{table}");
    }
}

#[test]
fn an_attachment_requires_each_effect_even_when_its_digest_and_all_links_are_rebuilt() {
    let e = example(vec![], |_| {});
    let proof: Value = serde_json::from_slice(&e.roots[&ATTACH]).unwrap();
    let effects = proof["changes"].as_array().unwrap();
    assert_eq!(effects.len(), 21);
    // Independently encoded source keys and committed bodies from the
    // prefix and authorization components with two-digit original links.
    assert_eq!(e.local.p.retained_usage.as_ref().unwrap().source.run, 6726);
    assert_eq!(e.before.source.run, 6726 + 16285);
    assert_eq!(e.before.source.workspace, e.before.source.run);
    let summary = effects
        .iter()
        .find(|c| c["table"] == "summary_state")
        .unwrap();
    assert_eq!(
        summary["afterDigest"],
        "76a7c96ef218b7e8c58e73f3b24bc5a7450fd06323f1f5529d5138779c809c25"
    );
    for i in 0..effects.len() {
        let e = with_proofs(vec![], |at, manifest| {
            if at == ATTACH {
                manifest["changes"].as_array_mut().unwrap().remove(i);
            }
        });
        assert!(e.local.verify().is_some());
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "lost {:?}",
            effects[i]["table"]
        );
    }
}

#[test]
fn prepared_sources_must_survive_in_the_paired_retained_index() {
    let mut e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let row = e.retained.rows[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "research_attachments")
        .unwrap();
    let old = retained_tests::size(row);
    let id = &mut row.committed["body"]["attachmentId"];
    *id = json!("x".repeat(id.as_str().unwrap().len()));
    assert_eq!(retained_tests::size(row), old);
    *e.retained.index[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "research_attachments")
        .unwrap() = retained_tests::entry(row);
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_child_runtime_cannot_precede_its_own_preparation() {
    let (prefix, _) = vectors();
    let runtime = super::super::super::super::insert(&prefix["runtimeHistory"][1]);
    let mut e = with_proofs(vec![], |seq, m| {
        let changes = m["changes"].as_array_mut().unwrap();
        if seq == RESERVE {
            changes.push(runtime.clone());
        } else if seq == H {
            changes.retain(|c| c != &runtime);
        }
    });
    e.local.history.runtimes[0].entries[1]["value"]["lastCommit"] =
        e.local.p.reservation_commit.clone();
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn the_source_ledger_cannot_be_replaced_by_a_matching_pair_of_wrong_totals() {
    for workspace in [false, true] {
        let mut e = example(vec![], |_| {});
        let mut db = snapshot(&e);
        for usage in [&mut e.before, &mut e.after] {
            if workspace {
                usage.source.workspace += 1;
            } else {
                usage.source.run -= 1;
            }
        }
        assert!(!accepted(&e, &mut db));
    }
}

#[test]
fn an_earlier_proof_cannot_contain_a_second_assignment_for_the_same_child() {
    let p = example(vec![], |_| {}).local.p;
    let mut other = p.frozen.clone();
    other["reservationId"] = json!("different-reservation");
    for seq in [RESERVE, H, PUBLISH] {
        let e = with_proofs(vec![], |at, m| {
            if at == seq {
                m["changes"].as_array_mut().unwrap().push(json!({
                    "table":"ordinary_child_lineage","key":other,
                    "beforeDigest":null,"afterDigest":"7".repeat(64)
                }));
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "at {seq}");
    }
}

#[test]
fn physical_source_objects_must_match_the_retained_range_across_preparation() {
    let e = example(vec![], |_| {});
    let plan = json!({"kind":"research-source-plan","identity":e.local.p.source["plan"]});
    for case in 0..4 {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        match case {
            0 => assert_eq!(
                db.execute(
                    "DELETE FROM research_objects WHERE key=?1",
                    [canonical(&plan).unwrap()]
                )
                .unwrap(),
                1
            ),
            1 => evidence::replace(&db, "research_objects", &plan, |v| {
                v["lastCommit"] = e.local.p.commit.clone()
            }),
            2 => evidence::replace(&db, "research_objects", &plan, |v| {
                v["digest"] = json!("d".repeat(64))
            }),
            _ => {
                let mut extra = plan.clone();
                extra["identity"]["planId"] = json!("omitted-from-both-lookups");
                let link = &e.local.p.approved.plan_commit;
                insert(&db, "research_objects", &canonical(&extra).unwrap(),
                    &canonical(&json!({"body":e.local.p.approved.plan,"digest":plan["identity"]["planDefinitionDigest"],"lastCommit":link})).unwrap(),link);
            }
        }
        assert!(!accepted(&e, &mut db), "case {case}");
    }
}

#[test]
fn a_hidden_assignment_ledger_cannot_be_added_to_a_known_proof_or_to_sqlite() {
    let mut id = example(vec![], |_| {}).local.p.frozen;
    id["reservationId"] = json!("unproven");
    let key = json!({"owner":{"kind":"assignment","assignmentIdentity":id},
        "resource":"evaluation-artifact-bytes"});
    let value = json!({"used":"0","reserved":"0"});
    let effect =
        super::super::super::super::insert(&json!({"table":"quota_usage","key":key,"value":value}));
    for seq in [RESERVE, H, PUBLISH] {
        let e = with_proofs(vec![], |at, m| {
            if seq == at {
                m["changes"].as_array_mut().unwrap().push(effect.clone());
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "at {seq}");
    }
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let mut extra = value;
    extra["lastCommit"] = e.local.p.commit.clone();
    insert(
        &db,
        "quota_usage",
        &canonical(&key).unwrap(),
        &canonical(&extra).unwrap(),
        &e.local.p.commit,
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn only_the_original_attachment_can_use_its_command_kind() {
    for seq in [RESERVE, H, PUBLISH] {
        let e = with_proofs(vec![], |at, m| {
            if at == seq {
                m["commandKind"] = json!("research-source-attach");
            }
        });
        assert!(e.read(&mut Budget::new()).is_none(), "at {seq}");
    }
}

#[test]
fn consistent_authorization_copies_still_need_a_valid_original_intent() {
    use crate::taskmaster::hierarchy_storage::connection::research::proof_tests;
    // Keep the encoded sizes and quota effects identical. The first
    // alternate UUID is valid, leaving a positive resealing control.
    for (path, replacement, valid) in [
        (
            "/intent/ordinary/databaseEpoch",
            "a1111111-2222-4333-8444-555555555555",
            true,
        ),
        (
            "/intent/ordinary/databaseEpoch",
            "A1111111-2222-4333-8444-555555555555",
            false,
        ),
        ("/intent/ordinary/historyGeneration", "-", false),
        ("/permit/sequence", "0", false),
        ("/permit/sidecarGeneration", &"7".repeat(64), false),
        ("/intent/admissionEpoch", &"z".repeat(64), false),
        (
            "/intent/controls/plan/value/lastCommit/changeDigest",
            &"8".repeat(64),
            false,
        ),
    ] {
        let mut e = example(vec![], |_| {});
        let p = &mut e.local.p;
        let body = &mut p.authorization["body"];
        *body.pointer_mut(path).unwrap() = json!(replacement);
        p.authorization["digest"] =
            json!(domain("orkworks.research-preparation-authorization.v1", body).unwrap());
        proof_tests::attach_proof(p);
        e.roots.insert(ATTACH, p.manifest.clone());
        let row = e.retained.rows[0]
            .entries
            .iter_mut()
            .find(|r| r.table == "research_preparation_authorizations")
            .unwrap();
        let size = retained_tests::size(row);
        row.committed = p.authorization.clone();
        row.committed.as_object_mut().unwrap().remove("lastCommit");
        assert_eq!(size, retained_tests::size(row));
        *e.retained.index[0]
            .entries
            .iter_mut()
            .find(|r| r.table == row.table)
            .unwrap() = retained_tests::entry(row);
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), valid, "{path}");
    }
}
