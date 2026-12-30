use super::super::super::super::{domain, ledger_tests, retained::Row, retained_tests};
use super::*;

fn add_expectation(c: &mut Consumers) -> Value {
    let mut retired = c.expectations[0].entries[0].clone();
    retired["key"]["planId"] = json!("prior-plan");
    let task = retired["key"].clone();
    let body = &mut retired["value"]["body"];
    body["task"] = task.clone();
    body["configuration"]["task"] = task.clone();
    body["scope"]["task"] = task.clone();
    body["reservation"] = Value::Null;
    body["collecting"] = json!(false);
    // Full keys must distinguish two plans with the same short task ID.
    c.by_collection[0].entries.insert(0, task);
    c.by_collection[1].offset = 2;
    c.expectations[0].entries.push(retired.clone());
    c.expectations[1].offset = 2;
    retired
}

// Supply an independent, indexed preparation inventory. Recompute charges
// and digests after mutation, so an invalid index cannot explain a refusal.
// These are projections, not a complete history of either proposal.
fn history(edit: impl FnOnce(&mut Vec<Row>)) -> (ResearchPreparation, Consumers, Value) {
    let (mut p, mut c, mut rows) = selection();
    let retired = add_expectation(&mut c);
    let key = &retired["key"];
    let expectation = &retired["value"]["body"];
    let mut source = p.approved.plan.clone();
    source["task"]["scope"] = expectation["scope"].clone();
    source["parentPlanBinding"]["planId"] = key["planId"].clone();
    source["parentPlanBinding"]["inputDigest"] = json!("8".repeat(64));
    source
        .as_object_mut()
        .unwrap()
        .remove("planDefinitionDigest");
    let hash = domain("orkworks.research-source-plan.v1", &source).unwrap();
    source["planDefinitionDigest"] = json!(hash);
    let mut reference = p.source["plan"].clone();
    reference["planId"] = key["planId"].clone();
    reference["planDefinitionDigest"] = json!(hash);

    let plans = json!([reference, p.source["plan"]]);
    p.authorization["body"]["intent"]["controls"]["run"]["value"]["body"]["planReferences"] =
        plans.clone();
    p.authorization["digest"] = json!(domain(
        "orkworks.research-preparation-authorization.v1",
        &p.authorization["body"]
    )
    .unwrap());
    rows["run"]["value"]["body"]["planReferences"] = plans.clone();
    rows["after"]["research_run_controls"]["value"]["body"]["planReferences"] = plans;
    let plan = json!({"schemaVersion":1,"plan":reference,"planVersion":2,"status":"superseded",
        "latestApproval":null,"task":key,"replaces":null});
    let task = json!({"schemaVersion":1,"task":key,"taskVersion":1,"status":"pending",
        "reservation":null,"coordinationResult":null});
    let run = &expectation["collection"];
    let control = |table, key: &Value, body: &Value| Row {
        table,
        key: key.clone(),
        run: run.clone(),
        committed: json!({"schemaVersion":1,"body":body}),
    };
    let mut extra = vec![
        Row {
            table: "research_objects",
            key: json!({"kind":"research-source-plan","identity":reference}),
            run: run.clone(),
            committed: json!({"body":source,"digest":hash}),
        },
        control("research_plan_controls", &reference, &plan),
        control("research_task_controls", key, &task),
        control("research_expectations", key, expectation),
    ];
    edit(&mut extra);
    capture(&mut p, &mut c, &mut rows, extra);
    c.expectations[0].entries[1]["value"]["lastCommit"] = p.approved.plan_commit.clone();
    (p, c, rows)
}

pub(super) fn capture(
    p: &mut ResearchPreparation,
    c: &mut Consumers,
    rows: &mut Value,
    mut extra: Vec<Row>,
) {
    let current = &c.expectations[0].entries[0];
    let body = &current["value"]["body"];
    extra.push(Row {
        table: "research_expectations",
        key: current["key"].clone(),
        run: body["collection"].clone(),
        committed: json!({"schemaVersion":1, "body":body}),
    });
    retained_tests::capture(p);
    let usage = p.retained_usage.as_mut().unwrap();
    let h = &mut p.inventory.as_mut().unwrap().retained;
    for row in extra {
        let pool = if row.table == "research_objects" {
            &mut usage.source
        } else {
            &mut usage.control
        };
        let n = retained_tests::size(&row);
        pool.workspace += n;
        pool.run += n;
        h.index[0].entries.push(retained_tests::entry(&row));
        h.rows[0].entries.insert(0, row);
        h.index[1].offset += 1;
        h.rows[1].offset += 1;
    }
    ledger_tests::bind_balances(p);
    rows["assessment"]["value"]["lastCommit"] = p.approved.plan_commit.clone();
    for pages in [&mut c.collections, &mut c.expectations] {
        pages[0].entries[0]["value"]["lastCommit"] = p.reservation_commit.clone();
    }
    assert!(p
        .check_retained(p.inventory.as_ref().unwrap(), &mut Budget::new())
        .is_some());
}

