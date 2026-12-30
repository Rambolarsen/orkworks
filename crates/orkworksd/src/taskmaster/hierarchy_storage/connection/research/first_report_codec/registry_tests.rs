use super::super::super::{
    accounting::{Pool, RetainedUsage},
    discovery::{Budget, Page, View},
    retained::{Entry, Retained, Row},
};
use super::super::registry::RegistryProof;
use super::*;

struct Packet {
    retained: Retained,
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
    with_usage(0, 0, alter)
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
    let view = View {
        workspace: "workspace-1".into(),
        predecessor: h.clone(),
    };
    Packet {
        retained: Retained {
            index: pages(&view, vec![]),
            rows: pages(&view, vec![]),
        },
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
            retained: &self.retained,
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
    use super::super::registry::check_limits;
    // A full 256 MiB inventory cannot be captured within the discovery budget.
    // Exercise the arithmetic independently at the exact boundary.
    let bytes = packet(|_| {}).after.report.run;
    let mib = 1024 * 1024;
    let mut p = with_usage(32 * mib - bytes - 1, 256 * mib - bytes, |_| {});
    p.after.control = Pool {
        run: 1,
        workspace: 1,
    };
    assert!(check_limits(&p.after).is_some());
    p.after.control = Pool {
        run: 2,
        workspace: 2,
    };
    assert!(check_limits(&p.after).is_none());
    assert!(check_limits(&with_usage(30, 256 * mib - bytes + 1, |_| {}).after).is_none());
    assert!(check_limits(&with_usage(51, 50, |_| {}).before).is_none());
}

fn pages<T>(view: &View, entries: Vec<T>) -> Vec<Page<T>> {
    let count = entries.len();
    let mut pages = vec![];
    if count > 0 {
        pages.push(Page {
            view: view.clone(),
            offset: 0,
            entries,
        });
    }
    pages.push(Page {
        view: view.clone(),
        offset: count,
        entries: vec![],
    });
    pages
}

// Independently total the original projected rows. The source reader owns
// descriptor validation, so the previous reports here use synthetic bodies.
fn occupied() -> Packet {
    with_prior_keys(|_, _| {})
}

fn with_prior_keys(alter: impl Fn(&str, &mut Value)) -> Packet {
    let sample = sample();
    let mut rows = vec![];
    let mut index = vec![];
    let mut totals = [0u64; 2];
    for local in [true, false] {
        let mut stream = sample["request"]["stream"].clone();
        stream["childSessionId"] = json!("older-child");
        if !local {
            stream["runId"] = json!("other-run");
        }
        let run = json!({"workspaceId":stream["workspaceId"],"runId":stream["runId"]});
        let mut identity = stream.clone();
        for field in [
            "sidecarGeneration",
            "launchGeneration",
            "reportId",
            "reportVersion",
        ] {
            identity[field] = sample["request"]["report"][field].clone();
        }
        for (table, mut key) in [
            (
                "objects",
                json!({"kind":"research-report","identity":identity}),
            ),
            ("report_heads", stream.clone()),
            (
                "report_receipts",
                json!({"stream":stream,"reportVersion":1}),
            ),
        ] {
            if local {
                alter(table, &mut key);
            }
            let committed = json!({"schemaVersion":1,"value":table});
            let bytes = canonical(&key).unwrap();
            let size = (bytes.len() + canonical(&committed).unwrap().len()) as u64;
            totals[1] += size;
            if local {
                totals[0] += size;
            }
            index.push(Entry {
                table,
                key: bytes,
                run: run.clone(),
                digest: commitment(table, &key, &committed),
            });
            rows.push(Row {
                table,
                key,
                run: run.clone(),
                committed,
            });
        }
    }
    index.reverse();
    let mut p = with_usage(totals[0], totals[1], |_| {});
    let view = &p.retained.index[0].view;
    p.retained = Retained {
        index: pages(view, index),
        rows: pages(view, rows),
    };
    p
}

#[test]
fn other_retained_families_still_require_index_matches_but_add_no_report_bytes() {
    let mut p = occupied();
    let retained = &mut p.retained;
    let run = retained.rows[0].entries[0].run.clone();
    for (table, key) in [
        ("research_run_controls", run.clone()),
        ("objects", json!({"kind":"evaluation","identity":run})),
    ] {
        let committed = json!({"schemaVersion":1,"value":table});
        retained.index[0].entries.push(Entry {
            table,
            key: canonical(&key).unwrap(),
            run: run.clone(),
            digest: commitment(table, &key, &committed),
        });
        retained.rows[0].entries.push(Row {
            table,
            run: run.clone(),
            key,
            committed,
        });
        retained.index[1].offset += 1;
        retained.rows[1].offset += 1;
    }
    assert!(p.verify().is_some());
    p.retained.index[0].entries.pop();
    p.retained.index[1].offset -= 1;
    assert!(p.verify().is_none());
}

#[test]
fn matching_index_and_quota_cannot_hide_conflicting_keys() {
    let original = sample();
    for target in ["objects", "report_heads", "report_receipts"] {
        let p = with_prior_keys(|table, key| {
            if table == target {
                let owner = match table {
                    "objects" => &mut key["identity"],
                    "report_receipts" => &mut key["stream"],
                    _ => key,
                };
                owner["childSessionId"] = original["request"]["stream"]["childSessionId"].clone();
            }
        });
        assert!(p.verify().is_none(), "{target}");
    }
    let foreign = with_prior_keys(|table, key| {
        if table == "report_receipts" {
            key["stream"]["runId"] = json!("foreign");
        }
    });
    assert!(foreign.verify().is_none());
}

#[test]
fn balances_require_both_complete_cursors_even_at_zero() {
    assert!(occupied().verify().is_some());
    assert!(with_usage(30, 50, |_| {}).verify().is_none());
    let mut p = packet(|_| {});
    p.retained.rows.clear();
    assert!(p.verify().is_none());
}

#[test]
fn rejects_missing_mismatched_or_repeated_occurrences() {
    for case in 0..8 {
        let mut p = occupied();
        let r = &mut p.retained;
        match case {
            0 => {
                r.index.pop();
            }
            1 => r.rows[1].offset -= 1,
            2 => r.rows[0].view.predecessor = p.after.predecessor.clone(),
            3 => r.index[0].entries[0].digest = "a".repeat(64),
            4 => r.rows[0].entries[0].committed["lastCommit"] = p.before.predecessor.clone(),
            5 => r.index[0].entries[0].key.push(b' '),
            6 => {
                r.rows[0].entries.pop();
                r.rows[1].offset -= 1;
            }
            _ => {
                let entry = &r.index[0].entries[0];
                let copy = Entry {
                    table: entry.table,
                    key: entry.key.clone(),
                    run: entry.run.clone(),
                    digest: entry.digest.clone(),
                };
                r.index[0].entries.push(copy);
                r.index[1].offset += 1;
            }
        }
        assert!(p.verify().is_none(), "case {case}");
    }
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
