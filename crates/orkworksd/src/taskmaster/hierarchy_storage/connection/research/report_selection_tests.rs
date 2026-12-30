use super::super::super::first_report_codec::StoredReport;
use super::*;

#[path = "report_proof_tests.rs"]
mod report_proofs;

fn runtime(row: &Value) -> Value {
    let mut key = row["key"].clone();
    key["attachmentDigest"] = row["value"]["digest"].clone();
    key
}

// These component packets share symbolic links. Give them distinct positions
// relative to the test preparation, without asserting any publication proof.
fn selection() -> (ResearchPreparation, Consumers, Value) {
    // Preparation at 7, then spawn intent and successful spawn.
    selection_at(9)
}

fn selection_at(header: u64) -> (ResearchPreparation, Consumers, Value) {
    let mut p = fixture();
    let (prefix, registry) = vectors();
    let (view, mut consumers) = ranges(&prefix, &registry, header);
    let mut origin = view.predecessor.clone();
    origin["commitSequence"] = json!((header + 1).to_string());
    origin["changeDigest"] = json!("b".repeat(64));
    let mut rows = json!({
        "header":view.predecessor,
        "root":prefix["chain"]["startup"]["context"]["run"],
        "assignment":prefix["chain"]["assignment"],
        "scope":prefix["chain"]["startup"]["scope"],
        "parent":runtime(&prefix["runtimeHistory"][0]),
        "child":runtime(&prefix["runtimeHistory"][1]),
        "assessment":prefix["inputs"][0],
        "run":prefix["views"][2]["rows"][0],
        "registry":registry["registryComponents"],
    });
    rows["run"]["value"]["lastCommit"] = view.predecessor;
    coverage::capture(&mut p, &mut consumers, &mut rows, vec![]);
    for name in ["receiptRow", "headRow"] {
        rows["registry"][name]["value"]["lastCommit"] = origin.clone();
    }
    for change in registry["effectComparison"]["changes"].as_array().unwrap() {
        let mut row = json!({"table":change["location"]["table"],"key":change["location"]["key"]});
        row["value"] = change["after"].clone();
        row["value"]["lastCommit"] = origin.clone();
        rows["after"][change["location"]["table"].as_str().unwrap()] = row;
    }
    (p, consumers, rows)
}

fn binding(rows: &Value) -> Binding {
    let registry = &rows["registry"];
    let head = &registry["headRow"];
    let receipt = &registry["receiptRow"];
    let child = &rows["child"];
    let questions: Vec<_> = rows["scope"]["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| &q["questionId"])
        .collect();
    let profile = json!({
        "stream":registry["request"]["stream"],
        "lineage":{"sidecarGeneration":child["sidecarGeneration"],"launchGeneration":child["launchGeneration"]},
        "questionIds":questions,"captures":[]
    });
    StoredReport {
        descriptor: &canonical(&registry["request"]["report"]).unwrap(),
        head_key: &canonical(&head["key"]).unwrap(),
        head: &canonical(&head["value"]).unwrap(),
        receipt_key: &canonical(&receipt["key"]).unwrap(),
        receipt: &canonical(&receipt["value"]).unwrap(),
    }
    .bind(&profile, 7, &head["value"]["lastCommit"])
    .unwrap()
}

fn check(
    p: &ResearchPreparation,
    consumers: &Consumers,
    rows: &Value,
    budget: &mut Budget,
) -> Option<[Value; 4]> {
    Some(
        consumers
            .selection_changes(p, &binding(rows), &selected(rows), budget)?
            .changes,
    )
}

fn selected(rows: &Value) -> Selection<'_> {
    let before = Before {
        header: &rows["header"],
        root: &rows["root"],
        assignment: &rows["assignment"],
        scope: &rows["scope"],
        parent: &rows["parent"],
        child: &rows["child"],
        assessment: &rows["assessment"],
        run: &rows["run"],
    };
    let after = &rows["after"];
    Selection {
        before,
        input: &after["research_control_inputs"],
        run: &after["research_run_controls"],
        collection: &after["research_collections"],
        expectation: &after["research_expectations"],
    }
}

