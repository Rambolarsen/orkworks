use super::*;

#[test]
fn supplied_report_rows_must_form_complete_accepted_versions() {
    let complete = example(other_run(), |_| {});
    assert!(complete.read(&mut Budget::new()).is_some());

    for i in 0..3 {
        // Adjust the index, balances, manifest and links together. Each
        // surviving row still has a valid direct proof of its own.
        let mut rows = other_run();
        let omitted = rows.remove(i);
        let partial = example(rows, |_| {});
        assert!(partial.local.verify().is_some());
        assert!(
            partial.read(&mut Budget::new()).is_none(),
            "missing {}",
            omitted.table
        );
    }
}

#[test]
fn an_individually_proven_receipt_must_bind_the_original_request() {
    let mut rows = other_run();
    rows[2].committed["expectedTaskVersion"] = json!(8);
    let e = example(rows, |_| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn independent_proofs_and_balances_cannot_hide_a_broken_registry_join() {
    for (row, path, value) in [
        (0, "/digest", json!("2".repeat(64))),
        (0, "/body/reportId", json!("detached")),
        (1, "/head/reportVersion", json!(2)),
        (1, "/head/reportId", json!("another")),
        (1, "/head/contentDigest", json!("c".repeat(64))),
        (2, "/operation", json!("correctResearchReport")),
        (2, "/expectedRunVersion", json!(1)),
        (2, "/expectedReportHead", json!({})),
        (2, "/response/acceptedHead/reportVersion", json!(8)),
        (2, "/requestDigest", json!("b".repeat(64))),
    ] {
        let mut rows = other_run();
        *rows[row].committed.pointer_mut(path).unwrap() = value;
        let e = example(rows, |_| {});
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{path}");
    }
}

// Two individually sealed versions, with the first accepted before the
// preparation snapshot and an unrelated gap before the correction at H.
fn corrected(
    child: bool,
    change_request: impl FnOnce(&mut Value),
    alter: impl Fn(&mut Vec<Value>),
) -> Example {
    let first = other_run();
    let effects: Vec<_> = first.iter().map(insertion_of).collect();
    let mut second = other_run();
    let mut request = json!({"schemaVersion":1,"operation":"correctResearchReport",
        "stream":first[1].key,"expectedTaskVersion":null,"expectedRunVersion":18,
        "expectedReportHead":first[1].committed["head"],"report":first[0].committed["body"]});
    request["report"]["reportVersion"] = json!(2);
    if child {
        request["operation"] = json!("submitResearchReport");
        request["expectedTaskVersion"] = json!(7);
        request["expectedRunVersion"] = Value::Null;
        request["report"]["launchGeneration"] = json!("a".repeat(64));
    } else {
        request["report"]["author"]["kind"] = json!("user");
    }
    change_request(&mut request);
    let r = &mut request["report"];
    r.as_object_mut().unwrap().remove("contentDigest");
    let digest = domain("orkworks.research-report.v1", r).unwrap();
    r["contentDigest"] = json!(digest);
    for field in [
        "reportId",
        "reportVersion",
        "launchGeneration",
        "sidecarGeneration",
    ] {
        second[0].key["identity"][field] = r[field].clone();
    }
    second[0].committed = json!({"body":r,"digest":digest});
    let head =
        json!({"reportId":r["reportId"],"reportVersion":r["reportVersion"],"contentDigest":digest});
    second[1].committed["head"] = head.clone();
    second[2].key["reportVersion"] = r["reportVersion"].clone();
    let receipt = &mut second[2].committed;
    for field in [
        "operation",
        "expectedTaskVersion",
        "expectedRunVersion",
        "expectedReportHead",
    ] {
        receipt[field] = request[field].clone();
    }
    receipt["response"]["acceptedHead"] = head;
    receipt["requestDigest"] =
        json!(domain("orkworks.research-report-request.v1", &request).unwrap());

    let mut rows = other_run();
    rows.remove(1);
    rows.extend(second);
    let mut e = earlier_report(rows, vec![], |changes| {
        let head = changes
            .iter_mut()
            .find(|v| v["table"] == "report_heads")
            .unwrap();
        head["beforeDigest"] = effects[1]["afterDigest"].clone();
        alter(changes);
    });
    for table in ["objects", "report_receipts"] {
        let entries = &mut e.report_rows.get_mut(table).unwrap()[0].entries;
        entries.reverse();
    }
    for row in first {
        add_prepared(&mut e, row);
    }
    e
}

#[test]
fn the_explicit_head_requires_its_complete_prefix_and_original_cas() {
    for child in [true, false] {
        let mut e = corrected(child, |_| {}, |_| {});
        let original = e.read(&mut Budget::new()).unwrap();
        let later = reassess(&mut e.local);
        e.local.proofs.insert(LATER, later);
        for _ in 0..2 {
            let binding = e.read(&mut Budget::new()).unwrap();
            assert_eq!(binding.response, original.response);
            assert_eq!(binding.request, original.request);
        }
    }

    // The digest of every surviving report, request, row and proof is valid.
    for (path, value) in [
        ("/report/schemaVersion", json!(2)),
        ("/report/reportId", json!("other")),
        ("/report/reportVersion", json!(3)),
        ("/report/launchGeneration", json!("e".repeat(64))),
        ("/report/sidecarGeneration", json!("f".repeat(64))),
        ("/expectedReportHead", Value::Null),
        ("/expectedReportHead/contentDigest", json!("d".repeat(64))),
        ("/expectedRunVersion", json!(0)),
        ("/expectedRunVersion", json!(2_147_483_648_u64)),
        ("/expectedTaskVersion", json!(7)),
        ("/operation", json!("submitResearchReport")),
    ] {
        let e = corrected(
            false,
            |request| *request.pointer_mut(path).unwrap() = value,
            |_| {},
        );
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{path}");
    }
}

#[test]
fn a_correction_keeps_the_original_charge_across_an_unrelated_gap() {
    let clean = corrected(false, |_| {}, |_| {});
    assert!(clean.read(&mut Budget::new()).is_some());
    for owner in ["run", "workspace"] {
        let e = corrected(
            false,
            |_| {},
            |changes| {
                let change = changes
                    .iter_mut()
                    .find(|c| {
                        c["key"]["resource"] == "report-retained-bytes"
                            && c["key"]["owner"]["kind"] == owner
                    })
                    .unwrap();
                change["beforeDigest"] = json!("f".repeat(64));
            },
        );
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{owner}");
    }
}

#[test]
fn a_gap_cannot_hide_a_forged_or_missing_head_transition() {
    for case in 0..5 {
        let e = corrected(
            false,
            |_| {},
            |changes| {
                let index = changes
                    .iter()
                    .position(|c| c["table"] == "report_heads")
                    .unwrap();
                match case {
                    0 => changes[index]["beforeDigest"] = Value::Null,
                    1 => changes[index]["beforeDigest"] = json!("e".repeat(64)),
                    2 => {
                        changes.remove(index);
                    }
                    _ => {
                        let table = if case == 3 {
                            "objects"
                        } else {
                            "report_receipts"
                        };
                        let immutable = changes.iter_mut().find(|c| c["table"] == table).unwrap();
                        immutable["beforeDigest"] = json!("b".repeat(64));
                    }
                }
            },
        );
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "{case}");
    }
}

#[test]
fn captured_bytes_and_uncited_source_profiles_are_required() {
    for table in ["objects", "report_heads", "report_receipts"] {
        for key in [false, true] {
            let mut e = example(other_run(), |_| {});
            let row = &mut e.report_rows.get_mut(table).unwrap()[0].entries[0];
            let bytes = if key { &mut row.0 } else { &mut row.1 };
            bytes.push(b' ');
            assert!(e.read(&mut Budget::new()).is_none(), "{table} key={key}");
        }
    }
    let mut e = example(other_run(), |_| {});
    e.custody.profiles = capture(&e.retained.rows[0].view, vec![]);
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_generic_head_cannot_compete_with_a_retained_compact_head() {
    let mut rows = other_run();
    let mut other = prior(
        "heads",
        json!({"kind":"research-report","identity":rows[1].key}),
    );
    other.run = rows[1].run.clone();
    rows.push(other);
    let e = example(rows, |_| {});
    assert!(e.local.verify().is_some());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn direct_proofs_cannot_install_a_second_head_for_a_retained_stream() {
    let rows = other_run();
    let key = json!({"kind":"research-report","identity":rows[1].key});
    for at in [H, PUBLISH] {
        let e = with_proofs(other_run(), |seq, m| {
            if seq == at {
                m["changes"].as_array_mut().unwrap().push(
                    json!({"table":"heads","key":key,"beforeDigest":null,"afterDigest":"b".repeat(64)})
                );
            }
        });
        assert!(e.local.verify().is_some());
        assert!(e.read(&mut Budget::new()).is_none(), "commit {at}");
    }
}
