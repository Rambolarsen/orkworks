use super::super::super::{
    accounting::{Pool, RetainedUsage},
    discovery::Budget,
};
use super::super::registry::RegistryProof;
use super::*;

struct Packet {
    rows: Value,
    object_key: Value,
    object: Value,
    before: RetainedUsage,
    after: RetainedUsage,
    manifest: Value,
}

fn commitment(table: &str, key: &Value, body: &Value) -> String {
    domain(
        "orkworks.hierarchy-storage-row.v7",
        &json!({"table":table,"key":key,"body":body}),
    )
    .unwrap()
}

fn packet(alter: impl FnOnce(&mut Value)) -> Packet {
    with_usage(30, 50, alter)
}

fn with_usage(run: u64, workspace: u64, alter: impl FnOnce(&mut Value)) -> Packet {
    let mut rows = sample();
    let report = &rows["request"]["report"];
    let stream = &rows["request"]["stream"];
    let mut identity = stream.clone();
    for field in [
        "sidecarGeneration",
        "launchGeneration",
        "reportId",
        "reportVersion",
    ] {
        identity[field] = report[field].clone();
    }
    let object_key = json!({"kind":"research-report","identity":identity});
    let mut object = json!({"body":report,"digest":report["contentDigest"]});
    let mut changes = vec![];
    let mut charge = 0;
    for (table, key, mut body) in [
        ("objects", &object_key, object.clone()),
        ("report_heads", stream, rows["headRow"]["value"].clone()),
        (
            "report_receipts",
            &rows["receiptRow"]["key"],
            rows["receiptRow"]["value"].clone(),
        ),
    ] {
        body.as_object_mut().unwrap().remove("lastCommit");
        charge += (canonical(key).unwrap().len() + canonical(&body).unwrap().len()) as u64;
        changes.push(json!({"table":table,"key":key,"beforeDigest":null,"afterDigest":commitment(table,key,&body)}));
    }
    for (owner, used) in [
        (
            json!({"kind":"run","workspaceId":stream["workspaceId"],"runId":stream["runId"]}),
            run,
        ),
        (
            json!({"kind":"workspace","workspaceId":stream["workspaceId"]}),
            workspace,
        ),
    ] {
        let key = json!({"resource":"report-retained-bytes","owner":owner});
        let digest = |n: u64| {
            commitment(
                "quota_usage",
                &key,
                &json!({"used":n.to_string(),"reserved":"0"}),
            )
        };
        changes.push(json!({"table":"quota_usage","key":key,"beforeDigest":digest(used),"afterDigest":digest(used+charge)}));
    }
    changes.sort_by_key(|c| (c["table"].to_string(), canonical(&c["key"]).unwrap()));
    let h = rows["headRow"]["value"]["lastCommit"].clone();
    let mut manifest = json!({"schemaVersion":7,"workspaceId":stream["workspaceId"],"storageEpoch":h["storageEpoch"],
        "commitSequence":"2","predecessor":h,"commandKind":"test-only","claim":null,"changes":changes});
    alter(&mut manifest);
    let c = json!({"storageEpoch":h["storageEpoch"],"commitSequence":"2",
        "changeDigest":domain("orkworks.hierarchy-storage-change.v7",&manifest).unwrap()});
    object["lastCommit"] = c.clone();
    for row in ["headRow", "receiptRow"] {
        rows[row]["value"]["lastCommit"] = c.clone();
    }
    let balances = |link, delta: u64| RetainedUsage {
        predecessor: link,
        source: Pool::default(),
        control: Pool::default(),
        preparation: Pool::default(),
        report: Pool {
            run: run + delta,
            workspace: workspace + delta,
        },
    };
    Packet {
        rows,
        object_key,
        object,
        before: balances(h, 0),
        after: balances(c, charge),
        manifest,
    }
}

impl Packet {
    fn verify(&self) -> Option<Binding> {
        self.verify_with(&mut Budget::new())
    }

