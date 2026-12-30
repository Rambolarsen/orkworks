use super::{
    accounting::{Pool, RetainedUsage},
    discovery::{Page, View},
    domain,
    proof::ROW_DOMAIN,
    retained::{Entry, Retained, Row},
    tests::fixture,
    ResearchPreparation,
};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};

fn pages<T>(view: &View, entries: Vec<T>) -> Vec<Page<T>> {
    let offset = entries.len();
    vec![
        Page {
            view: view.clone(),
            offset: 0,
            entries,
        },
        Page {
            view: view.clone(),
            offset,
            entries: vec![],
        },
    ]
}
pub(super) fn entry(r: &Row) -> Entry {
    Entry {
        table: r.table,
        key: canonical(&r.key).unwrap(),
        run: r.run.clone(),
        digest: domain(
            ROW_DOMAIN,
            &json!({"table":r.table,"key":r.key,"body":r.committed}),
        )
        .unwrap(),
    }
}
pub(super) fn size(r: &Row) -> u64 {
    (canonical(&r.key).unwrap().len() + canonical(&r.committed).unwrap().len()) as u64
}
pub(super) fn capture(row: &mut ResearchPreparation) {
    let inventory = row.inventory.as_mut().unwrap();
    let run = json!({"workspaceId":row.workspace_id,"runId":row.frozen["runId"]});
    let mut rows = vec![];
    let controls = &row.authorization["body"]["intent"]["controls"];
    for (table, key, body) in [
        (
            "research_reservations",
            &row.reservation_key,
            &row.reservation,
        ),
        ("research_allocations", &row.allocation_key, &row.allocation),
    ] {
        rows.push(Row {
            table,
            key: key.clone(),
            run: run.clone(),
            committed: json!({"schemaVersion":1,"body":body}),
        });
    }
    for (name, table) in [
        ("plan", "research_plan_controls"),
        ("run", "research_run_controls"),
        ("launch", "research_launch_controls"),
        ("task", "research_task_controls"),
    ] {
        let c = &controls[name];
        let mut committed = c["value"].clone();
        committed.as_object_mut().unwrap().remove("lastCommit");
        rows.push(Row {
            table,
            key: c["key"].clone(),
            run: run.clone(),
            committed,
        });
    }
    // Bounded owner projections for accounting only. No root codec or
    // native admission is established by these test rows.
    let parent = &row.frozen["parentSessionId"];
    let owner =
        json!({"workspaceId":row.workspace_id,"runId":run["runId"],"parentSessionId":parent});
    for (table, key, field) in [
        ("root_preparations", &run, "bootstrap"),
        ("run_states", &run, "state"),
        ("parent_attachments", parent, "attachment"),
    ] {
        rows.push(Row {
            table,
            key: key.clone(),
            run: run.clone(),
            committed: json!({"schemaVersion":1,(field):owner}),
        });
    }
    for (table, key, committed) in row.approved.rows().unwrap() {
        rows.push(Row {
            table,
            key,
            run: run.clone(),
            committed,
        });
    }
    let pool = |n| Pool {
        run: n,
        workspace: n,
    };
    row.retained_usage = Some(RetainedUsage {
        predecessor: inventory.view.predecessor.clone(),
        source: pool(rows[..2].iter().chain(&rows[9..]).map(size).sum()),
        control: pool(rows[2..6].iter().map(size).sum()),
        preparation: pool(rows[6..9].iter().map(size).sum()),
        report: pool(0),
    });
    inventory.retained = Retained {
        index: pages(&inventory.view, rows.iter().rev().map(entry).collect()),
        rows: pages(&inventory.view, rows),
    };
}

fn accepted(row: &ResearchPreparation) -> bool {
    row.matches("prefix-child", row.lineage["createdAt"].as_str().unwrap())
}

