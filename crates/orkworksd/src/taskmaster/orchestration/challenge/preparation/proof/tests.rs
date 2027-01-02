use super::*;
use fixture::{bytes, parse, recipe, Packet};

fn sample(initialized: bool) -> Recipe {
    recipe(
        "run",
        "parent",
        "child",
        "attachment",
        initialized,
        &fixture::ordinary(),
        |_| {},
    )
}

fn packet() -> Packet {
    Packet::new(sample(true), sample(true))
}

fn capture() -> Capture {
    Capture {
        before: Pair {
            hierarchy_epoch: Id([31; 32]),
            ordinary_epoch: fixture::CAPTURED_EPOCH,
            revision: 14,
            header: Id([33; 32]),
            generation: 81,
        },
        reads: Id([35; 32]),
        permit: super::super::Permit {
            sidecar: Id([4; 32]),
            sequence: 8,
        },
    }
}

fn accepts(p: &Packet) -> bool {
    let c = capture();
    let at = Pair {
        revision: 15,
        header: p.header,
        generation: 82,
        ..c.before
    };
    p.proof(at)
        .verify_records(
            c,
            at,
            Versions {
                run: 7,
                plan: Some(2),
                task: Some(4),
            },
        )
        .is_ok()
}

#[test]
fn accepts_both_initial_summary_branches() {
    for initialized in [true, false] {
        assert!(accepts(&Packet::new(
            sample(initialized),
            sample(initialized)
        )));
    }
}

#[test]
fn rehashing_a_different_history_cannot_hide_missing_extra_or_reordered_changes() {
    let mut p = packet();
    let original = parse(&p.records.manifest);
    for tamper in 0..6 {
        let mut m = original.clone();
        let changes = m["changes"].as_array_mut().unwrap();
        let replaced = changes
            .iter()
            .position(|v| !v["beforeDigest"].is_null())
            .unwrap();
        match tamper {
            0 => {
                changes.remove(replaced);
            }
            1 => changes.push(changes[0].clone()),
            2 => changes.swap(0, 1),
            3 => changes[replaced]["beforeDigest"] = json!("ab".repeat(32)),
            4 => changes[0]["key"] = json!("substitute"),
            _ => changes[0]["afterDigest"] = json!("cd".repeat(32)),
        }
        p.reseal(&m);
        assert!(!accepts(&p), "change {tamper}");
    }
}

#[test]
fn each_required_insert_replacement_and_charge_needs_one_key_and_operation() {
    for n in 0..sample(true).changes.len() {
        let omit = || {
            let mut r = sample(true);
            r.changes.remove(n);
            r
        };
        assert!(!accepts(&Packet::new(omit(), omit())), "missing {n}");
    }
}

#[test]
fn links_are_checked_against_the_original_even_where_excluded_from_hashes() {
    let mut p = packet();
    for i in 0..p.records.rows.len() {
        let row = &mut p.records.rows[i];
        let old = row.value.clone();
        let mut value = parse(&old);
        if row.table == Table::Lineage {
            value["linkage"]["preparationCommit"] = Value::Null;
        } else {
            value["lastCommit"] = Value::Null;
        }
        row.value = bytes(&value);
        assert!(!accepts(&p), "link {i}");
        p.records.rows[i].value = old;
    }
    let row = p
        .records
        .rows
        .iter_mut()
        .find(|r| r.table == Table::Summary)
        .unwrap();
    let mut value = parse(&row.value);
    value["checkpoint"]["applied"]["changeDigest"] = json!("ab".repeat(32));
    row.value = bytes(&value);
    assert!(!accepts(&p));
}

#[test]
fn checked_command_fields_cannot_select_another_profile_or_origin() {
    let mut p = packet();
    let original = parse(&p.records.manifest);
    for (field, value) in [
        ("commandKind", json!("research-source-attach")),
        ("schemaVersion", json!(7)),
        ("claim", json!({})),
        ("extra", json!(null)),
        ("commitSequence", json!("015")),
        ("commitSequence", json!("18446744073709551616")),
        ("commitSequence", json!(15)),
        ("storageEpoch", json!("ab".repeat(32))),
        ("workspaceId", json!("different")),
        ("predecessor", json!(null)),
    ] {
        let mut m = original.clone();
        m[field] = value;
        p.reseal(&m);
        assert!(!accepts(&p), "{field}");
    }
}

