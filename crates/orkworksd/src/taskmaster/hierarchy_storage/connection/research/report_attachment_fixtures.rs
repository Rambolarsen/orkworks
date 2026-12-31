//! Complete the original preparation only after the earlier retained
//! inventory includes the run, parent generation and any peer charges.
use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::proof_tests;

pub(super) const TABLES: [&str; 5] = [
    "ordinary_child_lineage",
    "research_attachments",
    "research_preparation_authorizations",
    "research_objects",
    "child_preparation_authorizations",
];

pub(super) fn record(
    p: &mut ResearchPreparation,
    admissions: &mut admitted::History,
    retained: &mut Retained,
    mutate: impl FnOnce(u64, &mut Value),
) -> Pool {
    let run = json!({"workspaceId":p.workspace_id,"runId":p.frozen["runId"]});
    p.summary_usage = admissions.summary_at_attachment(p.allocation_commit.clone());
    let controls = &mut p.authorization["body"]["intent"]["controls"];
    for name in ["run", "task", "launch"] {
        controls[name]["value"]["lastCommit"] = p.allocation_commit.clone();
    }
    controls["plan"]["value"]["lastCommit"] = p.approved.approval["lastCommit"].clone();
    p.authorization["digest"] = json!(domain(
        "orkworks.research-preparation-authorization.v1",
        &p.authorization["body"]
    )
    .unwrap());
    proof_tests::attach_proof(p);
    let mut manifest = serde_json::from_slice(&p.manifest).unwrap();
    mutate(ATTACH, &mut manifest);
    proof_tests::relink(p, &manifest);

    let mut total = 0;
    for row in &p.inventory.as_ref().unwrap().retained.rows[0].entries {
        if matches!(
            row.table,
            "research_objects"
                | "research_plan_approvals"
                | "research_reservations"
                | "research_allocations"
        ) {
            total += retained_tests::size(row);
            add_retained(
                retained,
                Row {
                    table: row.table,
                    key: row.key.clone(),
                    run: row.run.clone(),
                    committed: row.committed.clone(),
                },
            );
        }
    }
    let mut lineage = p.lineage.clone();
    lineage["linkage"]
        .as_object_mut()
        .unwrap()
        .remove("preparationCommit");
    let mut authorization = p.authorization.clone();
    authorization.as_object_mut().unwrap().remove("lastCommit");
    let reference = &p.authorization["body"]["intent"]["producerSource"];
    for (table, key, committed) in [
        ("ordinary_child_lineage", &p.frozen, lineage),
        (
            "research_attachments",
            &p.frozen["childSessionId"],
            json!({"schemaVersion":1,"body":p.attachment}),
        ),
        (
            "research_objects",
            &reference["key"],
            json!({"body":p.source,"digest":reference["digest"]}),
        ),
        (
            "research_preparation_authorizations",
            &p.frozen,
            authorization,
        ),
    ] {
        let row = Row {
            table,
            key: key.clone(),
            run: run.clone(),
            committed,
        };
        total += retained_tests::size(&row);
        add_retained(retained, row);
    }
    for owner in [
        json!({"kind":"run","workspaceId":p.workspace_id,"runId":run["runId"]}),
        json!({"kind":"workspace","workspaceId":p.workspace_id}),
    ] {
        let key = json!({"owner":owner,"resource":"child-source-retained-bytes"});
        admissions.stored.insert(
            ("quota_usage", key),
            (ATTACH, json!({"used":total.to_string(),"reserved":"0"})),
        );
    }
    Pool {
        run: total,
        workspace: total,
    }
}