#[test]
fn two_matching_lookups_cannot_hide_an_earlier_task() {
    let (p, mut c, rows) = history(|_| {});
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_some());
    c.expectations[0].entries.pop();
    c.expectations[1].offset = 1;
    c.by_collection[0].entries.remove(0);
    c.by_collection[1].offset = 1;
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn the_two_lookups_cannot_invent_a_retired_task_either() {
    let (p, mut c, rows) = selection();
    add_expectation(&mut c);
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn missing_owners_cannot_be_hidden_by_rebuilding_the_index() {
    for i in 0..4 {
        let (p, c, rows) = history(|extra| {
            extra.remove(i);
        });
        assert!(
            check(&p, &c, &rows, &mut Budget::new()).is_none(),
            "missing owner {i}"
        );
    }
}

#[test]
fn a_retained_task_needs_its_own_source_and_disposition() {
    for (i, path, value) in [
        (0, "/body/task/initialPrompt", json!("different")),
        (0, "/digest", json!("a".repeat(64))),
        (1, "/body/status", json!("proposed")),
        (1, "/body/status", json!("cancelled")),
        (1, "/body/task/taskId", json!("other")),
        (1, "/body/planVersion", json!(1)),
        (2, "/body/taskVersion", json!(3)),
        (2, "/body/reservation", json!({})),
        (3, "/body/configuration/configurationId", json!("other")),
    ] {
        let (p, c, rows) = history(|extra| *extra[i].committed.pointer_mut(path).unwrap() = value);
        assert!(
            check(&p, &c, &rows, &mut Budget::new()).is_none(),
            "{i} {path}"
        );
    }
}

#[test]
fn the_original_order_and_pending_disposition_are_binding() {
    for field in ["planReferences", "pendingPlan"] {
        let (p, c, mut rows) = history(|_| {});
        let plans = &rows["run"]["value"]["body"]["planReferences"];
        let value = if field == "planReferences" {
            json!([plans[1], plans[0]])
        } else {
            plans[0].clone()
        };
        rows["run"]["value"]["body"][field] = value.clone();
        rows["after"]["research_run_controls"]["value"]["body"][field] = value;
        assert!(
            check(&p, &c, &rows, &mut Budget::new()).is_none(),
            "{field}"
        );
    }
}

#[test]
fn an_already_retired_expectation_cannot_acquire_a_new_origin() {
    let (p, mut c, rows) = history(|_| {});
    // The last superseded task had to retire with the current proposal.
    c.expectations[0].entries[1]["value"]["lastCommit"]["commitSequence"] = json!("1");
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
    c.expectations[0].entries[1]["value"]["lastCommit"] = p.approved.plan_commit.clone();
    c.expectations[0].entries[1]["value"]["lastCommit"]["changeDigest"] = json!("d".repeat(64));
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
    c.expectations[0].entries[1]["value"]["lastCommit"] = p.commit.clone();
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn missing_current_expectation_at_preparation_is_not_repaired_by_the_report() {
    let (mut p, c, rows) = selection();
    retained_tests::capture(&mut p);
    assert!(p
        .check_retained(p.inventory.as_ref().unwrap(), &mut Budget::new())
        .is_some());
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}

#[test]
fn coverage_checks_the_preparation_view_and_remaining_budget() {
    let (mut p, c, rows) = history(|_| {});
    let mut short = Budget::new();
    short.charge(16 * 1024 * 1024 - 8192).unwrap();
    let mut local = short;
    assert!(c
        .local_pair(&p, &c.collections[0].view, &mut local)
        .is_some());
    assert!(check(&p, &c, &rows, &mut short).is_none());
    let index = &mut p.inventory.as_mut().unwrap().retained.index;
    index.last_mut().unwrap().view.predecessor = rows["header"].clone();
    assert!(check(&p, &c, &rows, &mut Budget::new()).is_none());
}
