use super::super::super::discovery::{Budget, Page, View};
use super::super::snapshots::{Frame, Position::*, Slot::*};
use super::{bind, sample};
use serde_json::json;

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

fn fixture() -> (super::Binding, Frame, Frame) {
    let binding = bind(&sample()).unwrap();
    let identity = &binding.source["reportIdentity"];
    let producer = &identity["runId"];
    let view = View {
        workspace: identity["workspaceId"].as_str().unwrap().into(),
        predecessor: binding.origin.clone(),
    };
    let frame = |changed: bool| Frame {
        generation: identity["sidecarGeneration"].clone(),
        visible: pages(
            &view,
            vec![
                (
                    producer.clone(),
                    if changed {
                        b"selected".to_vec()
                    } else {
                        b"waiting".to_vec()
                    },
                ),
                (
                    json!("dependent"),
                    if changed {
                        b"detail and navigation changed".to_vec()
                    } else {
                        b"prior detail".to_vec()
                    },
                ),
                (json!("historical"), b"retained".to_vec()),
            ],
        ),
        tracking: pages(
            &view,
            vec![
                (json!("historical"), Version(8)),
                (json!("dependent"), Version(if changed { 5 } else { 4 })),
                (producer.clone(), Version(if changed { 3 } else { 2 })),
            ],
        ),
    };
    let pair = (frame(false), frame(true));
    (binding, pair.0, pair.1)
}

#[test]
fn advances_changed_runs_once_and_preserves_retention_only_owners() {
    let (binding, before, mut after) = fixture();
    assert!(binding
        .check_snapshots(Publication, &before, &after, &mut Budget::new())
        .is_some());
    for (i, wrong) in [(0, 9), (1, 4), (1, 6), (2, 2), (2, 4)] {
        let slot = &mut after.tracking[0].entries[i].1;
        let saved = *slot;
        *slot = Version(wrong);
        assert!(binding
            .check_snapshots(Publication, &before, &after, &mut Budget::new())
            .is_none());
        after.tracking[0].entries[i].1 = saved;
    }
}

#[test]
fn retry_never_republishes_or_advances_a_counter() {
    let (binding, before, after) = fixture();
    assert!(binding
        .check_snapshots(Retry, &after, &after, &mut Budget::new())
        .is_some());
    assert!(binding
        .check_snapshots(Retry, &before, &after, &mut Budget::new())
        .is_none());
    assert!(binding
        .check_snapshots(Publication, &before, &before, &mut Budget::new())
        .is_none());
    let (_, _, mut drift) = fixture();
    drift.tracking[0].entries[2].1 = Version(4);
    assert!(binding
        .check_snapshots(Retry, &after, &drift, &mut Budget::new())
        .is_none());
    drift.tracking[0].entries[2].1 = Version(3);
    drift.visible[0].entries[1].1 = b"changed".to_vec();
    assert!(binding
        .check_snapshots(Retry, &after, &drift, &mut Budget::new())
        .is_none());
}

#[test]
fn no_implicit_tracking_allocation_or_counter_wrap() {
    let max = i32::MAX as u32;
    for (old, new, valid) in [
        (Untracked, Untracked, true),
        (Untracked, Version(1), false),
        (Version(4), Untracked, false),
        (Version(0), Version(1), false),
        (Version(max - 1), Version(max), true),
        (Version(max - 1), Exhausted, false),
        (Version(max), Exhausted, true),
        (Version(max), Version(max), false),
        (Version(max), Version(max + 1), false),
        (Exhausted, Exhausted, true),
        (Exhausted, Version(max), false),
    ] {
        let (binding, mut before, mut after) = fixture();
        before.tracking[0].entries[1].1 = old;
        after.tracking[0].entries[1].1 = new;
        assert_eq!(
            binding
                .check_snapshots(Publication, &before, &after, &mut Budget::new())
                .is_some(),
            valid,
            "{old:?} to {new:?}"
        );
    }
}

#[test]
fn reject_partial_foreign_or_repeated_evidence() {
    for case in 0..9 {
        let (binding, mut before, mut after) = fixture();
        match case {
            0 => after.generation = json!("b".repeat(64)),
            1 => before.tracking[0].view.workspace = "foreign".into(),
            2 => after.visible[1].view.predecessor["commitSequence"] = json!("9"),
            3 => {
                after.tracking.pop();
            }
            4 => {
                before.visible.pop();
            }
            5 => before.tracking[0].entries[1].0 = json!("historical"),
            6 => after.visible[0].entries[0].0 = json!("dependent"),
            7 => {
                after.tracking[0].entries.remove(1);
                after.tracking[1].offset -= 1;
            }
            _ => after.visible[0].entries[0].1.clear(),
        }
        assert!(
            binding
                .check_snapshots(Publication, &before, &after, &mut Budget::new())
                .is_none(),
            "case {case}"
        );
    }
}

#[test]
fn matching_ranges_cannot_substitute_the_producer() {
    let (binding, mut before, mut after) = fixture();
    for frame in [&mut before, &mut after] {
        frame.visible[0].entries[0].0 = json!("substitute");
        frame.tracking[0].entries[2].0 = json!("substitute");
    }
    assert!(binding
        .check_snapshots(Publication, &before, &after, &mut Budget::new())
        .is_none());
}

#[test]
fn final_end_probe_and_visible_bytes_share_the_original_allowance() {
    let (binding, before, after) = fixture();
    // Two generation observations plus four ranges of three entries,
    // each with a page and an independent end probe.
    for remaining in [21, 22] {
        let mut budget = Budget::new();
        for _ in remaining..4096 {
            budget.observe().unwrap();
        }
        assert_eq!(
            binding
                .check_snapshots(Publication, &before, &after, &mut budget)
                .is_some(),
            remaining == 22
        );
    }
    let mut budget = Budget::new();
    budget.charge(16 * 1024 * 1024 - 100).unwrap();
    assert!(binding
        .check_snapshots(Publication, &before, &after, &mut budget)
        .is_none());
}