#[test]
fn matches_the_four_independent_membership_changes_in_table_order() {
    let (p, consumers, rows) = selection();
    let changes = check(&p, &consumers, &rows, &mut Budget::new()).unwrap();
    // Independent format-7 digests over the membership fixture's original
    // and final values. Only outer lastCommit is excluded from the digest.
    let expected = [
        (
            "research_collections",
            json!("9ec3c9dee5848992b71561ed34f725d7f0ed6783bde07a489957a76aac9167bb"),
            "b811dd3a7fde29fa52e5935e43892acc5a49cfac33347d70510a0efca9523cb6",
        ),
        (
            "research_control_inputs",
            Value::Null,
            "fa0f4d3884f83865617ff7140febdc0929b5cef1211a7ac69d6d36e618aab1dc",
        ),
        (
            "research_expectations",
            json!("635bbe1ba5cbe44518b3f3e2834367e40cc31acec23d5ebcd48976c0df2f2a26"),
            "b3e2d39615aebc0b3049a4ecc70a43af0366098fc270681f5edf0d4a4f10c3fa",
        ),
        (
            "research_run_controls",
            json!("0785a97f8732c72b5f6eeb2ff76d6b94243ec8dfa981895a9b5500416f947349"),
            "8dbb37170b5459a8ce7f29fb742d4cc4f831842b0f22cfdcc113c6cb29ae8f89",
        ),
    ];
    for (change, (table, before, after)) in changes.into_iter().zip(expected) {
        assert_eq!(
            change,
            json!({"table":table,"key":rows["after"][table]["key"],
            "beforeDigest":before,"afterDigest":after})
        );
    }
}

#[test]
fn one_substitution_denies_the_entire_selection() {
    let (p, consumers, original) = selection();
    for (path, value) in [
        ("/assignment/attachmentId", json!("unrelated")),
        (
            "/after/research_control_inputs/value/producer/sessionId",
            json!("other"),
        ),
        (
            "/after/research_run_controls/value/body/runVersion",
            json!(10),
        ),
        (
            "/after/research_collections/table",
            json!("research_expectations"),
        ),
        ("/after/research_collections/key/runId", json!("other")),
        (
            "/after/research_collections/value/body/active",
            json!(false),
        ),
        (
            "/after/research_collections/value/body/collectionVersion",
            json!(4),
        ),
        (
            "/after/research_collections/value/body/task/taskId",
            json!("other"),
        ),
        (
            "/after/research_collections/value/lastCommit/commitSequence",
            json!("8"),
        ),
        ("/after/research_expectations/key/taskId", json!("other")),
        (
            "/after/research_expectations/value/body/collecting",
            json!(false),
        ),
        (
            "/after/research_expectations/value/body/expectationVersion",
            json!(2),
        ),
        (
            "/after/research_expectations/value/body/reservation",
            Value::Null,
        ),
        (
            "/after/research_expectations/value/body/selectedReport",
            Value::Null,
        ),
        (
            "/after/research_expectations/value/body/selectedReport/sizeBytes",
            json!(1),
        ),
        (
            "/after/research_expectations/value/body/selectedReport/contentDigest",
            json!("a".repeat(64)),
        ),
        (
            "/after/research_expectations/value/body/selectedReport/reportIdentity/reportId",
            json!("other"),
        ),
        (
            "/after/research_expectations/value/lastCommit/changeDigest",
            json!("c".repeat(64)),
        ),
    ] {
        let mut rows = original.clone();
        *rows.pointer_mut(path).unwrap() = value;
        assert!(
            check(&p, &consumers, &rows, &mut Budget::new()).is_none(),
            "{path}"
        );
    }
    for table in original["after"].as_object().unwrap().keys() {
        let mut rows = original.clone();
        rows["after"][table]["value"]["grant"] = json!(true);
        assert!(
            check(&p, &consumers, &rows, &mut Budget::new()).is_none(),
            "{table}"
        );
        rows["after"].as_object_mut().unwrap().remove(table);
        assert!(
            check(&p, &consumers, &rows, &mut Budget::new()).is_none(),
            "{table}"
        );
    }
}

