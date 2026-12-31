use super::*;
use citations::{append, cited};

// The historical report and its citing assignment belong to different runs.
// Supply their original seeds independently of the dependency projections.
pub(super) fn add_seed(e: &mut Example, run: &Value, parent: &str, bootstrap: &Value) {
    let input = json!({"schemaVersion":1,"workspaceId":run["workspaceId"],"runId":run["runId"],
        "preparationRevision":1,"inputRevision":1,"goalDigest":"b".repeat(64),
        "bootstrapConfigurationDigest":bootstrap,"decision":null,"records":[]});
    let state = json!({"schemaVersion":1,"workspaceId":run["workspaceId"],"runId":run["runId"],
        "parentSessionId":parent,"runDefinitionDigest":"c".repeat(64),
        "bootstrapConfigurationDigest":bootstrap,"runVersion":1,"state":"assessing",
        "preparationRevision":1,"inputRevision":1,
        "inputDigest":domain("orkworks.preparation-input.v1",&input).unwrap(),
        "planReferences":[],"currentPlan":null,"parentRuntime":null,"blockers":[],
        "stageContinueRequired":false,"pendingClarification":null,"pauseReason":null,"resumeTarget":null});
    let mut row = prior("run_states", run.clone());
    row.run = run.clone();
    row.committed = json!({"schemaVersion":1,"initialInput":input,"state":state});
    append(&mut e.retained.index, retained_tests::entry(&row));
    append(&mut e.retained.rows, row);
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
