use super::super::super::super::super::{
    retained::Row,
    retained_tests,
    tests::{refresh_links, reseal, reseal_approval},
};
use super::*;

pub(super) struct Earlier {
    pub input: Value,
    pub proposed: Vec<Value>,
    pub retired: Vec<Value>,
}

// Rebind copies of the *same* identifier or digest in the synthetic views.
fn substitute(value: &mut Value, old: &Value, new: &Value) {
    match value {
        Value::Object(o) => o.values_mut().for_each(|v| substitute(v, old, new)),
        Value::Array(a) => a.iter_mut().for_each(|v| substitute(v, old, new)),
        v if v == old => *v = new.clone(),
        _ => {}
    }
}

#[test]
fn a_different_runs_approval_is_not_a_local_retirement() {
    let p = with_history(true, |seq, m| {
        if seq == 11 {
            let extra = json!({"table":"research_plan_approvals",
                "key":{"plan":{"workspaceId":"workspace-1","runId":"other","planId":"earlier-plan",
                    "planRevision":1,"planDefinitionDigest":"e".repeat(64)},"approvalId":"other"},
                "beforeDigest":null,"afterDigest":"b".repeat(64)});
            m["changes"].as_array_mut().unwrap().insert(0, extra);
        }
    });
    assert!(p.verify().is_some());
}

fn earlier(prefix: &Value) -> Value {
    let mut old = json!({"scope":prefix["chain"]["startup"]["scope"],
        "plan":prefix["chain"]["plan"],"input":prefix["inputs"][0],"view":prefix["views"][1]});
    let id = old["scope"]["task"]["planId"].clone();
    substitute(&mut old, &id, &json!("earlier-plan"));
    for (path, field, label) in [
        ("/scope", "scopeDigest", "orkworks.research-task-scope.v1"),
        (
            "/input/value/body",
            "inputDigest",
            "orkworks.preparation-input.v1",
        ),
        (
            "/plan",
            "planDefinitionDigest",
            "orkworks.research-source-plan.v1",
        ),
    ] {
        let body = old.pointer_mut(path).unwrap();
        let original = body[field].clone();
        reseal(body, field, label);
        let digest = body[field].clone();
        substitute(&mut old, &original, &digest);
    }
    old
}

fn shift(input: &mut Value, revision: u64) -> Value {
    for key in ["inputRevision", "preparationRevision"] {
        input["key"][key] = json!(revision);
        input["value"]["body"][key] = json!(revision);
    }
    let body = &mut input["value"]["body"];
    body["decision"]["inputRevision"] = json!(3);
    reseal(body, "inputDigest", "orkworks.preparation-input.v1");
    let digest = body["inputDigest"].clone();
    let mut pointer = input["key"].clone();
    pointer["inputDigest"] = digest;
    pointer
}