#[test]
fn each_version_uses_its_own_original_and_exhaustion_refuses_both() {
    let (mut p, mut c, mut rows) = selection_at(i32::MAX as u64);
    for (old_collection, old_expectation) in [
        (4u64, 2u64),
        (2_147_483_646, 2_147_483_646),
        (2_147_483_647, 2),
        (2, 2_147_483_647),
        (2_147_483_647, 2_147_483_647),
    ] {
        // Exercise each counter independently, including the last advance.
        rows["run"]["value"]["body"]["runVersion"] = json!(i32::MAX - 1);
        rows["after"]["research_run_controls"]["value"]["body"]["runVersion"] = json!(i32::MAX);
        c.collections[0].entries[0]["value"]["body"]["collectionVersion"] = json!(old_collection);
        c.expectations[0].entries[0]["value"]["body"]["expectationVersion"] =
            json!(old_expectation);
        rows["after"]["research_collections"]["value"]["body"]["collectionVersion"] =
            json!(old_collection + 1);
        rows["after"]["research_expectations"]["value"]["body"]["expectationVersion"] =
            json!(old_expectation + 1);
        coverage::capture(&mut p, &mut c, &mut rows, vec![]);
        assert_eq!(
            check(&p, &c, &rows, &mut Budget::new()).is_some(),
            old_collection < i32::MAX as u64 && old_expectation < i32::MAX as u64
        );
    }
}

#[test]
fn selection_needs_the_original_pair_at_the_input_header_with_the_remaining_budget() {
    let (p, mut c, rows) = selection();
    let mut exact = Budget::new();
    // Five local ranges (15) plus 12 retained rows and their index,
    // each with a page and terminal probe (28).
    for _ in 0..4096 - 43 {
        exact.observe().unwrap();
    }
    assert!(check(&p, &c, &rows, &mut exact).is_some());
    assert!(exact.observe().is_none());
    let mut short = Budget::new();
    for _ in 0..4096 - 42 {
        short.observe().unwrap();
    }
    assert!(check(&p, &c, &rows, &mut short).is_none());
    let mut wrong_header = rows.clone();
    wrong_header["header"]["changeDigest"] = json!("d".repeat(64));
    wrong_header["run"]["value"]["lastCommit"] = wrong_header["header"].clone();
    assert!(check(&p, &c, &wrong_header, &mut Budget::new()).is_none());
    c.by_stream[0].entries[0].0["reservationId"] = json!("other");
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn rejects_incompatible_original_commits_even_when_all_final_rows_match() {
    let (mut p, mut c, mut rows) = selection();
    let original = rows["run"]["value"]["lastCommit"].clone();
    rows["run"]["value"]["lastCommit"] = p.reservation_commit.clone();
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
    rows["run"]["value"]["lastCommit"] = original;
    c.collections[0].entries[0]["value"]["lastCommit"]["changeDigest"] = json!("d".repeat(64));
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
    c.collections[0].entries[0]["value"]["lastCommit"] = p.reservation_commit.clone();
    p.approved.plan["parentPlanBinding"]["runDefinitionDigest"] = json!("d".repeat(64));
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn independently_valid_ranges_cannot_disagree_on_one_commit() {
    let (p, mut c, mut rows) = selection();
    let mut conflict = p.commit.clone();
    conflict["changeDigest"] = json!("0".repeat(64));
    for pages in [&mut c.collections, &mut c.expectations] {
        pages[0].entries[0]["value"]["lastCommit"] = conflict.clone();
    }
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());

    let (p, c, _) = selection();
    rows["assessment"]["value"]["lastCommit"] = p.reservation_commit.clone();
    rows["assessment"]["value"]["lastCommit"]["changeDigest"] = json!("1".repeat(64));
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn matching_run_versions_still_need_room_for_preparation_and_both_spawn_steps() {
    for (header, version, valid) in [
        (9, 7, false),
        (9, 8, false),
        (9, 9, false),
        (9, 10, true),
        (9, 11, false),
        (10, 10, true),
        (10, 11, true),
    ] {
        let (p, c, mut rows) = selection_at(header);
        rows["run"]["value"]["body"]["runVersion"] = json!(version);
        rows["after"]["research_run_controls"]["value"]["body"]["runVersion"] = json!(version + 1);
        assert_eq!(
            check(&p, &c, &rows, &mut Budget::new()).is_some(),
            valid,
            "header {header}, version {version}"
        );
    }
}

#[path = "report_coverage_tests.rs"]
mod coverage;