// Fixed answers from a separate Python implementation using hashlib and
// compact sorted-key JSON for this ASCII example. The Python calculation
// constructed all 21 changes and measured the pools independently.
#[test]
fn original_lineage_and_full_commit_match_independent_version_eight_answers() {
    let p = packet();
    let manifest = parse(&p.records.manifest);
    let changes = manifest["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 21);
    let lineage = changes
        .iter()
        .find(|c| c["table"] == "ordinary_child_lineage")
        .unwrap();
    assert_eq!(
        lineage["afterDigest"],
        "d3643ea7a046a80151915ffabfbc5e8e1c491648ec01ece08f78d8179ee2bc27"
    );
    assert_eq!(
        hex::encode(p.header.0),
        "d51fbbd63713d79d7b1a6e9a06ca9a04ed0564d2bdad9c3353767ac71fca0613"
    );
    assert!(accepts(&p));
}

#[test]
fn duplicate_noncanonical_and_unknown_members_cannot_be_normalized_away() {
    let mut p = packet();
    let canonical = p.records.manifest.clone();
    p.records.manifest.insert(1, b' ');
    assert!(!accepts(&p));
    p.records.manifest = canonical;
    p.records
        .manifest
        .splice(1..1, br#""claim":null,"#.iter().copied());
    assert!(!accepts(&p));
    let mut p = packet();
    let mut commit = parse(&p.records.commit);
    commit["extra"] = Value::Null;
    p.records.commit = bytes(&commit);
    assert!(!accepts(&p));
    let mut p = packet();
    p.expected.assignment.push(b' ');
    assert!(!accepts(&p));
    let mut p = packet();
    p.records.rows[0].key.push(b' ');
    assert!(!accepts(&p));
    let mut p = packet();
    let mut row = parse(&p.records.rows[0].value);
    row["extra"] = Value::Null;
    p.records.rows[0].value = bytes(&row);
    assert!(!accepts(&p));
}

#[test]
fn supplied_origins_creation_and_assignment_must_match_the_exact_original() {
    for field in [
        "configurationId",
        "parentSessionId",
        "childSessionId",
        "reservationId",
        "taskVersion",
        "planRevision",
    ] {
        let mut p = packet();
        let mut assignment = parse(&p.expected.assignment);
        assignment[field] = if assignment[field].is_number() {
            json!(3)
        } else {
            json!("other")
        };
        p.expected.assignment = bytes(&assignment);
        assert!(!accepts(&p), "{field}");
    }
    let mut p = packet();
    p.expected.created_at.push('Z');
    assert!(!accepts(&p));
    let mut p = packet();
    p.expected.attachment_id.push('a');
    assert!(!accepts(&p));
    let mut p = packet();
    p.expected.source_digest.0[0] ^= 1;
    assert!(!accepts(&p));
    let mut p = packet();
    let prior = p
        .expected
        .changes
        .iter_mut()
        .find(|r| r.table == Table::Run)
        .unwrap();
    prior.before = Some(bytes(&json!({"schemaVersion":1,"body":{"runVersion":5}})));
    assert!(!accepts(&p));
}

#[test]
fn an_extra_missing_or_duplicate_record_cannot_stand_in_for_an_original() {
    let mut p = packet();
    let removed = p.records.rows.pop().unwrap();
    assert!(!accepts(&p));
    let duplicate = &p.records.rows[0];
    p.records.rows.push(Record {
        table: duplicate.table,
        key: duplicate.key.clone(),
        value: duplicate.value.clone(),
    });
    assert!(!accepts(&p));
    p.records.rows.push(removed);
    assert!(!accepts(&p));
}

#[test]
fn counters_keys_and_operations_must_agree_even_when_both_inputs_repeat_the_error() {
    for case in 0..11 {
        let tampered = || {
            let mut r = sample(true);
            let replace = |row: &Projection| row.table == Table::Quota && row.before.is_some();
            let row = r
                .changes
                .iter_mut()
                .find(|c| match case {
                    0..=2 => c.table == Table::Quota && c.before.is_none(),
                    3..=5 => replace(c),
                    6 => c.table == Table::Session,
                    7 => c.table == Table::Authorization,
                    8 => c.table == Table::Summary,
                    9 => c.table == Table::Task,
                    _ => c.table == Table::Launch,
                })
                .unwrap();
            let mut body = parse(&row.after);
            match case {
                0 => body["reserved"] = json!("1"),
                1 => body["used"] = json!("00"),
                2 => row.before = Some(bytes(&json!({"used":"1","reserved":"0"}))),
                3 => body["used"] = json!("18446744073709551616"),
                4 => body["used"] = json!("12100"),
                5 => row.key = bytes(&json!({"resource":"unused"})),
                6 => body["body"]["runtime"] = json!("running"),
                7 => {
                    body["body"]["intent"]["expectedCommit"]["changeDigest"] =
                        json!("ef".repeat(32))
                }
                8 => body["admission"] = json!("never-initialized"),
                9 => body["body"]["taskVersion"] = json!(8),
                _ => row.before = None,
            }
            row.after = bytes(&body);
            r
        };
        assert!(
            !accepts(&Packet::new(tampered(), tampered())),
            "case {case}"
        );
    }
}

#[test]
fn the_joint_budget_counts_keys_both_sources_and_nested_originals() {
    let mut p = packet();
    let recipe = &p.expected;
    let size = recipe.assignment.len()
        + recipe.criteria.len()
        + recipe.rubric.len()
        + recipe.created_at.len()
        + recipe.attachment_id.len()
        + 32
        + p.records.manifest.len()
        + p.records.commit.len()
        + recipe
            .changes
            .iter()
            .map(|r| {
                r.table.name().len()
                    + r.key.len()
                    + r.after.len()
                    + r.before.as_ref().map_or(0, Vec::len)
            })
            .sum::<usize>()
        + p.records
            .rows
            .iter()
            .map(|r| r.table.name().len() + r.key.len() + r.value.len())
            .sum::<usize>();
    // Exercise the byte admission check separately. Padding is not wire data.
    let n = p.records.manifest.len() + (1024 * 1024 - size);
    p.records.manifest.resize(n, 0);
    assert!(p.proof(capture().before).check_limits().is_ok());
    p.records.rows[0].key.push(1);
    assert!(p.proof(capture().before).check_limits().is_err());
}

#[test]
fn change_count_has_a_separate_inclusive_ceiling_before_parsing() {
    let mut p = packet();
    for _ in p.records.rows.len()..=4096 {
        p.expected.changes.push(Projection {
            table: Table::Quota,
            key: vec![],
            before: None,
            after: vec![],
        });
        p.records.rows.push(Record {
            table: Table::Quota,
            key: vec![],
            value: vec![],
        });
    }
    assert!(p.proof(capture().before).check_limits().is_err());
    p.expected.changes.pop();
    p.records.rows.pop();
    assert!(p.proof(capture().before).check_limits().is_ok());
}

#[test]
fn smaller_control_and_attachment_limits_survive_the_joint_budget() {
    for (table, limit) in [
        (Table::Task, 16 * 1024),
        (Table::Session, 16 * 1024),
        (Table::Launch, 32 * 1024),
        (Table::Attachment, 16 * 1024),
    ] {
        let mut p = packet();
        let i = p
            .records
            .rows
            .iter()
            .position(|r| r.table == table)
            .unwrap();
        let limit = if table == Table::Attachment {
            limit - p.records.rows[i].key.len()
        } else {
            limit
        };
        p.records.rows[i].value.resize(limit, 0);
        assert!(p.proof(capture().before).check_limits().is_ok());
        p.records.rows[i].value.push(1);
        assert!(p.proof(capture().before).check_limits().is_err());
    }
}

// Alter both supplied projections and stored originals before calculating
// either summary balance, the manifest, the commit or the excluded links.
fn altered_summary(edit: impl Fn(&mut Value)) -> Packet {
    let altered = || {
        recipe(
            "run",
            "parent",
            "child",
            "attachment",
            true,
            &fixture::ordinary(),
            &edit,
        )
    };
    Packet::new(altered(), altered())
}

#[test]
fn a_rehashed_initial_summary_cannot_name_another_subject_or_result() {
    for change in ["child", "acceptance", "assessment", "findings"] {
        let packet = altered_summary(|material| match change {
            "child" => material["assignmentIdentity"]["childSessionId"] = json!("other"),
            "acceptance" => material["accepted"]["kind"] = json!("some"),
            "assessment" => material["overall"] = json!("incomplete"),
            _ => material["requiredFindings"] = json!([{"id":"unexpected"}]),
        });
        assert!(!accepts(&packet), "summary {change}");
    }
}

#[test]
fn every_initial_outcome_must_be_unassessed_and_cover_the_original_targets_in_order() {
    for i in 0..3 {
        let packet = altered_summary(|material| {
            material["requiredOutcomes"][i]["disposition"] = json!("satisfied");
        });
        assert!(!accepts(&packet), "outcome {i}");
    }
    for change in ["missing", "extra", "optional", "reordered"] {
        let packet = altered_summary(|material| {
            let outcomes = material["requiredOutcomes"].as_array_mut().unwrap();
            match change {
                "missing" => {
                    outcomes.pop();
                }
                "extra" => outcomes.push(outcomes[0].clone()),
                "optional" => outcomes[0]["target"]["id"] = json!("evidence"),
                _ => outcomes.swap(0, 1),
            }
        });
        assert!(!accepts(&packet), "outcome {change}");
    }
}

#[test]
fn initial_material_binds_both_snapshots_and_has_no_extra_fields() {
    for field in ["criteriaSnapshotDigest", "rubricSnapshotDigest", "unknown"] {
        let packet = altered_summary(|material| material[field] = json!("87".repeat(32)));
        assert!(!accepts(&packet), "{field}");
    }
}

#[test]
fn the_criteria_and_rubric_are_independent_canonical_inputs() {
    let mut p = packet();
    let mut criteria = parse(&p.expected.criteria);
    criteria[0]["description"] = json!("A different approved question.");
    p.expected.criteria = bytes(&criteria);
    assert!(!accepts(&p));

    let mut p = packet();
    let mut rubric = parse(&p.expected.rubric);
    rubric["version"] = json!(2);
    p.expected.rubric = bytes(&rubric);
    assert!(!accepts(&p));

    for initialized in [true, false] {
        let mut p = Packet::new(sample(initialized), sample(initialized));
        p.expected.criteria.push(b' ');
        assert!(!accepts(&p));
        let mut p = Packet::new(sample(initialized), sample(initialized));
        p.expected.rubric = bytes(&json!({}));
        assert!(!accepts(&p));
    }
}