// Keep the original task as the approved child. Insert a different unreserved
// task ahead of it. Inputs 2, 3 and 4 now mean proposal, replacement and report.
pub(super) fn prepare(
    prefix: &mut Value,
    p: &mut ResearchPreparation,
    c: &mut Consumers,
    rows: &mut Value,
) -> Earlier {
    let old = earlier(prefix);
    let proposed = proposal(&old["plan"], &old["input"], &old["view"]);
    let prior = &proposed[4]["key"];
    let old_rows = old["view"]["rows"].as_array().unwrap().clone();
    let find = |table: &str| {
        old_rows
            .iter()
            .find(|v| v["table"] == table)
            .unwrap()
            .clone()
    };
    let mut plan = find("research_plan_controls");
    plan["value"]["body"]["status"] = json!("superseded");
    plan["value"]["body"]["planVersion"] = json!(2);
    let mut retired = find("research_expectations");
    retired["value"]["body"]["expectationVersion"] = json!(2);
    retired["value"]["body"]["collecting"] = json!(false);
    let change = |i: usize, row: &Value| {
        let mut c = insert(row);
        c["beforeDigest"] = proposed[i]["afterDigest"].clone();
        c
    };
    let retirement = vec![change(2, &retired), change(4, &plan)];

    let active = shift(&mut rows["assessment"], 3);
    let selected = shift(&mut rows["after"]["research_control_inputs"], 4);
    let binding = &mut p.approved.plan["parentPlanBinding"];
    binding["preparationRevision"] = json!(3);
    binding["inputDigest"] = active["inputDigest"].clone();
    reseal_approval(p);
    refresh_links(p);
    let plans = json!([prior, p.source["plan"]]);
    let run = &mut p.authorization["body"]["intent"]["controls"]["run"]["value"]["body"];
    run["planReferences"] = plans.clone();
    run["currentInput"] = active.clone();
    run["runVersion"] = json!(8);
    rows["assignment"] = p.source.clone();
    for (path, version, pointer) in [
        ("/run", 11, active),
        ("/after/research_run_controls", 12, selected),
    ] {
        let value = &mut rows.pointer_mut(path).unwrap()["value"]["body"];
        value["planReferences"] = plans.clone();
        value["currentPlan"] = p.source["plan"].clone();
        value["runVersion"] = json!(version);
        value["currentInput"] = pointer;
    }
    let view = &mut prefix["views"][1]["rows"];
    for row in view.as_array_mut().unwrap() {
        if row["table"] == "research_plan_controls" {
            row["key"] = p.source["plan"].clone();
            row["value"]["body"]["plan"] = p.source["plan"].clone();
        } else if row["table"] == "research_collections" {
            row["value"]["body"]["collectionVersion"] = json!(2);
        }
    }
    c.collections[0].entries[0]["value"]["body"]["collectionVersion"] = json!(3);
    rows["after"]["research_collections"]["value"]["body"]["collectionVersion"] = json!(4);
    c.expectations[0].entries[0]["value"]["body"]["reservation"] = p.source["reservation"].clone();
    rows["after"]["research_expectations"]["value"]["body"]["reservation"] =
        p.source["reservation"].clone();
    c.by_collection[0].entries.insert(0, retired["key"].clone());
    c.by_collection[1].offset = 2;
    c.expectations[0].entries.push(retired.clone());
    c.expectations[1].offset = 2;
    let run = &retired["value"]["body"]["collection"];
    let object = |kind: &str, identity: &Value, body: &Value, digest: &Value| Row {
        table: "research_objects",
        key: json!({"kind":kind,"identity":identity}),
        run: run.clone(),
        committed: json!({"body":body,"digest":digest}),
    };
    let control = |table, row: &Value| Row {
        table,
        key: row["key"].clone(),
        run: run.clone(),
        committed: json!({"schemaVersion":1,"body":row["value"]["body"]}),
    };
    let extra = vec![
        object(
            "research-source-plan",
            prior,
            &old["plan"],
            &prior["planDefinitionDigest"],
        ),
        object(
            "research-source-scope",
            &retired["value"]["body"]["scope"],
            &old["scope"],
            &old["scope"]["scopeDigest"],
        ),
        control("research_plan_controls", &plan),
        control("research_task_controls", &find("research_task_controls")),
        control("research_expectations", &retired),
    ];
    coverage::capture(p, c, rows, extra);
    c.expectations[0].entries[1]["value"]["lastCommit"] = p.approved.plan_commit.clone();
    Earlier {
        input: old["input"].clone(),
        proposed,
        retired: retirement,
    }
}

#[test]
fn replacement_preserves_both_original_proposals() {
    let p = with_history(true, |_, _| {});
    let expected = check(&p.p, &p.consumers, &p.rows, &mut Budget::new()).unwrap();
    assert_eq!(p.verify(), Some(expected));
}

