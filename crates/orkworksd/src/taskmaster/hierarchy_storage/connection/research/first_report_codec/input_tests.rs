use super::super::{canonical, domain, input::Before};
use super::{bind, sample};
use serde_json::{json, Value};

#[path = "history_tests.rs"]
mod history;

fn runtime(row: &Value) -> Value {
    let mut key = row["key"].clone();
    key["attachmentDigest"] = row["value"]["digest"].clone();
    key
}

// The JS views share a symbolic lastCommit. Separate the links here so the
// byte check exercises a successor, without claiming a storage transaction.
fn example() -> Value {
    let p: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-prefix-components.json"
    )))
    .unwrap();
    let mut rows = json!({
        "registry": sample(),
        "header": p["context"]["unqualifiedCommit"],
        "root": p["chain"]["startup"]["context"]["run"],
        "scope": p["chain"]["startup"]["scope"],
        "assignment": p["chain"]["assignment"],
        "parent": runtime(&p["runtimeHistory"][0]),
        "child": runtime(&p["runtimeHistory"][1]),
        "assessment": p["inputs"][0],
        "run": p["views"][2]["rows"][0],
        "inserted": p["inputs"][1],
        "updated": p["views"][3]["rows"][0],
    });
    let mut next = rows["header"].clone();
    next["commitSequence"] = json!("2");
    next["changeDigest"] = json!("b".repeat(64));
    set_origin(&mut rows, &next);
    rows
}

fn set_origin(rows: &mut Value, next: &Value) {
    for row in ["headRow", "receiptRow"] {
        rows["registry"][row]["value"]["lastCommit"] = next.clone();
    }
    for row in ["inserted", "updated"] {
        rows[row]["value"]["lastCommit"] = next.clone();
    }
}

fn before(rows: &Value) -> Before<'_> {
    Before {
        header: &rows["header"],
        root: &rows["root"],
        assignment: &rows["assignment"],
        scope: &rows["scope"],
        parent: &rows["parent"],
        child: &rows["child"],
        assessment: &rows["assessment"],
        run: &rows["run"],
    }
}

fn changes(rows: &Value) -> Option<[Value; 2]> {
    bind(&rows["registry"])?.input_changes(&before(rows), &rows["inserted"], &rows["updated"])
}

#[test]
fn matches_the_two_original_input_effects_in_the_javascript_example() {
    let rows = example();
    let [input, run] = changes(&rows).expect("the retained-file report advances the input once");
    // Independent SHA-256 over the two membership effectComparison entries,
    // excluding only the outer lastCommit of each committed value.
    assert_eq!(
        input,
        json!({
            "table":"research_control_inputs", "key":rows["inserted"]["key"],
            "beforeDigest":null,
            "afterDigest":"fa0f4d3884f83865617ff7140febdc0929b5cef1211a7ac69d6d36e618aab1dc"
        })
    );
    assert_eq!(
        run,
        json!({
            "table":"research_run_controls", "key":rows["run"]["key"],
            "beforeDigest":"0785a97f8732c72b5f6eeb2ff76d6b94243ec8dfa981895a9b5500416f947349",
            "afterDigest":"8dbb37170b5459a8ce7f29fb742d4cc4f831842b0f22cfdcc113c6cb29ae8f89"
        })
    );
}

fn reseal_input(rows: &mut Value, original: bool) {
    let (input, control) = if original {
        ("assessment", "run")
    } else {
        ("inserted", "updated")
    };
    let body = &mut rows[input]["value"]["body"];
    body.as_object_mut().unwrap().remove("inputDigest");
    let hash = domain("orkworks.preparation-input.v1", body).unwrap();
    body["inputDigest"] = json!(hash);
    rows[control]["value"]["body"]["currentInput"]["inputDigest"] = json!(hash);
}

#[test]
fn rehashing_the_child_input_cannot_reassess_or_substitute_sources() {
    for (path, value) in [
        ("/decision/inputRevision", json!(3)),
        ("/decision/reasons/0", json!("child assessment")),
        ("/decision/scope/scopeDigest", json!("7".repeat(64))),
        ("/records/0/reference/configurationId", json!("other")),
        ("/records/1/reference/captureDigest", json!("6".repeat(64))),
        ("/records/3/source/reportIdentity/reportId", json!("other")),
        ("/records/3/source/contentDigest", json!("6".repeat(64))),
        ("/records/3/source/sizeBytes", json!(1)),
        ("/records/4/reference/scopeDigest", json!("7".repeat(64))),
        ("/preparationRevision", json!(4)),
    ] {
        let mut rows = example();
        *rows["inserted"]["value"]["body"].pointer_mut(path).unwrap() = value;
        reseal_input(&mut rows, false);
        assert!(changes(&rows).is_none(), "{path}");
    }
}

