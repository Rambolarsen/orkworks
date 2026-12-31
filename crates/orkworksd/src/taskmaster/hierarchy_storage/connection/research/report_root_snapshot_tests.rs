//! An intact run record is insufficient without its original preparation
//! and the parent row that connects it to the runtime history.
use super::*;

#[test]
fn missing_root_preparations_cannot_be_supplied_by_the_run_record() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute("DROP TABLE main.root_preparations", []).unwrap();
    assert!(!accepted(&e, &mut db));
}

#[test]
fn missing_parent_attachments_cannot_be_supplied_by_the_runtime_history() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    db.execute("DROP TABLE main.parent_attachments", [])
        .unwrap();
    assert!(!accepted(&e, &mut db));
}

fn original() -> Example {
    example(vec![], |_| {})
}

fn changed_source(alter: impl Fn(&mut Value)) -> Example {
    with_sources(
        vec![],
        initial_runs(&[]),
        |_, root| alter(&mut root.source),
        |_, _| {},
    )
}

#[test]
fn a_source_or_parent_omitted_in_sql_breaks_the_join_even_for_other_runs() {
    let e = custody::citations::cited(|_| {});
    for table in ["root_preparations", "parent_attachments"] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        let keys: Vec<_> = e.retained.rows[0]
            .entries
            .iter()
            .filter(|r| r.table == table)
            .map(|r| canonical(&r.key).unwrap())
            .collect();
        assert_eq!(keys.len(), 3);
        for key in keys {
            let mut db = snapshot(&e);
            assert_eq!(
                db.execute(&format!("DELETE FROM main.{table} WHERE key=?1"), [key])
                    .unwrap(),
                1
            );
            assert!(!accepted(&e, &mut db), "{table}");
        }
    }
}

#[test]
fn only_the_complete_original_table_can_supply_the_source_and_parent() {
    let e = original();
    for table in ["root_preparations", "parent_attachments"] {
        let mut db = snapshot(&e);
        db.execute_batch(&format!(
            "CREATE TEMP TABLE {table} AS SELECT * FROM main.{table} WHERE 0"
        ))
        .unwrap();
        assert!(accepted(&e, &mut db));
        db.execute_batch(&format!("INSERT INTO main.{table} SELECT x'22657874726122', value, last_commit, sequence FROM main.{table}")).unwrap();
        assert!(!accepted(&e, &mut db), "{table}");
        for mutation in [
            "key=CAST(key AS TEXT)",
            "value=CAST(value AS TEXT)",
            "last_commit=CAST(last_commit AS TEXT)",
            "value=CAST(value || x'20' AS BLOB)",
            "sequence=1",
            "last_commit=x'00'",
        ] {
            let mut db = snapshot(&e);
            assert_eq!(
                db.execute(&format!("UPDATE main.{table} SET {mutation}"), [])
                    .unwrap(),
                1
            );
            assert!(!accepted(&e, &mut db), "{table} {mutation}");
        }
    }
}

#[test]
fn the_excluded_receipt_link_must_equal_the_source_insertion() {
    let e = original();
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    evidence::replace(&db, "root_preparations", &e.selector["key"], |v| {
        v["receipt"]["commit"] = e.local.p.approved.plan_commit.clone();
    });
    assert!(!accepted(&e, &mut db));
}

#[test]
fn the_approval_and_receipt_must_reconstruct_the_same_draft() {
    assert!(original().read(&mut Budget::new()).is_some());
    for path in [
        "/approval/draftId",
        "/approval/sidecarGeneration",
        "/approval/reviewContextId",
        "/approval/approvalId",
        "/approval/draftDigest",
        "/approval/requestDigest",
        "/receipt/approvalId",
        "/receipt/draftDigest",
        "/receipt/requestDigest",
        "/receipt/rootAssignmentIdentity/rootAssignmentId",
        "/receipt/rootAssignmentIdentity/bootstrapId",
        "/receipt/runDefinitionDigest",
        "/receipt/bootstrapConfigurationDigest",
        "/runDefinition/goal",
        "/bootstrap/renderedInstructions",
    ] {
        let e = changed_source(|s| *s.pointer_mut(path).unwrap() = json!("e".repeat(64)));
        assert!(e.local.verify().is_some(), "{path}");
        assert!(e.read(&mut Budget::new()).is_none(), "{path}");
    }
}

