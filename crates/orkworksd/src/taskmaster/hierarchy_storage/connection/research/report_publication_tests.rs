use super::super::super::super::super::super::{
    accounting::{Pool, RetainedUsage},
    first_report_codec::{
        publication::{check_scope, custody::Custody, Publication},
        registry::{ControlInputs, RegistryProof},
        Binding,
    },
    ledger::sequence,
    retained::Retained,
};
use super::*;

#[path = "report_admission_fixtures.rs"]
mod admitted;
#[path = "report_attachment_fixtures.rs"]
mod attached;
#[path = "report_custody_tests.rs"]
mod custody;
#[path = "report_draft_fixtures.rs"]
mod drafts;
#[path = "report_launch_fixtures.rs"]
mod launch;
#[path = "report_origin_tests.rs"]
mod origins;
#[path = "report_physical_tests.rs"]
mod physical;
#[path = "report_root_fixtures.rs"]
mod roots;
#[path = "report_spawn_fixtures.rs"]
mod spawned;

// Independently measured from the two checked-in component vectors. These
// are canonical keys plus committed bodies, excluding only outer lastCommit.
const REPORT_BYTES: u64 = 1554 + 483 + 745;

// Only occupied slots have direct proofs. The workspace can have one
// pending draft at a time, including when a peer spans preparation.
const DRAFT: u64 = 2;
const ADMIT: u64 = 3;
const START: u64 = 4;
const PEER_DRAFT: u64 = 5;
const PEER_ADMIT: u64 = 6;
const PEER_START: u64 = 7;
// A peer can publish before preparation when there is no third run.
const EARLY: u64 = PEER_START + 1;
const SUBJECT_DRAFT: u64 = 8;
const SUBJECT_ADMIT: u64 = 9;
const PLAN: u64 = 10;
const AT: Timeline = Timeline {
    admission: ADMIT,
    parent: START,
    plan: PLAN,
    // Independent proofs allow gaps before intent and before PRIOR.
    child: 24,
    header: 24,
};
const RESERVE: u64 = AT.reservation();
const APPROVE: u64 = PLAN + 1;
const INTENT: u64 = RESERVE + 1;
const ALLOCATE: u64 = RESERVE + 2;
const ATTACH: u64 = RESERVE + 3;
const SPAWN_INTENT: u64 = ATTACH + 2;
const EARLY_START: u64 = SPAWN_INTENT + 1;
const SUBJECT_CANDIDATE: u64 = EARLY_START + 1;
const SUBJECT_RESULT: u64 = SUBJECT_CANDIDATE + 1;
const NEXT_CANDIDATE: u64 = SUBJECT_RESULT + 1;
const H: u64 = AT.header();
const PRIOR: u64 = H - 1;
const PUBLISH: u64 = AT.report();
const LATER: u64 = PUBLISH + 1;

fn prior_predecessor() -> Value {
    let mut link = example(vec![], |_| {}).local.p.commit;
    link["commitSequence"] = json!((PRIOR - 1).to_string());
    link["changeDigest"] = json!(format!("{:064x}", PRIOR - 1));
    link
}

