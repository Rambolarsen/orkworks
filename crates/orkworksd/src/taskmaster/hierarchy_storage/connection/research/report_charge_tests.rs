use super::super::super::super::super::{
    accounting::{Pool, RetainedUsage},
    first_report_codec::registry::{ControlInputs, RegistryProof},
    retained::{Entry, Retained, Row},
    retained_tests,
};
use super::*;

#[path = "report_balance_tests.rs"]
mod balances;

// Selection, initializer, balances, descriptor/profile, registry and proof,
// retained ranges, report links and five pairs of preparation end probes.
pub(super) const ACCOUNTING_OBSERVATIONS: usize = 67 + 1 + 4 + 2 + 4 + 16 + 3 + 5 * 2;

pub(super) struct Publication {
    pub(super) origins: Vec<(Value, Value)>,
    pub(super) report_rows: ReportRows,
    pub(super) initializer: Vec<u8>,
    pub(super) packet: Packet,
    pub(super) retained: Retained,
    pub(super) before: RetainedUsage,
    pub(super) after: RetainedUsage,
    object_key: Value,
}

fn projected(row: &Value) -> Value {
    let mut body = row["value"].clone();
    body.as_object_mut().unwrap().remove("lastCommit");
    body
}
fn size(key: &Value, body: &Value) -> u64 {
    (canonical(key).unwrap().len() + canonical(body).unwrap().len()) as u64
}

fn publication(alter: impl Fn(&mut Vec<Value>)) -> Publication {
    with_prior(None, alter)
}

fn with_prior(
    extra: Option<(&'static str, Value)>,
    alter: impl Fn(&mut Vec<Value>),
) -> Publication {
    with_origins(extra, alter, |_, _| {})
}

fn with_origins(
    extra: Option<(&'static str, Value)>,
    alter: impl Fn(&mut Vec<Value>),
    mutate: impl Fn(u64, &mut Value),
) -> Publication {
    with_rows(vec![], extra, None, |seq, m| {
        if seq == 12 {
            alter(m["changes"].as_array_mut().unwrap());
        } else {
            mutate(seq, m);
        }
    })
}

pub(super) struct Prefix<'a> {
    pub(super) at: Timeline,
    pub(super) earlier: &'a [u64],
    pub(super) owners: &'a [(&'static str, Value)],
    pub(super) workspace_origin: u64,
    pub(super) report_origin: u64,
}

pub(super) fn peer_bytes(rows: &[Row], run: &Value) -> u64 {
    rows.iter()
        .filter(|row| {
            matches!(
                row.table,
                "research_collections"
                    | "research_runtime_attachments"
                    | "research_run_controls"
                    | "research_lifecycle_state"
            ) && row.run != *run
        })
        .map(retained_tests::size)
        .sum()
}