#[test]
fn the_new_proposal_must_retire_the_old_plan_and_expectation_together() {
    for table in ["research_expectations", "research_plan_controls"] {
        for remove in [true, false] {
            let p = with_history(true, |seq, m| {
                if seq == 4 {
                    let changes = m["changes"].as_array_mut().unwrap();
                    let i = changes
                        .iter()
                        .position(|row| {
                            row["table"] == table && row["key"]["planId"] == "earlier-plan"
                        })
                        .unwrap();
                    if remove {
                        changes.remove(i);
                    } else {
                        changes[i]["beforeDigest"] = json!("f".repeat(64));
                    }
                }
            });
            assert!(p.verify().is_none(), "{table} remove={remove}");
        }
    }
}

#[test]
fn an_earlier_input_needs_the_original_scope() {
    for key_only in [true, false] {
        let mut p = with_history(true, |_, _| {});
        let h = &mut p.p.inventory.as_mut().unwrap().retained;
        let scope = h.rows[0]
            .entries
            .iter_mut()
            .find(|r| r.key["kind"] == "research-source-scope")
            .unwrap();
        let before = retained_tests::entry(scope);
        let entry = h.index[0]
            .entries
            .iter_mut()
            .find(|e| e.key == before.key)
            .unwrap();
        if key_only {
            scope.key["identity"]["scopeDigest"] = json!("d".repeat(64));
        } else {
            scope.committed["body"]["repositoryBindingDigest"] = json!("d".repeat(64));
        }
        *entry = retained_tests::entry(scope);
        assert!(check(&p.p, &p.consumers, &p.rows, &mut Budget::new()).is_some());
        assert!(p.verify().is_none());
    }
}

#[test]
fn retired_task_cannot_have_a_recorded_approval_or_reservation() {
    for table in [
        "research_plan_approvals",
        "research_reservations",
        "research_allocations",
        "research_launch_controls",
    ] {
        let mut p = with_history(true, |_, _| {});
        let h = &mut p.p.inventory.as_mut().unwrap().retained;
        let active = h.rows[0].entries.iter().find(|r| r.table == table).unwrap();
        let mut conflict = Row {
            table,
            run: active.run.clone(),
            key: active.key.clone(),
            committed: active.committed.clone(),
        };
        let current = &p.p.source["plan"];
        let old = &p.rows["run"]["value"]["body"]["planReferences"][0];
        for value in [&mut conflict.key, &mut conflict.committed] {
            substitute(value, &current["planId"], &old["planId"]);
            substitute(
                value,
                &current["planDefinitionDigest"],
                &old["planDefinitionDigest"],
            );
        }
        let usage = p.p.retained_usage.as_mut().unwrap();
        let pool = if table == "research_launch_controls" {
            &mut usage.control
        } else {
            &mut usage.source
        };
        let size = retained_tests::size(&conflict);
        pool.workspace += size;
        pool.run += size;
        h.index[0].entries.push(retained_tests::entry(&conflict));
        h.rows[0].entries.push(conflict);
        h.index[1].offset += 1;
        h.rows[1].offset += 1;
        assert!(p
            .p
            .check_retained(p.p.inventory.as_ref().unwrap(), &mut Budget::new())
            .is_some());
        assert!(p.verify().is_none(), "{table}");
    }
}

#[test]
fn a_direct_proof_cannot_reopen_a_retired_task() {
    let base = with_history(true, |_, _| {});
    let plan = &base.rows["run"]["value"]["body"]["planReferences"][0];
    let task = &base.consumers.expectations[0].entries[1]["key"];
    for (table, key) in [
        (
            "research_plan_approvals",
            json!({"plan":plan, "approvalId":"other"}),
        ),
        ("research_reservations", task.clone()),
        ("research_task_controls", task.clone()),
        ("research_plan_controls", plan.clone()),
        ("research_expectations", task.clone()),
        (
            "research_objects",
            json!({"kind":"research-source-plan","identity":plan}),
        ),
    ] {
        let p = with_history(true, |seq, m| {
            if seq == 11 {
                let changes = m["changes"].as_array_mut().unwrap();
                changes.push(json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":"b".repeat(64)}));
                changes.sort_by_cached_key(|v| v["table"].as_str().unwrap().to_owned());
            }
        });
        assert!(p.verify().is_none(), "{table}");
    }
}
