//! The approved source can reconstruct the consumed draft, but only the
//! stored artifacts refer back to the commit that actually created it.
use super::super::roots;
use super::*;

#[test]
fn both_draft_and_artifact_ranges_must_exist_even_after_admission() {
    let e = example(vec![], |_| {});
    for table in ["root_drafts", "preparation_artifacts"] {
        let mut db = snapshot(&e);
        assert!(accepted(&e, &mut db));
        db.execute_batch(&format!("DROP TABLE IF EXISTS main.{table}"))
            .unwrap();
        assert!(!accepted(&e, &mut db), "{table}");
    }
}

#[test]
fn an_unaccounted_draft_write_cannot_follow_admission() {
    let e = with_proofs(vec![], |seq, manifest| {
        if seq == H {
            manifest["changes"].as_array_mut().unwrap().push(json!({
                "table":"root_drafts", "key":"workspace-1",
                "beforeDigest":null, "afterDigest":"c".repeat(64)
            }));
        }
    });
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn identically_undercharging_both_sides_of_publication_is_unavailable() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let occurrence = e.retained.rows[0]
        .entries
        .iter()
        .find(|r| r.table == "preparation_artifacts")
        .unwrap();
    let size = retained_tests::size(occurrence);
    for usage in [&mut e.before, &mut e.after] {
        usage.preparation.run -= size;
        usage.preparation.workspace -= size;
    }
    assert!(e.read(&mut Budget::new()).is_none());
}

fn peer_draft(pending: bool, created: u64) -> Example {
    with_peer(|root| {
        root.draft_at = created;
        root.pending = pending;
    })
}

fn with_peer(alter: impl Fn(&mut roots::Root)) -> Example {
    let mut runs = initial_runs(&[]);
    runs.push((PRIOR, custody::owners::peer()));
    with_sources(
        vec![],
        runs,
        |seed, root| {
            if seed.key["runId"] == custody::owners::PEER {
                alter(root);
            }
        },
        |_, _| {},
    )
}

#[test]
fn a_pending_peer_keeps_each_occurrence_and_its_original_charge() {
    let e = peer_draft(true, PEER_DRAFT);
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    // The independent target-draft vector uses five references to four
    // contents and charges 19,259 bytes for this run.
    assert_eq!(
        e.before.preparation.workspace - e.before.preparation.run,
        19_259
    );
    let artifacts: Vec<_> = e.retained.rows[0]
        .entries
        .iter()
        .filter(|r| r.table == "preparation_artifacts" && r.run["runId"] == custody::owners::PEER)
        .collect();
    assert_eq!(artifacts.len(), 5);
    let repeated: Vec<_> = artifacts
        .iter()
        .filter(|r| {
            artifacts
                .iter()
                .any(|other| r.key != other.key && r.committed == other.committed)
        })
        .collect();
    assert_eq!(repeated.len(), 2);
    for row in repeated {
        let mut db = snapshot(&e);
        assert_eq!(
            db.execute(
                "DELETE FROM main.preparation_artifacts WHERE key=?1",
                [canonical(&row.key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db));
    }
    db.execute("DELETE FROM main.root_drafts", []).unwrap();
    assert!(!accepted(&e, &mut db));
}

#[test]
fn original_creation_and_consumption_need_the_exact_same_draft() {
    for table in ["root_drafts", "preparation_artifacts"] {
        for case in 0..4 {
            let e = with_proofs(vec![], |seq, m| {
                if seq != DRAFT {
                    return;
                }
                let changes = m["changes"].as_array_mut().unwrap();
                let i = changes.iter().position(|r| r["table"] == table).unwrap();
                match case {
                    0 => {
                        changes.remove(i);
                    }
                    1 => changes[i]["beforeDigest"] = json!("0".repeat(64)),
                    2 => changes[i]["afterDigest"] = json!("9".repeat(64)),
                    _ => changes[i]["key"] = json!("foreign"),
                }
            });
            assert!(e.local.verify().is_some());
            assert!(e.read(&mut Budget::new()).is_none(), "{table} case {case}");
        }
    }
}

#[test]
fn each_preparation_charge_has_a_direct_effect_and_an_original_link() {
    for (at, resource, owner) in [
        (1, "preparation-run-count", "workspace"),
        (DRAFT, "preparation-retained-bytes", "run"),
        (DRAFT, "preparation-retained-bytes", "workspace"),
        (DRAFT, "preparation-run-count", "workspace"),
        (ADMIT, "preparation-retained-bytes", "run"),
        (ADMIT, "preparation-retained-bytes", "workspace"),
        (START, "preparation-retained-bytes", "run"),
        (START, "preparation-retained-bytes", "workspace"),
    ] {
        let e = with_proofs(vec![], |seq, m| {
            if seq == at {
                let row = m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| {
                        r["key"]["resource"] == resource && r["key"]["owner"]["kind"] == owner
                    })
                    .unwrap();
                row["afterDigest"] = json!("a".repeat(64));
            }
        });
        assert!(e.local.verify().is_some());
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "{at} {owner} {resource}"
        );
    }
}

