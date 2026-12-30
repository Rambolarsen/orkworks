use super::super::super::super::super::{retained::Row, retained_tests};
use super::super::super::super::proofs::stream::{self as history, Ranges};
use super::*;

#[path = "report_publication_tests.rs"]
mod publication;

pub(super) fn empty(rows: &Value) -> PriorReports {
    let stream = &rows["registry"]["request"]["stream"];
    let probe = || {
        vec![Page {
            view: View {
                workspace: "workspace-1".into(),
                predecessor: rows["header"].clone(),
            },
            offset: 0,
            entries: vec![],
        }]
    };
    ["objects", "report_heads", "report_receipts", "heads"]
        .map(|table| {
            (
                table,
                Ranges {
                    run: json!({"workspaceId":stream["workspaceId"],"runId":stream["runId"]}),
                    owners: probe(),
                    stream: stream.clone(),
                    by_stream: probe(),
                },
            )
        })
        .into()
}

#[test]
fn each_family_needs_both_probes_at_the_original_predecessor() {
    for (table, key) in report_keys() {
        let mut p = packet(|_, _| {});
        p.prior.remove(table);
        assert!(p.verify().is_none(), "{table}");
        for lookup in [false, true] {
            for case in 0..6 {
                let mut p = packet(|_, _| {});
                let r = p.prior.get_mut(table).unwrap();
                let range = if lookup {
                    &mut r.by_stream
                } else {
                    &mut r.owners
                };
                match case {
                    0 => range.clear(),
                    1 => range[0].offset = 1,
                    2 => range[0].view = p.view.clone(),
                    3 => range[0].view.workspace = "other".into(),
                    4 => range[0].view.predecessor["changeDigest"] = json!("f".repeat(64)),
                    _ => *range = pages(&range[0].view, vec![key.clone()]),
                }
                assert!(p.verify().is_none(), "{table} lookup={lookup} case={case}");
            }
        }
    }
}

#[test]
fn publication_can_insert_each_report_row_but_cannot_replace_an_existing_one() {
    let (prefix, registry) = vectors();
    let registry = &registry["registryComponents"];
    let source = &prefix["reportAssumption"]["source"];
    let object = json!({"table":"objects",
        "key":{"kind":"research-report","identity":source["reportIdentity"]},
        "value":{"body":registry["request"]["report"],"digest":source["contentDigest"]}});
    let effects = [&object, &registry["headRow"], &registry["receiptRow"]].map(insert);
    for changed in [None, Some(0), Some(1), Some(2)] {
        let p = packet(|seq, manifest| {
            if seq == 12 {
                let mut rows = effects.clone();
                if let Some(i) = changed {
                    rows[i]["beforeDigest"] = json!("d".repeat(64));
                }
                manifest["changes"]
                    .as_array_mut()
                    .unwrap()
                    .splice(..0, rows);
            }
        });
        assert_eq!(p.verify().is_some(), changed.is_none(), "{changed:?}");
    }
    let (table, key) = &report_keys()[3];
    assert!(with_change(12, table, key, false).verify().is_none());
}

#[test]
fn empty_lookups_must_name_the_entire_original_stream_only() {
    let p = packet(|_, _| {});
    let stream = &p.prior["objects"].stream;
    for field in stream.as_object().unwrap().keys() {
        let mut p = packet(|_, _| {});
        let r = p.prior.get_mut("objects").unwrap();
        r.stream[field] = match field.as_str() {
            "configurationDigest" => json!("e".repeat(64)),
            "planRevision" => json!(2),
            _ => json!("other"),
        };
        assert!(p.verify().is_none(), "{field}");
    }
    let mut p = packet(|_, _| {});
    p.prior.get_mut("report_receipts").unwrap().stream["reportVersion"] = json!(1);
    assert!(p.verify().is_none());
    let mut p = packet(|_, _| {});
    p.prior.get_mut("heads").unwrap().run["runId"] = json!("other");
    assert!(p.verify().is_none());
}

#[test]
fn other_reservations_are_distinct_but_owners_must_be_unique_and_in_scope() {
    let mut p = packet(|_, _| {});
    let mut key = report_keys()[0].1.clone();
    key["identity"]["reservationId"] = json!("other");
    let view = p.prior["objects"].owners[0].view.clone();
    for case in 0..7 {
        let mut row = key.clone();
        let mut entries = vec![];
        match case {
            0 => {}
            1 => entries.push(key.clone()),
            2 => row["identity"]["runId"] = json!("other"),
            3 => row["identity"]["childSessionId"] = Value::Null,
            4 => row["identity"]["reportVersion"] = json!(9),
            5 => row["identity"]["launchGeneration"] = json!("bad"),
            _ => row["kind"] = json!("assignment-result"),
        }
        entries.push(row);
        p.prior.get_mut("objects").unwrap().owners = pages(&view, entries);
        assert_eq!(p.verify().is_some(), case == 0, "case {case}");
    }
}