    fn verify_with(&self, budget: &mut Budget) -> Option<Binding> {
        let rows = &self.rows;
        let request = &rows["request"];
        let report = &request["report"];
        let profile = json!({"stream":request["stream"],"lineage":{"sidecarGeneration":report["sidecarGeneration"],
            "launchGeneration":report["launchGeneration"]},"questionIds":report["questionIds"],"captures":[]});
        let stored = StoredReport {
            descriptor: &canonical(report).unwrap(),
            head_key: &canonical(&rows["headRow"]["key"]).unwrap(),
            head: &canonical(&rows["headRow"]["value"]).unwrap(),
            receipt_key: &canonical(&rows["receiptRow"]["key"]).unwrap(),
            receipt: &canonical(&rows["receiptRow"]["value"]).unwrap(),
        };
        RegistryProof {
            object_key: &canonical(&self.object_key).unwrap(),
            object_value: &canonical(&self.object).unwrap(),
            manifest: &canonical(&self.manifest).unwrap(),
            before: &self.before,
            after: &self.after,
        }
        .verify(&stored, &profile, 7, budget)
    }
}

#[test]
fn resolves_three_inserts_and_two_existing_report_balances() {
    let p = packet(|_| {});
    assert_eq!(
        p.verify().unwrap().request,
        canonical(&p.rows["request"]).unwrap()
    );
}

#[test]
fn rejects_duplicate_unordered_or_additional_registry_effects() {
    for case in 0..4 {
        let p = packet(|m| {
            let changes = m["changes"].as_array_mut().unwrap();
            match case {
                0 => changes.insert(0, changes[0].clone()),
                1 => changes.swap(1, 2),
                2 => {
                    let mut extra = changes[4].clone();
                    extra["key"]["reportVersion"] = json!(2);
                    changes.push(extra);
                }
                _ => m["claim"] = json!({}),
            }
        });
        assert!(p.verify().is_none(), "case {case}");
    }
}

#[test]
fn registry_shares_the_read_budget_and_allows_other_owners() {
    let p = packet(|m| {
        let mut change = m["changes"][1].clone();
        change["key"]["resource"] = json!("child-control-retained-bytes");
        m["changes"].as_array_mut().unwrap().insert(1, change);
    });
    assert!(p.verify().is_some());
    let mut budget = Budget::new();
    budget.charge(16 * 1024 * 1024 - 1).unwrap();
    assert!(p.verify_with(&mut budget).is_none());
}

#[test]
fn shared_run_and_workspace_limits_include_every_stored_occurrence() {
    let bytes = packet(|_| {}).after.report.run - 30;
    let mib = 1024 * 1024;
    let mut p = with_usage(32 * mib - bytes - 1, 256 * mib - bytes, |_| {});
    p.after.control = Pool {
        run: 1,
        workspace: 1,
    };
    assert!(p.verify().is_some());
    p.after.control = Pool {
        run: 2,
        workspace: 2,
    };
    assert!(p.verify().is_none());
    assert!(with_usage(30, 256 * mib - bytes + 1, |_| {})
        .verify()
        .is_none());
    assert!(with_usage(51, 50, |_| {}).verify().is_none());
}

#[test]
fn original_object_and_balances_must_match_the_proof() {
    for case in 0..6 {
        let mut p = packet(|_| {});
        match case {
            0 => p.object_key["identity"]["reportVersion"] = json!(2),
            1 => p.object["body"]["reportId"] = json!("another"),
            2 => p.object["lastCommit"] = p.before.predecessor.clone(),
            3 => p.before.report.run += 1,
            4 => p.after.report.workspace += 1,
            _ => p.before.predecessor["changeDigest"] = json!("c".repeat(64)),
        }
        assert!(p.verify().is_none(), "case {case}");
    }
}

#[test]
fn resealed_publication_requires_every_original_effect() {
    for i in 0..5 {
        assert!(packet(|m| {
            m["changes"].as_array_mut().unwrap().remove(i);
        })
        .verify()
        .is_none());
        assert!(
            packet(|m| m["changes"][i]["afterDigest"] = json!("a".repeat(64)))
                .verify()
                .is_none()
        );
        assert!(
            packet(|m| m["changes"][i]["beforeDigest"] = json!("b".repeat(64)))
                .verify()
                .is_none()
        );
    }
}