// Keep the retained reports and evidence in front of the control rows so
// custody tests can change an older source independently of its index.
pub(super) fn with_rows(
    mut rows: Vec<Row>,
    extra: Option<(&'static str, Value)>,
    prefix: Option<Prefix<'_>>,
    mutate: impl Fn(u64, &mut Value),
) -> Publication {
    let (at, earlier, initial_control) = match &prefix {
        Some(p) => (p.at, p.earlier, 1190 + 388),
        None => (ISOLATED, &[][..], 128),
    };
    let base = packet(|_, _| {});
    let run = &base.rows["run"]["key"];
    let mut index: Vec<_> = rows.iter().rev().map(retained_tests::entry).collect();
    let mut totals = Pool::default();
    let report_origin = prefix.as_ref().map_or(at.header(), |p| p.report_origin);
    let mut prior_changes: BTreeMap<u64, Vec<Value>> = BTreeMap::new();
    let mut reports = BTreeMap::from([
        ("objects", vec![]),
        ("report_heads", vec![]),
        ("report_receipts", vec![]),
    ]);
    for row in &rows {
        if matches!(row.table, "report_heads" | "report_receipts")
            || (row.table == "objects" && row.key["kind"] == "research-report")
        {
            reports
                .get_mut(row.table)
                .unwrap()
                .push((row.key.clone(), row.committed.clone()));
            prior_changes.entry(report_origin).or_default().push(insert(
                &json!({"table":row.table,"key":row.key,"value":row.committed}),
            ));
            totals.workspace += retained_tests::size(row);
            if row.run["runId"] == run["runId"] {
                totals.run += retained_tests::size(row);
            }
        }
    }
    // An unchanged control in a peer run occupies only workspace
    // bytes, both before and after this publication.
    let peers = peer_bytes(&rows, run);
    let mut old = 0;
    let mut next = 0;
    for (table, row) in [
        (
            "research_collections",
            &base.consumers.collections[0].entries[0],
        ),
        (
            "research_expectations",
            &base.consumers.expectations[0].entries[0],
        ),
        ("research_run_controls", &base.rows["run"]),
        ("research_control_inputs", &base.rows["assessment"]),
        (
            "research_runtime_attachments",
            &base.history.runtimes[0].entries[0],
        ),
        (
            "research_runtime_attachments",
            &base.history.runtimes[0].entries[1],
        ),
    ]
    .into_iter()
    .chain(
        prefix
            .iter()
            .flat_map(|p| p.owners)
            .map(|(table, row)| (*table, row)),
    )
    .chain(extra.as_ref().map(|(table, row)| (*table, row)))
    {
        let key = &row["key"];
        let committed = projected(row);
        old += size(key, &committed);
        if matches!(
            table,
            "research_control_inputs"
                | "research_runtime_attachments"
                | "research_lifecycle_state"
                | "research_plan_controls"
                | "research_task_controls"
                | "research_launch_controls"
                | "research_session_states"
        ) {
            next += size(key, &committed);
        }
        rows.push(Row {
            table,
            key: key.clone(),
            run: run.clone(),
            committed,
        });
        index.push(Entry {
            table,
            key: canonical(key).unwrap(),
            run: run.clone(),
            digest: insert(row)["afterDigest"].as_str().unwrap().into(),
        });
    }
    for row in base.rows["after"].as_object().unwrap().values() {
        next += size(&row["key"], &projected(row));
    }
    let registry = &base.rows["registry"];
    let source = binding(&base.rows).source;
    let object_key = json!({"kind":"research-report","identity":source["reportIdentity"]});
    let object = json!({"table":"objects","key":object_key,"value":{"body":registry["request"]["report"],"digest":source["contentDigest"]}});
    let mut origins = vec![];
    let mut extra = vec![];
    let mut report = 0;
    for (table, row) in [
        ("objects", &object),
        ("report_heads", &registry["headRow"]),
        ("report_receipts", &registry["receiptRow"]),
    ] {
        report += size(&row["key"], &projected(row));
        let mut stored = row.clone();
        stored["table"] = json!(table);
        extra.push(insert(&stored));
    }
    for (owner, used, unchanged) in [
        (
            json!({"kind":"run","workspaceId":run["workspaceId"],"runId":run["runId"]}),
            totals.run,
            0,
        ),
        (
            json!({"kind":"workspace","workspaceId":run["workspaceId"]}),
            totals.workspace,
            peers,
        ),
    ] {
        for (resource, prior, after) in [
            (
                "child-control-retained-bytes",
                old + unchanged,
                next + unchanged,
            ),
            ("report-retained-bytes", used, used + report),
        ] {
            let change = |n: u64| {
                insert(
                    &json!({"table":"quota_usage","key":{"owner":owner,"resource":resource},
                "value":{"used":n.to_string(),"reserved":"0"}}),
                )
            };
            let mut effect = change(after);
            let mut origin = change(prior);
            effect["beforeDigest"] = origin["afterDigest"].clone();
            // Workspace usage starts at initialization and run usage at
            // admission. The full prefix supplies earlier control writes.
            let seq = if prior != 0 {
                let admission = if owner["kind"] == "run" {
                    at.admission
                } else {
                    1
                };
                prior_changes.entry(admission).or_default().push(change(
                    if admission == at.admission && resource == "child-control-retained-bytes" {
                        initial_control
                    } else {
                        0
                    },
                ));
                if resource == "report-retained-bytes" {
                    origin["beforeDigest"] = change(0)["afterDigest"].take();
                    report_origin
                } else {
                    origin["beforeDigest"] = json!("d".repeat(64));
                    at.header()
                }
            } else if owner["kind"] == "run" {
                at.admission
            } else {
                1
            };
            origins.push((
                effect["key"].clone(),
                json!({"used":prior.to_string(),"reserved":"0"}),
            ));
            // Full snapshots supply the actual spawn charges. A later
            // peer may separately change the workspace balance at H.
            if resource != "child-control-retained-bytes"
                || prefix.as_ref().is_none_or(|p| {
                    owner["kind"] == "workspace"
                        && p.workspace_origin == at.header()
                        && at.child != at.header()
                })
            {
                prior_changes.entry(seq).or_default().push(origin);
            }
            extra.push(effect);
        }
    }
    let epoch = &base.rows["header"]["storageEpoch"];
    let initial = prior_changes.remove(&1).unwrap();
    let mut init = json!({"schemaVersion":7,"workspaceId":run["workspaceId"],
        "storageEpoch":epoch,"commitSequence":"1","predecessor":null,
        "commandKind":"initialize-store","claim":null,"changes":initial});
    mutate(1, &mut init);
    let first = json!({"storageEpoch":epoch,"commitSequence":"1",
        "changeDigest":domain(CHANGE_DOMAIN,&init).unwrap()});
    let p = timeline(false, at, earlier, |seq, m| {
        if seq == 2 {
            m["predecessor"] = first.clone();
        }
        let changes = m["changes"].as_array_mut().unwrap();
        if let Some(prior) = prior_changes.get(&seq) {
            changes.extend(prior.iter().cloned());
        }
        if seq == at.report() {
            changes.extend(extra.clone());
        }
        mutate(seq, m);
        m["changes"]
            .as_array_mut()
            .unwrap()
            .sort_by_cached_key(|v| (v["table"].to_string(), canonical(&v["key"]).unwrap()));
    });
    let h = p.rows["header"].clone();
    let report_link = if report_origin == at.header() {
        h.clone()
    } else {
        let m: Value = serde_json::from_slice(&p.proofs[&report_origin]).unwrap();
        json!({"storageEpoch":epoch,"commitSequence":report_origin.to_string(),"changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()})
    };
    for (key, value) in &mut origins {
        value["lastCommit"] = if let Some(snapshot) = prefix
            .as_ref()
            .filter(|_| key["resource"] == "child-control-retained-bytes")
        {
            let seq = if key["owner"]["kind"] == "workspace" {
                snapshot.workspace_origin
            } else {
                at.child
            };
            let m: Value = serde_json::from_slice(&p.proofs[&seq]).unwrap();
            json!({"storageEpoch":epoch,"commitSequence":seq.to_string(),"changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()})
        } else if value["used"] != "0" && key["resource"] == "report-retained-bytes" {
            report_link.clone()
        } else if value["used"] != "0" {
            h.clone()
        } else if key["owner"]["kind"] == "workspace" {
            first.clone()
        } else {
            let m: Value = serde_json::from_slice(&p.proofs[&at.admission]).unwrap();
            json!({"storageEpoch":epoch,"commitSequence":at.admission.to_string(),"changeDigest":domain(CHANGE_DOMAIN,&m).unwrap()})
        };
    }
    let view = &p.prior["objects"].owners[0].view;
    let retained = Retained {
        rows: pages(view, rows),
        index: pages(view, index),
    };
    let pool = |n| Pool {
        run: n,
        workspace: n + peers,
    };
    let usage = |predecessor, control, report| RetainedUsage {
        predecessor,
        control: pool(control),
        report: Pool {
            run: totals.run + report,
            workspace: totals.workspace + report,
        },
        source: Pool::default(),
        preparation: Pool::default(),
    };
    let report_rows = reports
        .into_iter()
        .map(|(table, rows)| {
            let entries = rows
                .into_iter()
                .map(|(key, mut body)| {
                    body["lastCommit"] = report_link.clone();
                    (canonical(&key).unwrap(), canonical(&body).unwrap())
                })
                .collect();
            (table, capture(view, entries))
        })
        .collect();
    Publication {
        origins,
        report_rows,
        // The complete prefix also has a registration at commit 1, even
        // after a different report has changed the workspace balance.
        initializer: if prefix.is_some() || totals.workspace == 0 {
            canonical(&init).unwrap()
        } else {
            vec![]
        },
        before: usage(h, old, 0),
        after: usage(p.view.predecessor.clone(), next, report),
        packet: p,
        retained,
        object_key,
    }
}

impl Publication {
    fn verify(&self) -> Option<Binding> {
        self.verify_with(&mut Budget::new())
    }

    fn verify_with(&self, budget: &mut Budget) -> Option<Binding> {
        let p = &self.packet;
        let registry = &p.rows["registry"];
        let request = &registry["request"];
        let report = &request["report"];
        let profile = json!({"stream":request["stream"],"lineage":{"sidecarGeneration":report["sidecarGeneration"],
            "launchGeneration":report["launchGeneration"]},"questionIds":report["questionIds"],"captures":[]});
        let stored = StoredReport {
            descriptor: &canonical(report).unwrap(),
            head_key: &canonical(&registry["headRow"]["key"]).unwrap(),
            head: &canonical(&registry["headRow"]["value"]).unwrap(),
            receipt_key: &canonical(&registry["receiptRow"]["key"]).unwrap(),
            receipt: &canonical(&registry["receiptRow"]["value"]).unwrap(),
        };
        let object = json!({"body":report,"digest":report["contentDigest"],"lastCommit":self.after.predecessor});
        let proof = RegistryProof {
            retained: &self.retained,
            object_key: &canonical(&self.object_key).unwrap(),
            object_value: &canonical(&object).unwrap(),
            manifest: &p.proofs[&12],
            before: &self.before,
            after: &self.after,
        };
        let mut proofs = p.proofs.clone();
        if !self.initializer.is_empty() {
            proofs.insert(1, self.initializer.clone());
        }
        let local = ControlInputs {
            preparation: &p.p,
            consumers: &p.consumers,
            selection: selected(&p.rows),
            evidence: Evidence {
                admissions: &BTreeMap::new(),
                selector: None,
                spawn_intent: None,
                history: &p.history,
                prior: &p.prior,
                view: &p.view,
                manifests: &proofs,
            },
            balances: &self.origins,
            report_rows: &self.report_rows,
        };
        proof.verify_charges(&stored, &profile, 7, &local, &[], budget)
    }
}

#[test]
fn matching_totals_cannot_add_unverified_input_or_runtime_history() {
    let base = packet(|_, _| {});
    let mut input = base.rows["assessment"].clone();
    input["key"]["inputRevision"] = json!(7);
    let mut attachment = base.history.runtimes[0].entries[0].clone();
    attachment["key"]["launchGeneration"] = json!("f".repeat(64));
    for row in [
        ("research_control_inputs", input),
        ("research_runtime_attachments", attachment),
    ] {
        let p = with_prior(Some(row), |_| {});
        assert!(p.packet.verify().is_some());
        assert!(p.verify().is_none());
    }
}

#[test]
fn one_publication_accounts_for_registry_and_control_changes() {
    let p = publication(|_| {});
    assert_eq!(
        p.verify().unwrap().request,
        canonical(&p.packet.rows["registry"]["request"]).unwrap()
    );
}

#[test]
fn equal_byte_totals_cannot_substitute_an_original_control_or_producer() {
    let mut p = publication(|_| {});
    for i in 0..6 {
        let row = &mut p.retained.rows[0].entries[i];
        let original = row.committed.clone();
        row.committed["schemaVersion"] = json!(2);
        assert_eq!(size(&row.key, &row.committed), size(&row.key, &original));
        let digest = insert(&json!({"table":row.table,"key":row.key,"value":row.committed}));
        let entry = &mut p.retained.index[0].entries[i];
        let saved = entry.digest.clone();
        entry.digest = digest["afterDigest"].as_str().unwrap().into();
        assert!(p.verify().is_none(), "row {i}");
        p.retained.rows[0].entries[i].committed = original;
        p.retained.index[0].entries[i].digest = saved;
    }
    assert!(p.verify().is_some());
}

#[test]
fn extra_control_effect_cannot_borrow_the_local_charge() {
    let p = publication(|changes| {
        changes.push(json!({"table":"research_summaries","key":{},"beforeDigest":null,"afterDigest":"a".repeat(64)}));
    });
    assert!(p.packet.verify().is_some());
    assert!(p.verify().is_none());
}

#[test]
fn both_control_balances_require_exact_original_and_final_commitments() {
    for owner in ["run", "workspace"] {
        for field in ["beforeDigest", "afterDigest", "missing"] {
            let p = publication(|changes| {
                let i = changes
                    .iter()
                    .position(|c| {
                        c["key"]["resource"] == "child-control-retained-bytes"
                            && c["key"]["owner"]["kind"] == owner
                    })
                    .unwrap();
                if field == "missing" {
                    changes.remove(i);
                } else {
                    changes[i][field] = json!("a".repeat(64));
                }
            });
            assert!(p.packet.verify().is_some());
            assert!(p.verify().is_none(), "{owner} {field}");
        }
    }
}