#[test]
fn retained_owners_can_disprove_absence_even_if_both_ranges_omit_them() {
    for (table, key) in report_keys().into_iter().take(3) {
        let mut p = packet(|_, _| {});
        let h = &mut p.p.inventory.as_mut().unwrap().retained;
        let row = Row {
            table,
            key,
            run: h.rows[0].entries[0].run.clone(),
            committed: json!({"schemaVersion":1}),
        };
        let pool = &mut p.p.retained_usage.as_mut().unwrap().report;
        pool.run += retained_tests::size(&row);
        pool.workspace += retained_tests::size(&row);
        h.index[0].entries.push(retained_tests::entry(&row));
        h.index[1].offset += 1;
        h.rows[0].entries.push(row);
        h.rows[1].offset += 1;
        // The accounting and selection checks really accept these projections.
        assert!(check(&p.p, &p.consumers, &p.rows, &mut Budget::new()).is_some());
        assert!(p.verify().is_none(), "{table}");
    }
}

#[test]
fn every_probe_and_owned_key_copy_uses_the_same_byte_allowance() {
    let mut p = packet(|_, _| {});
    let r = p.prior.get_mut("report_heads").unwrap();
    let mut other = r.stream.clone();
    other["taskId"] = json!("other");
    let n = 4 * (canonical(&r.run).unwrap().len() + canonical(&r.stream).unwrap().len())
        + 2 * canonical(&other).unwrap().len();
    let view = r.owners[0].view.clone();
    r.owners = pages(&view, vec![other]);
    for remaining in [n, n - 1] {
        let mut budget = Budget::new();
        budget.charge(16 * 1024 * 1024 - remaining).unwrap();
        assert_eq!(
            history::check(&p.prior, &p.p, &view, &mut budget).is_some(),
            remaining == n
        );
        assert!(budget.charge(1).is_none());
    }
}

fn report_keys() -> [(&'static str, Value); 4] {
    let (prefix, registry) = vectors();
    let stream = &registry["registryComponents"]["request"]["stream"];
    let mut identity = prefix["reportAssumption"]["source"]["reportIdentity"].clone();
    identity["reportId"] = json!("other-id");
    identity["reportVersion"] = json!(8);
    identity["sidecarGeneration"] = json!("a".repeat(64));
    identity["launchGeneration"] = json!("b".repeat(64));
    [
        (
            "objects",
            json!({"kind":"research-report","identity":identity}),
        ),
        ("report_heads", stream.clone()),
        (
            "report_receipts",
            json!({"stream":stream,"reportVersion":8}),
        ),
        ("heads", json!({"kind":"research-report","identity":stream})),
    ]
}

fn with_change(at: u64, table: &str, key: &Value, deleted: bool) -> Packet {
    packet(|seq, manifest| {
        if seq == at {
            let mut change = json!({"table":table,"key":key,
                "beforeDigest":null,"afterDigest":"a".repeat(64)});
            if deleted {
                change["beforeDigest"] = change["afterDigest"].take();
            }
            // All four tables precede the research control and runtime tables.
            manifest["changes"]
                .as_array_mut()
                .unwrap()
                .insert(0, change);
        }
    })
}

#[test]
fn earlier_report_effects_contradict_empty_ranges_even_after_deletion() {
    for (table, key) in report_keys() {
        for (at, deleted) in [(2, false), (11, true)] {
            assert!(
                with_change(at, table, &key, deleted).verify().is_none(),
                "{table} at {at}"
            );
        }
    }
}

#[test]
fn changing_only_the_reservation_distinguishes_the_earlier_report() {
    let mut key = report_keys()[0].1.clone();
    for (other, accepted) in [(false, false), (true, true)] {
        if other {
            key["identity"]["reservationId"] = json!("other-reservation");
        }
        let mut p = with_change(11, "objects", &key, false);
        let r = p.prior.get_mut("objects").unwrap();
        r.owners = pages(&r.owners[0].view, vec![key.clone()]);
        assert_eq!(p.verify().is_some(), accepted);
    }
}