#[test]
fn rejects_changes_to_ownership_producers_versions_and_commit_links() {
    for (path, value) in [
        ("/assessment/key/inputRevision", json!(1)),
        ("/assessment/value/producer/kind", json!("child")),
        (
            "/assessment/value/producer/attachmentDigest",
            json!("6".repeat(64)),
        ),
        (
            "/assessment/value/lastCommit/changeDigest",
            json!("7".repeat(64)),
        ),
        ("/parent/sessionId", json!("other-parent")),
        ("/child/attachmentDigest", json!("7".repeat(64))),
        (
            "/assignment/assignmentIdentity/childSessionId",
            json!("other-child"),
        ),
        ("/scope/captures/0/sourceId", json!("other")),
        ("/run/value/body/currentInput/inputRevision", json!(1)),
        ("/run/value/lastCommit/storageEpoch", json!("7".repeat(64))),
        ("/run/value/lastCommit/commitSequence", json!("2")),
        ("/header/commitSequence", json!("3")),
        ("/inserted/key/preparationRevision", json!(2)),
        ("/inserted/table", json!("research_run_controls")),
        ("/inserted/value/producer/sessionId", json!("other-child")),
        (
            "/inserted/value/producer/launchGeneration",
            json!("7".repeat(64)),
        ),
        ("/inserted/value/lastCommit/commitSequence", json!("3")),
        ("/updated/key/runId", json!("other-run")),
        (
            "/updated/value/body/currentInput/inputDigest",
            json!("e".repeat(64)),
        ),
        ("/updated/value/body/runVersion", json!(12)),
        ("/updated/value/body/stageContinueRequired", json!(true)),
        ("/updated/value/body/parentRuntime", Value::Null),
        ("/updated/value/body/planReferences", json!([])),
        (
            "/updated/value/lastCommit/changeDigest",
            json!("4".repeat(64)),
        ),
    ] {
        let mut rows = example();
        *rows.pointer_mut(path).unwrap() = value;
        assert!(changes(&rows).is_none(), "{path}");
    }
    let mut rows = example();
    rows["updated"]["value"]["grant"] = json!(true);
    assert!(changes(&rows).is_none());
}

fn revisions(rows: &mut Value, revision: u32) {
    for (original, input, control, n) in [
        (true, "assessment", "run", revision),
        (false, "inserted", "updated", revision + 1),
    ] {
        for k in ["preparationRevision", "inputRevision"] {
            rows[input]["key"][k] = json!(n);
            rows[input]["value"]["body"][k] = json!(n);
            rows[control]["value"]["body"]["currentInput"][k] = json!(n);
        }
        rows[input]["value"]["body"]["decision"]["inputRevision"] = json!(revision);
        reseal_input(rows, original);
    }
}

#[test]
fn old_rows_can_predate_the_header_but_the_report_must_immediately_follow_it() {
    let mut rows = example();
    rows["run"]["value"]["lastCommit"]["commitSequence"] = json!("2");
    rows["header"]["commitSequence"] = json!("3");
    let mut next = rows["header"].clone();
    next["commitSequence"] = json!("4");
    set_origin(&mut rows, &next);
    assert!(changes(&rows).is_some());

    rows["assessment"]["value"]["lastCommit"]["commitSequence"] = json!("3");
    assert!(changes(&rows).is_none());
    rows["assessment"]["value"]["lastCommit"]["commitSequence"] = json!("1");
    next["commitSequence"] = json!("5");
    set_origin(&mut rows, &next);
    assert!(changes(&rows).is_none());
    next["commitSequence"] = json!("4");
    next["storageEpoch"] = json!("e".repeat(64));
    set_origin(&mut rows, &next);
    assert!(changes(&rows).is_none());
}

fn retain(rows: &mut Value, field: &str, value: Value) {
    for control in ["run", "updated"] {
        rows[control]["value"]["body"][field] = value.clone();
    }
}

#[test]
fn plan_history_is_bounded_per_plan_and_preserved_in_submission_order() {
    let mut rows = example();
    let plan = &rows["assignment"]["plan"];
    let mut history = vec![plan.clone()];
    for n in 1..=64 {
        let mut prior = plan.clone();
        prior["planId"] = json!("retained");
        prior["planRevision"] = json!(n);
        prior["planDefinitionDigest"] = json!(format!("{n:064x}"));
        history.push(prior);
    }
    retain(&mut rows, "planReferences", json!(history));
    assert!(changes(&rows).is_some());
    rows["updated"]["value"]["body"]["planReferences"]
        .as_array_mut()
        .unwrap()
        .swap(1, 2);
    assert!(changes(&rows).is_none());
    history[1] = history[0].clone();
    retain(&mut rows, "planReferences", json!(history));
    assert!(changes(&rows).is_none());
    for (i, p) in history.iter_mut().enumerate().skip(1) {
        p["planId"] = json!(format!("plan-{i}"));
    }
    retain(&mut rows, "planReferences", json!(&history[..17]));
    assert!(changes(&rows).is_none());
}