#[test]
fn research_bridge_pairs_retained_pages_and_known_original_rows() {
    let cases: &[fn(&mut Retained)] = &[
        |h| {
            h.index.pop();
        },
        |h| {
            h.rows.pop();
        },
        |h| h.index[0].view.workspace = "elsewhere".into(),
        |h| h.rows[1].view.predecessor["commitSequence"] = json!("2"),
        |h| h.index[1].offset = 0,
        |h| h.rows[1].offset = 0,
        |h| h.index[0].entries[0].key.push(b' '),
        |h| h.index[0].entries[1].digest = "a".repeat(64),
        |h| h.rows[0].entries[1].run["runId"] = json!("another"),
        |h| h.index[0].entries[1] = entry(&h.rows[0].entries[5]),
        |h| h.rows[0].entries[0].committed["lastCommit"] = Value::Null,
        |h| {
            let r = &mut h.rows[0].entries[0];
            r.committed["body"]["reservationDigest"] = json!("b".repeat(64));
            h.index[0].entries[10] = entry(r);
        },
    ];
    for (i, modify) in cases.iter().enumerate() {
        let mut row = fixture();
        modify(&mut row.inventory.as_mut().unwrap().retained);
        assert!(!accepted(&row), "case {i}");
    }
}

#[test]
fn research_bridge_checks_retained_rows_even_if_both_ranges_omit_them() {
    for i in (0..6).chain(9..11) {
        let mut row = fixture();
        let h = &mut row.inventory.as_mut().unwrap().retained;
        let removed = h.rows[0].entries.remove(i);
        h.index[0].entries.remove(10 - i);
        h.index[1].offset -= 1;
        h.rows[1].offset -= 1;
        // Keep the exact same byte charge and match the index, but remove
        // the required key. No quota-floor rejection can mask this check.
        let bytes = size(&removed);
        let mut replacement = removed;
        let key = if i == 9 {
            &mut replacement.key["identity"]
        } else if i == 10 {
            &mut replacement.key["plan"]
        } else if i == 1 {
            &mut replacement.key["task"]
        } else {
            &mut replacement.key
        };
        if i == 3 {
            key["runId"] = json!("b".repeat(66));
        } else {
            key["planId"] = json!("other--plan");
        }
        assert_eq!(size(&replacement), bytes);
        assert!(row.check_history().is_none());
        let h = &mut row.inventory.as_mut().unwrap().retained;
        h.index[0].entries.push(entry(&replacement));
        h.rows[0].entries.push(replacement);
        h.index[1].offset += 1;
        h.rows[1].offset += 1;
        assert!(!accepted(&row));
    }
}

