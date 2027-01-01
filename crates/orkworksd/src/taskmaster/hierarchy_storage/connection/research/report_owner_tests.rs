//! Historical producers and subjects have independent original admissions.
use super::*;
use citations::cited;

pub(in super::super) const PEER: &str =
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-2";

pub(in super::super) fn seed(root: &Value) -> Row {
    let run = json!({"workspaceId":root["workspaceId"],"runId":root["runId"]});
    let input = json!({"schemaVersion":1,"workspaceId":run["workspaceId"],"runId":run["runId"],
        "preparationRevision":1,"inputRevision":1,"goalDigest":root["goalDigest"],
        "bootstrapConfigurationDigest":root["bootstrapConfigurationDigest"],"decision":null,"records":[]});
    let state = json!({"schemaVersion":1,"workspaceId":run["workspaceId"],"runId":run["runId"],
        "parentSessionId":root["parentSessionId"],"runDefinitionDigest":root["runDefinitionDigest"],
        "bootstrapConfigurationDigest":root["bootstrapConfigurationDigest"],"runVersion":1,"state":"assessing",
        "preparationRevision":1,"inputRevision":1,
        "inputDigest":domain("orkworks.preparation-input.v1",&input).unwrap(),
        "planReferences":[],"currentPlan":null,"parentRuntime":null,"blockers":[],
        "stageContinueRequired":false,"pendingClarification":null,"pauseReason":null,"resumeTarget":null});
    Row {
        table: "run_states",
        key: run.clone(),
        run,
        committed: json!({"schemaVersion":1,"initialInput":input,"state":state}),
    }
}

pub(in super::super) fn peer() -> Row {
    seed(&roots::source(PEER)["runDefinition"])
}

// Preparation has its own earlier retained index and byte count. Replace
// the accounting-only placeholder with a full initial run at that checkpoint.
pub(in super::super) fn prepare(p: &mut ResearchPreparation, seed: &Row) {
    let retained = &mut p.inventory.as_mut().unwrap().retained;
    let usage = p.retained_usage.as_mut().unwrap();
    let control = matches!(
        seed.table,
        "research_runtime_attachments"
            | "research_run_controls"
            | "research_lifecycle_state"
            | "research_control_inputs"
            | "research_collections"
    );
    let pool = if control {
        &mut usage.control
    } else {
        &mut usage.preparation
    };
    let entry = retained_tests::entry(seed);
    let size = retained_tests::size(seed);
    pool.workspace += size;
    let local = seed.run["runId"] == p.frozen["runId"];
    if local {
        pool.run += size;
    }
    if local && !control && seed.table != "preparation_artifacts" {
        let old = retained.rows[0]
            .entries
            .iter_mut()
            .find(|r| r.table == seed.table)
            .unwrap();
        let prior = retained_tests::size(old);
        pool.workspace -= prior;
        pool.run -= prior;
        old.committed = seed.committed.clone();
        *retained.index[0]
            .entries
            .iter_mut()
            .find(|r| r.table == seed.table)
            .unwrap() = entry;
    } else {
        append(
            &mut retained.rows,
            Row {
                table: seed.table,
                key: seed.key.clone(),
                run: seed.run.clone(),
                committed: seed.committed.clone(),
            },
        );
        append(&mut retained.index, entry);
    }
}

fn remove_last<T>(pages: &mut [Page<T>]) {
    pages[0].entries.pop().unwrap();
    pages[1].offset -= 1;
}

#[test]
fn child_uses_the_run_parent_but_its_own_configuration() {
    for same_parent in [true, false] {
        let e = cited(|body| {
            let root = &body["assignmentIdentity"];
            let parent = if same_parent {
                root["parentSessionId"].clone()
            } else {
                json!("other-parent")
            };
            body["assignmentIdentity"] = json!({"kind":"child","workspaceId":root["workspaceId"],
                "runId":root["runId"],"planId":"plan","planRevision":1,"taskId":"task",
                "taskVersion":1,"reservationId":"reservation","parentSessionId":parent,
                "childSessionId":"child","configurationId":"config","configurationDigest":"f".repeat(64)});
        });
        assert_eq!(e.read(&mut Budget::new()).is_some(), same_parent);
    }
}

#[test]
fn matching_ranges_cannot_omit_report_or_assignment_run() {
    for mut e in [historical(|_| {}), cited(|_| {})] {
        assert!(e.read(&mut Budget::new()).is_some());
        remove_last(&mut e.retained.rows);
        remove_last(&mut e.retained.index);
        assert!(e.read(&mut Budget::new()).is_none());
    }
}

#[test]
fn reindexed_seed_must_match_the_original_run_and_initial_input() {
    for case in 0..7 {
        let mut e = cited(|_| {});
        let row = e.retained.rows[0].entries.last_mut().unwrap();
        let value = &mut row.committed;
        match case {
            0 => value["state"]["runId"] = json!("other-run"),
            1 => value["initialInput"]["goalDigest"] = json!("d".repeat(64)),
            2 => value["state"]["parentSessionId"] = json!("other-parent"),
            3 => value["state"]["runVersion"] = json!(2),
            4 => value["initialInput"] = Value::Null,
            5 => value["initialInput"]["workspaceId"] = json!("foreign"),
            _ => {
                value["initialInput"]["bootstrapConfigurationDigest"] = json!("e".repeat(64));
                value["state"]["bootstrapConfigurationDigest"] = json!("e".repeat(64));
            }
        }
        if case >= 5 {
            value["state"]["inputDigest"] =
                json!(domain("orkworks.preparation-input.v1", &value["initialInput"]).unwrap());
        }
        *e.retained.index[0].entries.last_mut().unwrap() = retained_tests::entry(row);
        assert!(e.read(&mut Budget::new()).is_none(), "case {case}");
    }
}