#[test]
fn the_same_invalid_request_digest_in_both_places_is_not_enough() {
    let e = changed_source(|s| {
        for name in ["approval", "receipt"] {
            s[name]["requestDigest"] = json!("1".repeat(64));
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn admission_must_consume_the_draft_and_reserve_the_original_parent() {
    for (at, table, field) in [
        (ADMIT, "root_drafts", "beforeDigest"),
        (ADMIT, "root_preparations", "afterDigest"),
        (ADMIT, "parent_attachments", "afterDigest"),
        (START, "parent_attachments", "beforeDigest"),
        (START, "parent_attachments", "afterDigest"),
    ] {
        for omit in [false, true] {
            let e = with_proofs(vec![], |seq, m| {
                if seq == at {
                    let changes = m["changes"].as_array_mut().unwrap();
                    let i = changes.iter().position(|c| c["table"] == table).unwrap();
                    if omit {
                        changes.remove(i);
                    } else {
                        changes[i][field] = json!("9".repeat(64));
                    }
                }
            });
            assert!(e.local.verify().is_some());
            assert!(
                e.read(&mut Budget::new()).is_none(),
                "{table} {at} {field} {omit}"
            );
        }
    }
}

#[test]
fn no_substitute_generation_can_claim_the_recorded_parent_start() {
    let e = with_sources(
        vec![],
        initial_runs(&[]),
        |_, root| {
            root.parents[0].1["attachment"]["launchGeneration"] = json!("5".repeat(64));
        },
        |_, _| {},
    );
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn evaluations_must_use_the_root_ids_from_the_retained_source() {
    for key in ["rootAssignmentId", "bootstrapId"] {
        let e = custody::citations::cited(|b| b["assignmentIdentity"][key] = json!("different"));
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{key}");
    }
}

#[test]
fn reindexing_a_changed_capability_artifact_cannot_change_approved_bytes() {
    for both in [false, true] {
        let mut e = original();
        let corrupt = |inventory: &mut Retained| {
            let row = inventory.rows[0]
                .entries
                .iter_mut()
                .find(|r| r.table == "preparation_artifacts")
                .unwrap();
            let original = row.committed["contentBase64"].as_str().unwrap();
            let mut bytes = original.as_bytes().to_vec();
            bytes[0] = if bytes[0] == b'A' { b'B' } else { b'A' };
            row.committed["contentBase64"] = json!(String::from_utf8(bytes).unwrap());
            let new = retained_tests::entry(row);
            let entry = inventory.index[0]
                .entries
                .iter_mut()
                .find(|entry| entry.table == new.table && entry.key == new.key)
                .unwrap();
            *entry = new;
        };
        corrupt(&mut e.retained);
        if both {
            // A comparison with the earlier copy alone cannot catch this.
            corrupt(&mut e.local.p.inventory.as_mut().unwrap().retained);
        }
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

#[test]
fn the_earlier_snapshot_cannot_lose_an_attached_runtime_and_its_charge() {
    for local in [true, false] {
        let mut e = example(origins::other_run(), |_| {});
        assert!(e.read(&mut Budget::new()).is_some());
        let p = &mut e.local.p;
        let earlier = &mut p.inventory.as_mut().unwrap().retained;
        let pos = earlier.rows[0]
            .entries
            .iter()
            .position(|r| {
                r.table == "research_runtime_attachments" && (r.run == e.selector["key"]) == local
            })
            .unwrap();
        let row = earlier.rows[0].entries.remove(pos);
        earlier.rows[1].offset -= 1;
        let pos = earlier.index[0]
            .entries
            .iter()
            .position(|r| r.table == row.table && r.key == canonical(&row.key).unwrap())
            .unwrap();
        earlier.index[0].entries.remove(pos);
        earlier.index[1].offset -= 1;
        let pool = &mut p.retained_usage.as_mut().unwrap().control;
        pool.workspace -= retained_tests::size(&row);
        if local {
            pool.run -= retained_tests::size(&row);
        }
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "local {local}");
    }
}

#[test]
fn a_historical_report_needs_a_parent_already_attached_before_publication() {
    for first in [None, Some(H), Some(PEER_START)] {
        let rows = origins::other_run();
        let runs = initial_runs(&rows);
        let e = with_sources(
            rows,
            runs,
            |row, root| {
                if row.key["runId"] == custody::owners::PEER {
                    root.parents.clear();
                    if let Some(seq) = first {
                        root.start_peer(seq, "c", "d");
                    }
                }
            },
            |_, _| {},
        );
        assert!(e.local.verify().is_some());
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            first == Some(PEER_START),
            "{first:?}"
        );
    }
}

#[test]
fn a_resume_after_preparation_replaces_the_actual_prior_attachment() {
    for invalid in [false, true] {
        let rows = origins::other_run();
        let runs = initial_runs(&rows);
        let e = with_sources(
            rows,
            runs,
            |row, root| {
                if row.key["runId"] == custody::owners::PEER {
                    // The newer key sorts before the original in SQLite.
                    root.start_peer(H, "0", "1");
                }
            },
            |seq, manifest| {
                if invalid && seq == H {
                    let changes = manifest["changes"].as_array_mut().unwrap();
                    let parent = changes
                        .iter_mut()
                        .find(|c| c["table"] == "parent_attachments")
                        .unwrap();
                    parent["beforeDigest"] = json!("e".repeat(64));
                }
            },
        );
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), !invalid);
    }
}

#[test]
fn preparation_cannot_substitute_an_unrecorded_parent_for_its_authority() {
    let mut e = original();
    let p = &mut e.local.p;
    let intent = &mut p.authorization["body"]["intent"];
    let mut other = intent["authority"]["parentRuntime"].clone();
    other["attachmentDigest"] = json!("9".repeat(64));
    intent["authority"]["parentRuntime"] = other.clone();
    intent["controls"]["run"]["value"]["body"]["parentRuntime"] = other.clone();
    intent["controls"]["launch"]["value"]["body"]["admission"]["parentRuntime"] = other;
    let earlier = &mut p.inventory.as_mut().unwrap().retained;
    for name in ["run", "launch"] {
        let control = &intent["controls"][name];
        let row = earlier.rows[0]
            .entries
            .iter_mut()
            .find(|r| r.table == control["table"].as_str().unwrap() && r.key == control["key"])
            .unwrap();
        row.committed["body"] = control["value"]["body"].clone();
        let replacement = retained_tests::entry(row);
        let entry = earlier.index[0]
            .entries
            .iter_mut()
            .find(|r| r.table == replacement.table && r.key == replacement.key)
            .unwrap();
        *entry = replacement;
    }
    p.authorization["digest"] = json!(domain(
        "orkworks.research-preparation-authorization.v1",
        &p.authorization["body"]
    )
    .unwrap());
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_relinked_source_or_parent_needs_its_exact_last_write() {
    let e = original();
    for table in ["root_preparations", "parent_attachments"] {
        let mut db = snapshot(&e);
        let row = e.retained.rows[0]
            .entries
            .iter()
            .find(|r| r.table == table)
            .unwrap();
        evidence::replace(&db, table, &row.key, |v| {
            let link = &e.local.p.approved.plan_commit;
            v["lastCommit"] = link.clone();
            if table == "root_preparations" {
                v["receipt"]["commit"] = link.clone();
            }
        });
        assert!(!accepted(&e, &mut db), "{table}");
    }
}

#[test]
fn an_unmatched_parent_write_cannot_hide_between_start_and_publication() {
    for replace in [true, false] {
        let e = with_proofs(vec![], |seq, m| {
            if seq == H {
                let change = json!({
                    "table":"parent_attachments",
                    "key":if replace { "parent-1" } else { "unrelated" },
                    "beforeDigest":replace.then(|| "8".repeat(64)),
                    "afterDigest":"7".repeat(64)
                });
                m["changes"].as_array_mut().unwrap().push(change);
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none());
    }
}