#[test]
fn research_bridge_other_runs_charge_workspace_only() {
    let mut row = fixture();
    let h = &mut row.inventory.as_mut().unwrap().retained;
    let u = row.retained_usage.as_mut().unwrap();
    assert_eq!((u.source.run, u.control.run), (6726, 6488));
    for (i, pool) in [(0, &mut u.source), (3, &mut u.control)] {
        let original = &h.rows[0].entries[i];
        let mut other = Row {
            table: original.table,
            key: original.key.clone(),
            run: original.run.clone(),
            committed: original.committed.clone(),
        };
        let id = json!(format!("{}-2", "b".repeat(64)));
        other.run["runId"] = id.clone();
        other.key["runId"] = id.clone();
        if i == 3 {
            other.committed["body"]["runId"] = id;
        }
        pool.workspace += size(&other);
        h.index[0].entries.push(entry(&other));
        h.rows[0].entries.push(other);
        h.index[1].offset += 1;
        h.rows[1].offset += 1;
    }
    super::ledger_tests::bind_balances(&mut row);
    assert!(accepted(&row));
    let u = row.retained_usage.as_mut().unwrap();
    u.source.run = u.source.workspace;
    super::ledger_tests::bind_balances(&mut row);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_discovery_budget_spans_retained_and_assignment_ranges() {
    let mut row = fixture();
    let h = row.inventory.as_mut().unwrap();
    // Eleven paired entries, two data pages, two EOFs, ten assignment EOFs.
    for _ in 0..4096 - 36 {
        h.budget.observe().unwrap();
    }
    assert!(accepted(&row));
    row.inventory.as_mut().unwrap().budget.observe().unwrap();
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_rejects_already_retained_attachment_even_if_charged() {
    let mut row = fixture();
    let h = &mut row.inventory.as_mut().unwrap().retained;
    let extra = Row {
        table: "research_attachments",
        key: row.frozen["childSessionId"].clone(),
        run: h.rows[0].entries[0].run.clone(),
        committed: json!({"schemaVersion":1,"body":row.attachment}),
    };
    let pool = &mut row.retained_usage.as_mut().unwrap().source;
    pool.run += size(&extra);
    pool.workspace += size(&extra);
    h.index[0].entries.push(entry(&extra));
    h.rows[0].entries.push(extra);
    h.index[1].offset += 1;
    h.rows[1].offset += 1;
    super::ledger_tests::bind_balances(&mut row);
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_retained_and_receipt_bytes_share_one_allowance() {
    let mut row = super::ledger_tests::charged();
    let h = row.inventory.as_mut().unwrap();
    let retained: usize = h.retained.rows[0]
        .entries
        .iter()
        .map(|r| {
            2 * r.table.len()
                + 4 * canonical(&r.key).unwrap().len()
                + 2 * canonical(&r.run).unwrap().len()
                + 64
                + canonical(&r.committed).unwrap().len()
        })
        .sum();
    let receipt: usize = h.ranges["receipt_slots"].owners[0]
        .entries
        .iter()
        .map(|e| 3 * e.key.len() + canonical(&e.owner).unwrap().len())
        .sum::<usize>()
        + b"truefalse".len();
    h.budget
        .charge(16 * 1024 * 1024 - retained - receipt)
        .unwrap();
    assert!(accepted(&row));
    row.inventory.as_mut().unwrap().budget.charge(1).unwrap();
    assert!(!accepted(&row));
}

#[test]
fn research_bridge_requires_evidence_for_remaining_run_usage() {
    let mut row = fixture();
    let usage = row.retained_usage.as_mut().unwrap();
    usage.preparation.run += 1;
    usage.preparation.workspace += 1;
    super::ledger_tests::bind_balances(&mut row);
    assert!(!accepted(&row));
}

// Accounting projections only. Report codec and stream history checks belong
// to the report owner, prior to supplying these retained ranges.
pub(super) fn with_report(row: &mut ResearchPreparation) {
    let h = &mut row.inventory.as_mut().unwrap().retained;
    let run = h.rows[0].entries[0].run.clone();
    let mut stream = run.clone();
    stream["childSessionId"] = json!("older-child");
    let mut identity = stream.clone();
    identity["reportVersion"] = json!(1);
    let pool = &mut row.retained_usage.as_mut().unwrap().report;
    for (table, key, committed) in [
        (
            "objects",
            json!({"kind":"research-report","identity":identity}),
            json!({"body":identity,"digest":"a".repeat(64)}),
        ),
        (
            "report_heads",
            stream.clone(),
            json!({"schemaVersion":1,"head":{"reportVersion":1}}),
        ),
        (
            "report_receipts",
            json!({"stream":stream,"reportVersion":1}),
            json!({"schemaVersion":1,"response":{"reportVersion":1}}),
        ),
    ] {
        let r = Row {
            table,
            key,
            run: run.clone(),
            committed,
        };
        pool.run += size(&r);
        pool.workspace += size(&r);
        h.index[0].entries.push(entry(&r));
        h.rows[0].entries.push(r);
        h.index[1].offset += 1;
        h.rows[1].offset += 1;
    }
    super::ledger_tests::bind_balances(row);
}

#[test]
fn research_bridge_recounts_root_and_report_owners() {
    for i in (6..9).chain(11..14) {
        let mut row = fixture();
        with_report(&mut row);
        assert!(accepted(&row));
        let h = &mut row.inventory.as_mut().unwrap().retained;
        let r = &mut h.rows[0].entries[i];
        let other = json!(format!("{}-1", "b".repeat(64)));
        match i {
            6 => r.committed["bootstrap"]["runId"] = other,
            7 => r.committed["state"]["runId"] = other,
            8 => r.committed["attachment"]["runId"] = other,
            11 => r.key["identity"]["runId"] = other,
            12 => r.key["runId"] = other,
            _ => r.key["stream"]["runId"] = other,
        }
        let captured = entry(r);
        h.index[0].entries[if i < 9 { 10 - i } else { i }] = captured;
        assert!(!accepted(&row), "row {i}");
    }
}

#[test]
fn research_bridge_requires_retained_root_even_when_quota_is_rebalanced() {
    for i in 6..9 {
        let mut row = fixture();
        let h = &mut row.inventory.as_mut().unwrap().retained;
        let removed = h.rows[0].entries.remove(i);
        h.index[0].entries.remove(10 - i);
        h.rows[1].offset -= 1;
        h.index[1].offset -= 1;
        let pool = &mut row.retained_usage.as_mut().unwrap().preparation;
        pool.run -= size(&removed);
        pool.workspace -= size(&removed);
        super::ledger_tests::bind_balances(&mut row);
        assert!(!accepted(&row));
    }
}