struct Example {
    custody: Custody,
    custody_origins: std::collections::HashMap<Value, u64>,
    run_links: Vec<(Value, Value)>,
    runtime_links: Vec<(Value, Value)>,
    drafts: drafts::History,
    admissions: admitted::History,
    roots: BTreeMap<u64, Vec<u8>>,
    selector: Value,
    task_version: u32,
    spawn_intent: Value,
    owners: [(&'static str, Value); 4],
    origins: Vec<(Value, Value)>,
    report_rows: ReportRows,
    initializer: Vec<u8>,
    local: Packet,
    object: Value,
    retained: Retained,
    before: RetainedUsage,
    after: RetainedUsage,
}

fn example(rows: Vec<Row>, alter: impl Fn(&mut Value)) -> Example {
    with_proofs(rows, |seq, m| {
        if seq == PUBLISH {
            alter(m);
        }
    })
}

fn append<T>(pages: &mut [Page<T>], value: T) {
    pages[0].entries.push(value);
    pages[1].offset += 1;
}

fn add_retained(retained: &mut Retained, row: Row) {
    append(&mut retained.index, retained_tests::entry(&row));
    append(&mut retained.rows, row);
}

fn initial_runs(rows: &[Row]) -> Vec<(u64, Row)> {
    let (prefix, _) = vectors();
    let mut runs = vec![(
        ADMIT,
        custody::owners::seed(&prefix["chain"]["startup"]["context"]["run"]),
    )];
    if rows.iter().any(|r| r.run["runId"] == custody::owners::PEER) {
        // A prior report may already be visible at preparation.
        runs.push((PEER_ADMIT, custody::owners::peer()));
    }
    runs
}

fn with_proofs(rows: Vec<Row>, mutate: impl Fn(u64, &mut Value)) -> Example {
    let runs = initial_runs(&rows);
    with_runs(rows, runs, mutate)
}

// These synthetic proofs exercise the effects, not the authority to admit.
fn with_runs(rows: Vec<Row>, runs: Vec<(u64, Row)>, mutate: impl Fn(u64, &mut Value)) -> Example {
    with_sources(rows, runs, |_, _| {}, mutate)
}

fn with_sources(
    rows: Vec<Row>,
    runs: Vec<(u64, Row)>,
    alter: impl Fn(&Row, &mut roots::Root),
    mutate: impl Fn(u64, &mut Value),
) -> Example {
    // Leave H for earlier reports, evidence or other work in the workspace.
    let child = if rows.is_empty() { H } else { EARLY_START };
    with_start(rows, runs, child, alter, mutate)
}

fn with_start(
    rows: Vec<Row>,
    runs: Vec<(u64, Row)>,
    child: u64,
    alter: impl Fn(&Row, &mut roots::Root),
    mutate: impl Fn(u64, &mut Value),
) -> Example {
    with_steps(rows, runs, child, &BTreeMap::new(), alter, mutate)
}

fn with_steps(
    mut rows: Vec<Row>,
    runs: Vec<(u64, Row)>,
    child: u64,
    writes: &BTreeMap<u64, Vec<Value>>,
    alter: impl Fn(&Row, &mut roots::Root),
    mutate: impl Fn(u64, &mut Value),
) -> Example {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let source = &prefix["reportAssumption"]["source"];
    let mut object = json!({"table":"objects",
        "key":{"kind":"research-report","identity":source["reportIdentity"]},
        "value":{"body":registry["request"]["report"],"digest":source["contentDigest"]}});
    let initial = &prefix["views"][0]["rows"][0];
    let key = &initial["key"];
    let mut peer_starts = Vec::new();
    let roots: Vec<_> = runs
        .iter()
        .map(|(at, row)| {
            let runtime = (row.key == *key).then(|| (START, json!({
            "schemaVersion":1,"attachment":prefix["runtimeHistory"][0]["value"]["body"]["parent"]
        })));
            let mut root = roots::Root::new(row, runtime);
            if row.key["runId"] == custody::owners::PEER && *at == PEER_ADMIT {
                root.start_peer(PEER_START, "a", "b");
            }
            alter(row, &mut root);
            if root.pending {
                root.parents.clear();
            }
            if row.key["runId"] == custody::owners::PEER {
                for (seq, current) in &root.parents {
                    let peer = roots::Root::peer_runtime(&row.key, current);
                    peer_starts.push((*seq, roots::effect(&peer)));
                    rows.push(peer);
                }
            }
            root
        })
        .collect();
    let drafts = drafts::History::new(&runs, &roots);
    let mut selector = json!({"table":"research_lifecycle_state","key":key,
        "value":{"schemaVersion":1,"body":{"schemaVersion":1,"run":key,
          "summaryVersion":0,"completedResearchPlan":null,"currentSummary":null,
          "pendingStageContinue":null,"finishDisposition":null}}});
    let mut admissions = admitted::History::new(&runs, &roots, &selector, &mut rows);
    admissions.record_charges(&rows, writes);
    // Leave room for the cited report before the first evaluation.
    let evaluated = rows
        .iter()
        .any(|r| r.table == "objects" && r.key["kind"] == "assignment-evaluation");
    let report_origin = if evaluated { PRIOR - 1 } else { H };
    // The publication packet supplies the publisher and workspace. Count
    // the other run's retained entries, including just its surviving head.
    let peer_bytes = rows
        .iter()
        .filter(|row| {
            row.run["runId"] == custody::owners::PEER
                && (matches!(row.table, "report_heads" | "report_receipts")
                    || (row.table == "objects" && row.key["kind"] == "research-report"))
        })
        .map(retained_tests::size)
        .sum::<u64>();
    if peer_bytes != 0 {
        admissions.replace_usage(report_origin, origins::peer_ledger(), 0, peer_bytes);
    }
    let earlier = drafts
        .steps
        .keys()
        .copied()
        .filter(|s| *s > 1)
        .chain(
            admissions
                .stored
                .values()
                .any(|(seq, _)| *seq == EARLY)
                .then_some(EARLY),
        )
        .chain([APPROVE, INTENT, ALLOCATE, SPAWN_INTENT])
        .chain(writes.keys().copied())
        .chain(evaluated.then_some(PRIOR - 1))
        .collect::<Vec<_>>();
    let launch_steps = launch::steps(&prefix, admissions.prior_peer_controls);
    // A later peer can change the workspace total without rewriting
    // the publisher's original successful spawn or run balance.
    let mut at = AT;
    let later_control = charges::peer_bytes(&rows, key) != admissions.prior_peer_controls;
    at.child = if later_control { EARLY_START } else { child };
    let workspace_origin = if admissions.before.contains_key(&PRIOR) {
        PRIOR
    } else if later_control {
        H
    } else {
        at.child
    };
    let spawn_steps = spawned::steps(&prefix, admissions.prior_peer_controls, at.child);
    let mut owners = spawned::rows(&prefix);
    let charges::Publication {
        origins,
        report_rows,
        initializer,
        packet: mut local,
        mut retained,
        mut before,
        mut after,
        ..
    } = charges::with_rows(
        rows,
        Some(("research_lifecycle_state", selector.clone())),
        Some(charges::Prefix {
            at,
            earlier: &earlier,
            owners: &owners,
            workspace_origin,
            report_origin,
        }),
        |seq, m| {
            if seq == ADMIT {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .extend([insert(initial), insert(&selector)]);
            }
            admissions.apply(seq, m);
            drafts.apply(seq, m);
            if seq == 1 {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .insert(0, insert(&physical::registration::row()));
            }
            if let Some(changes) = spawn_steps.get(&seq) {
                let original = m["changes"].as_array_mut().unwrap();
                // The isolated selection packet supplies a placeholder
                // before-image. Use the actual pending state here.
                original.retain(|c| c["table"] != "research_run_controls");
                original.extend_from_slice(changes);
            }
            if let Some(changes) = launch_steps.get(&seq) {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .extend_from_slice(changes);
            }
            for (_, effect) in peer_starts.iter().filter(|(at, _)| *at == seq) {
                m["changes"].as_array_mut().unwrap().push(effect.clone());
            }
            if let Some(effects) = writes.get(&seq) {
                m["changes"]
                    .as_array_mut()
                    .unwrap()
                    .extend_from_slice(effects);
            }
            mutate(seq, m);
        },
    );
    launch::bind(&mut local);
    admissions.bind(&local.proofs);
    let spawn_intent = drafts::link(&local.proofs[&SPAWN_INTENT]);
    for (table, row) in &mut owners {
        row["value"]["lastCommit"] = if *table == "research_plan_controls" {
            local.p.approved.approval["lastCommit"].clone()
        } else {
            local.rows["run"]["value"]["lastCommit"].clone()
        };
    }
    let mut separate = BTreeMap::new();
    local.proofs.retain(|&seq, proof| {
        if matches!(seq, START | PLAN | RESERVE | PUBLISH) || seq == at.child {
            return true;
        }
        // After a later peer admission H may be an unrelated gap.
        // Retain its proof when it actually writes a summary or ledger.
        if seq == H
            && serde_json::from_slice::<Value>(proof).unwrap()["changes"]
                .as_array()
                .unwrap()
                .is_empty()
        {
            return false;
        }
        separate.insert(seq, std::mem::take(proof));
        false
    });
    let link = |seq| drafts::link(&separate[&seq]);
    let lifecycle = Row {
        table: "research_lifecycle_state",
        key: key.clone(),
        run: key.clone(),
        committed: selector["value"].clone(),
    };
    let n = retained_tests::size(&lifecycle);
    let pool = &mut local.p.retained_usage.as_mut().unwrap().control;
    pool.workspace += n;
    pool.run += n;
    let captured = local.p.inventory.as_mut().unwrap();
    let through = sequence(&captured.view.predecessor).unwrap();
    add_retained(&mut captured.retained, lifecycle);
    selector["value"]["lastCommit"] = link(ADMIT);
    for row in retained.rows[0].entries.iter().filter(|row| {
        row.run == *key
            && matches!(
                row.table,
                "research_control_inputs" | "research_collections"
            )
    }) {
        custody::owners::prepare(&mut local.p, row);
    }
    for row in retained.rows[0].entries.iter().filter(|row| {
        row.key != *key
            && matches!(
                row.table,
                "research_run_controls" | "research_lifecycle_state"
            )
    }) {
        if admissions.stored[&(row.table, row.key.clone())].0 <= through {
            custody::owners::prepare(&mut local.p, row);
        }
    }
    let mut run_links = Vec::new();
    let mut runtime_links = Vec::new();
    for runtime in retained.rows[0]
        .entries
        .iter()
        .filter(|r| r.table == "research_runtime_attachments" && r.key["kind"] == "parent")
    {
        let link = if runtime.run == *key {
            local.history.runtimes[0].entries[0]["value"]["lastCommit"].clone()
        } else {
            match peer_starts
                .iter()
                .find(|(_, change)| change["key"] == runtime.key)
                .unwrap()
                .0
            {
                H => local.rows["header"].clone(),
                seq => link(seq),
            }
        };
        if sequence(&link).unwrap() <= through {
            custody::owners::prepare(&mut local.p, runtime);
        }
        runtime_links.push((runtime.key.clone(), link));
    }
    for ((seq, row), mut root) in runs.into_iter().zip(roots) {
        let mut related_rows = Vec::new();
        if root.pending {
            related_rows.push(root.pending_row());
        } else {
            let origin = match seq {
                PLAN => local.p.approved.plan_commit.clone(),
                H => local.rows["header"].clone(),
                _ => link(seq),
            };
            run_links.push((row.key.clone(), origin.clone()));
            let source = root.source_row();
            if source.run != row.key {
                run_links.push((source.run.clone(), origin));
            }
            let parent = root.parent_at(&source.run, u64::MAX);
            related_rows.push(source);
            related_rows.push(parent);
        }
        if root.draft_at <= through && (root.pending || seq > through) {
            custody::owners::prepare(&mut local.p, &root.pending_row());
        }
        related_rows.append(&mut root.artifacts);
        for related in related_rows {
            if related.table == "preparation_artifacts" {
                if root.draft_at <= through {
                    custody::owners::prepare(&mut local.p, &related);
                }
            } else if !root.pending && seq <= through {
                if related.table == "parent_attachments" {
                    custody::owners::prepare(&mut local.p, &root.parent_at(&related.run, through));
                } else {
                    custody::owners::prepare(&mut local.p, &related);
                }
            }
            add_retained(&mut retained, related);
        }
        if root.pending {
            continue;
        }
        if seq <= through {
            custody::owners::prepare(&mut local.p, &row);
        }
        add_retained(&mut retained, row);
    }
    let source_usage = attached::record(&mut local.p, &mut admissions, &mut retained, mutate);
    assert!(separate.insert(ATTACH, local.p.manifest.clone()).is_none());
    for usage in [&mut before, &mut after] {
        usage.preparation = drafts.usage(key);
        usage.source.run = source_usage.run;
        usage.source.workspace = source_usage.workspace;
    }
    assert_eq!(after.report.run - before.report.run, REPORT_BYTES);
    assert_eq!(
        after.report.workspace - before.report.workspace,
        REPORT_BYTES
    );
    let h = &local.prior["objects"].owners[0].view;
    object["value"]["lastCommit"] = after.predecessor.clone();
    let request = &registry["request"];
    let profiles = retained.rows[0].entries.iter()
        .filter(|r| r.table == "objects" && r.key["kind"] == "research-report")
        .map(|row| {
            let id = &row.key["identity"];
            let mut stream = request["stream"].clone();
            for field in ["runId", "reservationId"] {
                stream[field] = id[field].clone();
            }
            (id.clone(), json!({"stream":stream,
                "lineage":{"sidecarGeneration":id["sidecarGeneration"],"launchGeneration":id["launchGeneration"]},
                "questionIds":request["report"]["questionIds"],"captures":[]}))
        }).collect();
    Example {
        custody_origins: writes
            .iter()
            .flat_map(|(&at, effects)| {
                effects
                    .iter()
                    .filter(|c| matches!(c["table"].as_str(), Some("objects" | "heads")))
                    .map(move |c| (c["key"].clone(), at))
            })
            .collect(),
        run_links,
        runtime_links,
        drafts,
        admissions,
        roots: separate,
        selector,
        task_version: 7,
        spawn_intent,
        owners,
        custody: Custody {
            profiles: capture(h, profiles),
            forward: capture(h, vec![]),
            reverse: capture(h, vec![]),
        },
        origins,
        report_rows,
        initializer,
        retained,
        before,
        after,
        object,
        local,
    }
}

impl Example {
    fn read_at(
        &self,
        snapshot: &rusqlite::Transaction<'_>,
        budget: &mut Budget,
    ) -> Option<Binding> {
        self.with_publication(|publication, local| publication.verify(snapshot, local, budget))
    }

    fn keys_match(&self) -> bool {
        self.with_publication(|p, local| {
            p.check_keys(&local.preparation.frozen["runId"], &local.evidence)
        })
        .is_some()
    }

    fn with_publication<T>(
        &self,
        check: impl FnOnce(Publication<'_>, &ControlInputs<'_>) -> Option<T>,
    ) -> Option<T> {
        let p = &self.local;
        let registry = &p.rows["registry"];
        let r = &registry["request"];
        let stored = StoredReport {
            descriptor: &canonical(&r["report"]).unwrap(),
            head_key: &canonical(&registry["headRow"]["key"]).unwrap(),
            head: &canonical(&registry["headRow"]["value"]).unwrap(),
            receipt_key: &canonical(&registry["receiptRow"]["key"]).unwrap(),
            receipt: &canonical(&registry["receiptRow"]["value"]).unwrap(),
        };
        let proof = RegistryProof {
            retained: &self.retained,
            object_key: &canonical(&self.object["key"]).unwrap(),
            object_value: &canonical(&self.object["value"]).unwrap(),
            manifest: p.proofs.get(&PUBLISH)?,
            before: &self.before,
            after: &self.after,
        };
        let profile = json!({"stream":r["stream"],
            "lineage":{"sidecarGeneration":p.rows["child"]["sidecarGeneration"],
                "launchGeneration":p.rows["child"]["launchGeneration"]},
            "questionIds":r["report"]["questionIds"],"captures":[]});
        let mut manifests = p.proofs.clone();
        manifests.extend(self.roots.clone());
        if !self.initializer.is_empty() {
            manifests.insert(1, self.initializer.clone());
        }
        let local = ControlInputs {
            preparation: &p.p,
            consumers: &p.consumers,
            selection: selected(&p.rows),
            evidence: Evidence {
                admissions: &self.admissions.before,
                selector: Some(&self.selector),
                spawn_intent: Some(&self.spawn_intent),
                history: &p.history,
                prior: &p.prior,
                view: &p.view,
                manifests: &manifests,
            },
            balances: &self.origins,
            report_rows: &self.report_rows,
        };
        let publication = Publication {
            custody: &self.custody,
            registry: proof,
            stored,
            profile: &profile,
            task_version: self.task_version,
        };
        check(publication, &local)
    }
}

fn prior(table: &'static str, key: Value) -> Row {
    let run = report_keys()[1].1.clone();
    Row {
        table,
        key,
        run: json!({"workspaceId":run["workspaceId"],"runId":run["runId"]}),
        committed: json!({"schemaVersion":1,"value":table}),
    }
}

#[test]
fn a_verified_report_cannot_hide_an_extra_control_byte() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    e.after.control.run += 1;
    e.after.control.workspace += 1;
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn complete_custody_still_requires_the_original_quota_rows_and_proofs() {
    let mut e = example(vec![], |_| {});
    assert!(e.read(&mut Budget::new()).is_some());
    let row = e.origins.pop().unwrap();
    assert!(e.read(&mut Budget::new()).is_none());
    e.origins.push(row);
    assert!(e.read(&mut Budget::new()).is_some());
    // Keep all physical rows and their original links while withholding
    // the initializer from both proof sources.
    let mut db = physical::snapshot(&e);
    assert_eq!(
        db.execute("DELETE FROM main.commit_proof WHERE sequence=1", [])
            .unwrap(),
        1
    );
    e.initializer.clear();
    assert!(e
        .read_at(&db.transaction().unwrap(), &mut Budget::new())
        .is_none());
}

#[test]
fn balances_for_an_earlier_report_defeat_an_empty_stream_lookup() {
    assert!(example(vec![], |_| {}).read(&mut Budget::new()).is_some());
    // Same stream, different report ID, generations and version. The object
    // cannot collide with the exact insertion key checked by the registry.
    let (table, key) = report_keys()[0].clone();
    let e = example(vec![prior(table, key)], |_| {});
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn a_valid_descriptor_must_also_match_the_approved_scope() {
    use crate::taskmaster::child_sources::reports;
    let (prefix, registry) = vectors();
    let scope = &prefix["chain"]["startup"]["scope"];
    let request = &registry["registryComponents"]["request"];
    for case in 0..4 {
        let mut report = request["report"].clone();
        let mut reference = scope["excerpts"][0]["reference"].clone();
        if case == 1 {
            report["questionIds"] = json!(["q-a"]);
        }
        if case == 2 {
            reference["path"] = json!("unapproved.txt");
        }
        let questions = if case == 3 {
            json!(["q-b"])
        } else {
            report["questionIds"].clone()
        };
        report["findings"] = json!([{"questionIds":questions,"answer":"Synthetic excerpt",
            "evidenceReferenceIds":["e-a"],"classification":"established"}]);
        report["evidenceReferences"] = json!([reference]);
        report.as_object_mut().unwrap().remove("contentDigest");
        report["contentDigest"] = json!(domain("orkworks.research-report.v1", &report).unwrap());
        let profile = json!({"stream":request["stream"],"questionIds":report["questionIds"],
            "lineage":{"sidecarGeneration":report["sidecarGeneration"],"launchGeneration":report["launchGeneration"]},
            "captures":[{"reference":reference,"bytesBase64":"w6nwn5mC"}]});
        reports::validate_descriptor(&report, &profile).unwrap();
        let accepted = check_scope(&report, scope).is_some();
        assert_eq!(accepted, case == 0, "case {case}");
    }
}

#[test]
fn the_run_owners_and_the_retained_keys_must_agree_in_both_directions() {
    for (table, mut key) in report_keys() {
        let rows = if table == "heads" {
            key["identity"]["reservationId"] = json!("other");
            vec![prior(table, key.clone())]
        } else {
            origins::alternate("reservationId", "other")
        };
        let mut e = example(rows, |_| {});
        for row in &e.retained.rows[0].entries {
            if let Some(range) = e.local.prior.get_mut(row.table) {
                if row.table == table {
                    key = row.key.clone();
                } else {
                    range.owners = pages(&range.owners[0].view, vec![row.key.clone()]);
                }
            }
        }
        assert!(!e.keys_match(), "{table} missing owner");
        assert!(
            e.read(&mut Budget::new()).is_none(),
            "{table} missing owner"
        );
        let set = |p: &mut Packet, key: Value| {
            let r = p.prior.get_mut(table).unwrap();
            r.owners = pages(&r.owners[0].view, vec![key]);
        };
        set(&mut e.local, key.clone());
        assert!(e.keys_match(), "{table}");
        // A disjoint generic report key passes the scope test. This
        // profile has only compact report heads and needs a real target.
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            table != "heads",
            "{table}"
        );
        let mut missing = example(vec![], |_| {});
        set(&mut missing.local, key.clone());
        assert!(!missing.keys_match());
        assert!(
            missing.read(&mut Budget::new()).is_none(),
            "{table} missing retained row"
        );
        match table {
            "objects" => key["identity"]["reportId"] = json!("another"),
            "heads" => key["identity"]["taskId"] = json!("another"),
            "report_receipts" => key["reportVersion"] = json!(6),
            _ => key["taskId"] = json!("another"),
        }
        set(&mut e.local, key);
        assert!(e.local.verify().is_some());
        assert!(!e.keys_match());
        assert!(e.read(&mut Budget::new()).is_none(), "{table} same count");
    }
}

fn candidate_row(result: &Value) -> Row {
    let mut body = result.clone();
    for field in ["resultRevision", "candidateDigest", "timeCostEvidence"] {
        body.as_object_mut().unwrap().remove(field);
    }
    let assignment = &body["assignmentIdentity"];
    let digest = domain("orkworks.assignment-result-candidate.v1", &body).unwrap();
    Row {
        table: "objects",
        key: json!({"kind":"assignment-result-candidate","identity":{
            "assignmentIdentity":assignment,"candidateDigest":digest}}),
        committed: json!({"body":body,"digest":digest}),
        run: json!({"workspaceId":assignment["workspaceId"],"runId":assignment["runId"]}),
    }
}

fn result_row(assignment: &Value, previous: Option<&Row>, alter: impl FnOnce(&mut Value)) -> Row {
    let kind = if assignment["kind"] == "root" {
        "parent-runtime"
    } else {
        "child-launch"
    };
    let (revision, predecessor) = match previous {
        Some(row) => (
            2,
            json!({"kind":"revision","resultRevision":1,
            "resultDigest":row.committed["digest"]}),
        ),
        None => (1, json!({"kind":"no-head"})),
    };
    let generation = if previous.is_some() { "3" } else { "2" };
    let mut body = json!({"schemaVersion":1,"assignmentIdentity":assignment,
        "authorityGeneration":{"kind":kind,"generation":generation.repeat(64),"sidecarGeneration":"1".repeat(64)},
        "predecessor":predecessor,"outputs":[],"timeCostEvidence":[],"resultRevision":revision});
    alter(&mut body);
    body["candidateDigest"] = candidate_row(&body).committed["digest"].take();
    let digest = domain("orkworks.assignment-result.v1", &body).unwrap();
    let key = json!({"kind":"assignment-result","identity":{
        "assignmentIdentity":assignment,"resultRevision":revision,"resultDigest":digest}});
    Row {
        table: "objects",
        key,
        committed: json!({"body":body,"digest":digest}),
        run: json!({"workspaceId":assignment["workspaceId"],"runId":assignment["runId"]}),
    }
}

// The older report's run owns this result. It consumes no report bytes.
fn peer_rows(alter: impl FnOnce(&mut Value)) -> (Vec<Row>, Vec<Value>) {
    let assignment = &roots::source(custody::owners::PEER)["receipt"]["rootAssignmentIdentity"];
    with_prior_result(assignment, alter)
}

fn with_prior_result(assignment: &Value, alter: impl FnOnce(&mut Value)) -> (Vec<Row>, Vec<Value>) {
    let mut rows = origins::other_run();
    let result = result_row(assignment, None, alter);
    let head = json!({"kind":"assignment-result","identity":assignment});
    let target = json!({"target":{"key":result.key,"digest":result.committed["digest"]}});
    let mut changes = Vec::new();
    for (table, key, committed) in [
        ("objects", result.key, result.committed),
        ("heads", head, target),
    ] {
        changes.push(insert(&json!({"table":table,"key":key,"value":committed})));
        rows.push(Row {
            table,
            key,
            committed,
            run: result.run.clone(),
        });
    }
    (rows, changes)
}

fn peer_result() -> Example {
    with_peer_result(|_| {})
}

fn with_peer_result(alter: impl FnOnce(&mut Value)) -> Example {
    let (mut rows, changes) = peer_rows(alter);
    let first = add_candidate(&mut rows);
    let runs = initial_runs(&rows);
    custody::with_writes(
        rows,
        runs,
        BTreeMap::from([(PRIOR, vec![first]), (H, changes)]),
    )
}

fn add_candidate(rows: &mut Vec<Row>) -> Value {
    let result = rows
        .iter()
        .find(|r| r.table == "objects" && r.key["kind"] == "assignment-result")
        .unwrap();
    let candidate = candidate_row(&result.committed["body"]);
    let effect =
        insert(&json!({"table":"objects","key":candidate.key,"value":candidate.committed}));
    rows.push(candidate);
    effect
}

#[test]
fn a_resealed_result_needs_a_matching_generation_and_cannot_imply_missing_payloads() {
    for case in [
        "generation",
        "digest",
        "payload",
        "missing",
        "elapsed",
        "other-runtime",
    ] {
        let e = with_peer_result(|body| match case {
            "generation" => body["authorityGeneration"]["kind"] = json!("child-launch"),
            "digest" => body["authorityGeneration"]["generation"] = json!("invalid"),
            "payload" => {
                body["outputs"] = json!([{"declarationId":"a","declarationKind":"text","state":"present",
                "source":{"kind":"workspace-path","path":"a.txt"},"sizeBytes":0,"contentDigest":"0".repeat(64)}])
            }
            "missing" => {
                body["outputs"] =
                    json!([{"declarationId":"a","declarationKind":"text","state":"missing"}])
            }
            _ => {
                let mut authority = body["authorityGeneration"].clone();
                if case == "other-runtime" {
                    authority["generation"] = json!("3".repeat(64));
                }
                body["timeCostEvidence"] = json!([{"kind":"elapsed","elapsedMilliseconds":1,"authorityGeneration":authority}]);
            }
        });
        assert_eq!(
            e.read(&mut Budget::new()).is_some(),
            case == "elapsed",
            "{case}"
        );
    }
}

#[test]
fn check_the_local_run_while_counting_the_entire_workspace() {
    let e = peer_result();
    assert_eq!(e.before.report.run, 0);
    assert_eq!(e.after.report.run, REPORT_BYTES);
    assert!(e.before.report.workspace > 0);
    assert!(e.read(&mut Budget::new()).is_some());

    // These empty custody ranges were valid for a different set of balances.
    let mut other = example(vec![], |_| {});
    assert!(other.read(&mut Budget::new()).is_some());
    assert_ne!(e.before.predecessor, other.before.predecessor);
    other.custody = e.custody;
    assert!(other.read(&mut Budget::new()).is_none());

    let (table, key) = report_keys()[3].clone();
    let e = example(vec![prior(table, key)], |_| {});
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn generic_heads_belong_to_their_own_run_and_stream() {
    let (table, mut key) = report_keys()[3].clone();
    key["identity"]["runId"] = json!("other");
    let mut foreign = prior(table, key);
    foreign.run["runId"] = json!("other");
    let e = example(vec![foreign], |_| {});
    assert!(e.keys_match());
    assert!(e.read(&mut Budget::new()).is_none());
}

#[test]
fn one_resealed_manifest_must_cover_registry_controls_and_balances() {
    for i in 0..11 {
        let e = example(vec![], |m| {
            assert_eq!(m["changes"].as_array().unwrap().len(), 11);
            m["changes"][i]["afterDigest"] = json!("e".repeat(64));
        });
        assert!(e.read(&mut Budget::new()).is_none(), "effect {i}");
    }
}

fn proposal_observations() -> usize {
    // The combined example adds three paired rows (the seed at H and the lifecycle
    // selector at both checkpoints), draft and admission proofs, the current
    // selector observation and three terminal probes for custody.
    // Four capability references at both checkpoints. At H the source
    // and the parent also have independent retained rows and index entries.
    // The earlier retained pair includes the parent runtime as well.
    let logical = charges::ACCOUNTING_OBSERVATIONS + 6 + 2 + 1 + 3 + 4 * 2 * 2 + 2 * 2 + 2;
    // Header, report and dependency tables. Then quota and proof schemas,
    // seven quota rows plus page and EOF, seven proof seeks and one future probe.
    let registry = 43 + 8 + 13 + (7 + 2) + 7 + 1;
    // Six control schemas (7 each), pages and EOF probes, seven rows
    // and a second pass over the seven proofs.
    let controls = 6 * (7 + 2) + 7 + 7;
    // Seed, source and parent. Empty draft table and four artifact occurrences.
    let preparation = 3 * (7 + 2 + 1) + (7 + 1) + (7 + 2 + 4);
    // One predecessor, the summary schema and row, eleven additional
    // root balances, four workspace summary and five subject counters.
    let admission = 1 + (7 + 2 + 1) + 11 + 4 + 5;
    // Eight retained source rows and their index. Four nonempty assignment
    // families, one plan object, two empty alternative families. The child
    // summary and five ledgers, workspace source counter and proof (three passes).
    let child = 8 * 2 + 4 * (7 + 2 + 1) + 1 + 2 * (7 + 1) + 1 + 5 + 1 + 3;
    // Two retained pairs before attachment, three more source tables
    // and three more direct proofs in each of the three passes.
    let launch = 2 * 2 + 3 * (7 + 2 + 1) + 3 * 3;
    // Four paired controls and table scans. The intent has a separate
    // captured link and one direct proof in each of the three passes.
    let spawn = 4 * (2 + 7 + 2 + 1) + 1 + 3;
    // Thirty table shapes and independent EOF probes at H.
    // The main catalog contributes one seek, one page, 64 names and EOF.
    let empty = 30 * (7 + 1) + 1 + 1 + 64 + 1;
    // The registration has its own shape, page, single row and EOF.
    let registration = 7 + 2 + 1;
    logical
        + registry
        + controls
        + preparation
        + admission
        + child
        + launch
        + spawn
        + empty
        + registration
}

#[test]
fn one_budget_covers_selection_accounting_and_custody() {
    let e = example(vec![], |_| {});
    let mut exact = Budget::new();
    for _ in 0..4096 - proposal_observations() {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(e.read(&mut exact).is_some());
    assert!(exact.observe().is_none());
    assert!(e.read(&mut short).is_none());
}

#[test]
fn rereading_after_a_later_parent_assessment_preserves_the_original_receipt() {
    let mut e = example(vec![], |_| {});
    let original = e.read(&mut Budget::new()).unwrap();
    let p = &mut e.local;
    let registry = &p.rows["registry"];
    assert_eq!(original.request, canonical(&registry["request"]).unwrap());
    assert_eq!(
        original.response,
        canonical(&registry["receiptRow"]["value"]["response"]).unwrap()
    );

    let later = reassess(p);
    let current = p.history.current.clone();
    assert_eq!(current["inputRevision"], 4);
    assert!(e.read(&mut Budget::new()).is_none());
    e.local.proofs.insert(LATER, later);
    for _ in 0..2 {
        let checked = e.read(&mut Budget::new()).unwrap();
        assert_eq!(checked.request, original.request);
        assert_eq!(checked.response, original.response);
        assert_eq!(checked.source, original.source);
        assert_eq!(e.local.history.current, current);
    }
    // The new assessment cannot supply an origin for a balance at H.
    let original_link = e.origins[0].1["lastCommit"].take();
    e.origins[0].1["lastCommit"] = e.local.view.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
    e.origins[0].1["lastCommit"] = original_link;
    assert!(e.read(&mut Budget::new()).is_some());
    e.after.predecessor = e.local.view.predecessor.clone();
    assert!(e.read(&mut Budget::new()).is_none());
}