#[test]
fn matching_controls_cannot_carry_unsupported_state_into_the_report() {
    for (field, value) in [
        ("pendingClarification", json!({})),
        ("pendingPlan", json!({})),
        ("stageContinueRequired", json!("false")),
        ("state", json!("paused")),
        ("state", json!("cancelled")),
        ("resumeTarget", json!("paused")),
        ("parentRuntime", example()["child"].clone()),
        (
            "blockers",
            json!([{"id":"stop","kind":"unknown","task":null,"detail":"why"}]),
        ),
    ] {
        let mut rows = example();
        retain(&mut rows, field, value);
        assert!(changes(&rows).is_none(), "{field}");
    }
}

#[test]
fn resolves_the_historical_parent_and_binds_the_child_generation_to_the_report() {
    let mut rows = example();
    let mut current = rows["parent"].clone();
    current["launchGeneration"] = json!("7".repeat(64));
    current["attachmentDigest"] = json!("8".repeat(64));
    retain(&mut rows, "parentRuntime", current);
    retain(&mut rows, "state", json!("blocked"));
    retain(&mut rows, "stageContinueRequired", json!(true));
    let task = rows["scope"]["task"].clone();
    retain(
        &mut rows,
        "blockers",
        json!([{"id":"stop","kind":"source-changed","task":task,"detail":"changed"}]),
    );
    assert!(changes(&rows).is_some());
    rows["child"]["launchGeneration"] = json!("7".repeat(64));
    rows["inserted"]["value"]["producer"] = rows["child"].clone();
    assert!(changes(&rows).is_none());
}

#[test]
fn last_revision_and_last_run_version_preserve_a_paused_run() {
    let mut rows = example();
    revisions(&mut rows, 63);
    for (control, version) in [("run", i32::MAX - 1), ("updated", i32::MAX)] {
        let body = &mut rows[control]["value"]["body"];
        body["runVersion"] = json!(version);
        body["state"] = json!("paused");
        body["parentRuntime"] = Value::Null;
        body["pauseReason"] = json!("parent_ended");
        body["resumeTarget"] = json!("researching");
    }
    assert!(changes(&rows).is_some());
    let mut full = rows.clone();
    revisions(&mut full, 64);
    assert!(changes(&full).is_none());
    rows["run"]["value"]["body"]["runVersion"] = json!(i32::MAX);
    rows["updated"]["value"]["body"]["runVersion"] = json!(i32::MAX as u64 + 1);
    assert!(changes(&rows).is_none());
}

#[test]
fn matching_resealed_rows_still_need_the_original_source_set_and_assessment() {
    for (path, value) in [
        ("/decision/researchNeeded", json!(false)),
        ("/decision/inputRevision", json!(1)),
        ("/decision/reasons", json!([])),
        ("/decision/reasons", json!(["z".repeat(2049)])),
        ("/goalDigest", json!("2".repeat(64))),
        ("/records/0/reference/configurationId", json!("other")),
        ("/records/1/reference/sourceId", json!("other")),
    ] {
        let mut rows = example();
        for input in ["assessment", "inserted"] {
            *rows[input]["value"]["body"].pointer_mut(path).unwrap() = value.clone();
        }
        reseal_input(&mut rows, true);
        reseal_input(&mut rows, false);
        assert!(changes(&rows).is_none(), "{path}");
    }
    for i in 0..3 {
        let mut rows = example();
        for input in ["assessment", "inserted"] {
            let records = rows[input]["value"]["body"]["records"]
                .as_array_mut()
                .unwrap();
            match i {
                0 => {
                    records.remove(1);
                }
                1 => records.swap(1, 2),
                _ => records[1] = records[2].clone(),
            }
        }
        reseal_input(&mut rows, true);
        reseal_input(&mut rows, false);
        assert!(changes(&rows).is_none());
    }
}

#[test]
fn the_added_report_must_fit_the_input_body_limit() {
    let mut rows = example();
    let body = &rows["inserted"]["value"]["body"];
    let base =
        canonical(body).unwrap().len() - canonical(&body["decision"]["reasons"]).unwrap().len();
    let empty = canonical(&json!(vec![""; 16])).unwrap().len();
    let padding = 32 * 1024 - base - empty;
    let mut reasons = vec!["x".repeat(padding / 16); 16];
    let last = padding / 16 + padding % 16;
    assert!((1..2048).contains(&last));
    for extra in 0..=1 {
        reasons[15] = "y".repeat(last + extra);
        for input in ["assessment", "inserted"] {
            rows[input]["value"]["body"]["decision"]["reasons"] = json!(reasons);
        }
        reseal_input(&mut rows, true);
        reseal_input(&mut rows, false);
        assert_eq!(
            canonical(&rows["inserted"]["value"]["body"]).unwrap().len(),
            32 * 1024 + extra
        );
        assert_eq!(changes(&rows).is_some(), extra == 0);
    }
}