#[test]
fn neither_a_foreign_command_nor_a_partial_prepare_can_supply_the_draft() {
    for case in 0..4 {
        let e = with_proofs(vec![], |seq, m| {
            if seq == DRAFT {
                match case {
                    0 => m["commandKind"] = json!("root-draft-cancel"),
                    1 => m["claim"] = json!({}),
                    2 => {
                        m["changes"].as_array_mut().unwrap().pop();
                    }
                    _ => m["changes"].as_array_mut().unwrap().push(json!({
                        "table":"payloads","key":"foreign","beforeDigest":null,
                        "afterDigest":"4".repeat(64)
                    })),
                }
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "case {case}");
    }
}

#[test]
fn a_prepare_and_admission_on_opposite_sides_of_child_preparation_preserve_the_draft() {
    let mut e = peer_draft(false, PEER_DRAFT);
    assert!(e.read(&mut Budget::new()).is_some());
    let pending = &mut e.local.p.inventory.as_mut().unwrap().retained;
    let row = pending.rows[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "root_drafts")
        .unwrap();
    let old = retained_tests::size(row);
    row.committed["draft"]["draftDigest"] = json!("7".repeat(64));
    assert_eq!(old, retained_tests::size(row));
    let index = pending.index[0]
        .entries
        .iter_mut()
        .find(|r| r.table == "root_drafts")
        .unwrap();
    *index = retained_tests::entry(row);
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_pending_draft_after_child_preparation_needs_no_earlier_copy() {
    let e = peer_draft(true, PRIOR);
    assert!(e.read(&mut Budget::new()).is_some());
    assert!(!e
        .local
        .p
        .inventory
        .as_ref()
        .unwrap()
        .retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .any(|r| r.table == "root_drafts"));
}

#[test]
fn an_artifact_link_must_keep_the_creation_commit_in_every_column() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let artifact = e.retained.rows[0]
        .entries
        .iter()
        .find(|r| r.table == "preparation_artifacts")
        .unwrap();
    evidence::replace(&db, artifact.table, &artifact.key, |v| {
        v["lastCommit"] = e.selector["value"]["lastCommit"].clone();
    });
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_extra_physical_occurrence_or_broken_link_cannot_hide_behind_the_index() {
    let e = peer_draft(true, PEER_DRAFT);
    for table in ["preparation_artifacts", "root_drafts"] {
        let mut db = snapshot(&e);
        db.execute_batch(&format!(
            "CREATE TEMP TABLE {table} AS SELECT * FROM main.{table} WHERE 0"
        ))
        .unwrap();
        assert!(accepted(&e, &mut db));
        db.execute_batch(&format!("INSERT INTO main.{table} SELECT x'22657874726122', value, last_commit, sequence FROM main.{table} LIMIT 1")).unwrap();
        assert!(!accepted(&e, &mut db));
        for update in [
            "key=CAST(key AS TEXT)",
            "value=CAST(value AS TEXT)",
            "last_commit=CAST(last_commit AS TEXT)",
            "value=CAST(value || x'20' AS BLOB)",
            "last_commit=x'00'",
            "sequence=sequence+1",
        ] {
            let mut db = snapshot(&e);
            assert!(
                db.execute(&format!("UPDATE main.{table} SET {update}"), [])
                    .unwrap()
                    > 0
            );
            assert!(!accepted(&e, &mut db), "{table} {update}");
        }
    }
}

#[test]
fn missing_or_restamped_preparation_counters_in_storage_fail_closed() {
    let e = peer_draft(true, PEER_DRAFT);
    assert!(e.read(&mut Budget::new()).is_some());
    assert_eq!(e.drafts.balances.len(), 4);
    for key in e.drafts.balances.keys() {
        let mut db = snapshot(&e);
        assert_eq!(
            db.execute(
                "DELETE FROM quota_usage WHERE key=?1",
                [canonical(key).unwrap()]
            )
            .unwrap(),
            1
        );
        assert!(!accepted(&e, &mut db), "{key}");
        let mut db = snapshot(&e);
        evidence::replace(&db, "quota_usage", key, |v| {
            v["lastCommit"] = e.before.predecessor.clone()
        });
        assert!(!accepted(&e, &mut db), "{key}");
    }
}

#[test]
fn matching_indexes_proofs_and_counters_cannot_authorize_altered_artifacts() {
    // Change the occurrence before building either checkpoint, its SQL
    // columns, the prepare manifest or the independent charge history.
    for pending in [true, false] {
        for case in [
            "content",
            "encoding",
            "size",
            "digest",
            "reference",
            "missing",
        ] {
            let e = with_peer(|root| {
                root.pending = pending;
                let row = &mut root.artifacts[0];
                match case {
                    "content" => {
                        let mut encoded =
                            row.committed["contentBase64"].as_str().unwrap().to_owned();
                        let other = if encoded.starts_with('A') { "B" } else { "A" };
                        encoded.replace_range(0..1, other);
                        row.committed["contentBase64"] = json!(encoded);
                    }
                    "encoding" => row.committed["contentBase64"] = json!("%%%%"),
                    "size" => row.committed["sizeBytes"] = json!("1"),
                    "digest" => row.committed["contentDigest"] = json!("7".repeat(64)),
                    "reference" => row.key["referenceId"] = json!("unlisted"),
                    "missing" => {
                        root.artifacts.remove(0);
                    }
                    _ => unreachable!(),
                }
            });
            assert!(e.local.verify().is_some(), "{case} pending {pending}");
            assert!(
                e.read(&mut Budget::new()).is_none(),
                "{case} pending {pending}"
            );
        }
    }
}

#[test]
fn a_pending_draft_needs_its_seal_and_closed_envelope_without_an_admission_receipt() {
    for case in ["seal", "extra", "identity", "version"] {
        let e = with_peer(|root| {
            root.pending = true;
            match case {
                "seal" => root.draft["draft"]["draftDigest"] = json!("7".repeat(64)),
                "extra" => root.draft["extra"] = json!(null),
                "identity" => root.draft["draft"]["parentSessionId"] = json!("other-parent"),
                "version" => root.draft["schemaVersion"] = json!(2),
                _ => unreachable!(),
            }
        });
        assert!(e.local.verify().is_some(), "{case}");
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn two_drafts_cannot_overlap_even_if_both_checkpoints_show_at_most_one() {
    for at in [PEER_ADMIT, PRIOR] {
        let mut runs = initial_runs(&[]);
        runs.push((at, custody::owners::peer()));
        runs.push((
            SUBJECT_ADMIT,
            custody::owners::seed(&roots::source(roots::SUBJECT)["runDefinition"]),
        ));
        let e = with_runs(vec![], runs, |_, _| {});
        assert!(e.local.verify().is_some());
        assert_eq!(e.read(&mut Budget::new()).is_some(), at == PEER_ADMIT);
    }
}

#[test]
fn an_unlisted_run_cannot_supply_an_extra_physical_preparation_counter() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let key = json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},
        "resource":"preparation-retained-bytes"});
    let link = e.proof_link(DRAFT);
    let value = json!({"used":"1","reserved":"0","lastCommit":link});
    insert(
        &db,
        "quota_usage",
        &canonical(&key).unwrap(),
        &canonical(&value).unwrap(),
        &link,
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_equal_size_parent_resume_cannot_restamp_preparation_usage() {
    let rows = origins::other_run();
    let runs = initial_runs(&rows);
    let e = with_sources(
        rows,
        runs,
        |row, root| {
            if row.key["runId"] == custody::owners::PEER {
                root.start_peer(H, "0", "1");
            }
        },
        |_, _| {},
    );
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let key = json!({"owner":{"kind":"run","workspaceId":"workspace-1","runId":custody::owners::PEER},
        "resource":"preparation-retained-bytes"});
    assert_eq!(e.drafts.balances[&key].0, PEER_START);
    evidence::replace(&db, "quota_usage", &key, |v| {
        v["lastCommit"] = e.proof_link(H)
    });
    assert!(!accepted(&e, &mut db));
}
