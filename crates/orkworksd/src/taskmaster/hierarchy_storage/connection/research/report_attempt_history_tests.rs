//! An isolated check of either snapshot can succeed for a different
//! preparation. Preserve the original attempt across independent reads.
use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::first_report_codec::publication::CheckedSubmission;

// The original observation and its transaction are gone when check runs.
// The caller still owns the original proposal's verified input records.
fn with_attempt(check: impl FnOnce(&CheckedSubmission<'_>)) {
    let e = example(vec![], |_| {});
    e.with_publication(|p, local| {
        let original = {
            let mut db = snapshot(&e);
            let h = db.transaction().unwrap();
            let assignment = original();
            let launch = "d".repeat(64);
            let session = canonical(&current_session()).unwrap();
            let request = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
            let submission = Submission {
                source: ReportSource::fixture(&assignment, &launch, &session),
                request: &request,
            };
            p.capture_submission(&h, local, submission, &mut Budget::new())?
        };
        check(&original);
        Some(())
    })
    .unwrap();
}

fn retained_at(
    e: &Example,
    h: &Transaction<'_>,
    now: &Transaction<'_>,
    attempt: &CheckedSubmission<'_>,
    budget: &mut Budget,
) -> Option<Binding> {
    e.with_publication(|p, local| p.verify_retained_submission(h, now, local, attempt, budget))
}

fn prior_at(
    e: &Example,
    h: &Transaction<'_>,
    now: &Transaction<'_>,
    attempt: &CheckedSubmission<'_>,
    budget: &mut Budget,
) -> Option<()> {
    e.with_publication(|p, local| p.verify_unchanged_submission(h, now, local, attempt, budget))
}

#[test]
fn matching_request_and_response_cannot_substitute_another_attempt() {
    let e = example(vec![], |_| {});
    let mut prior = snapshot(&e);
    let launch = "d".repeat(64);
    let bytes = canonical(&vectors().1["registryComponents"]["request"]).unwrap();
    let expected = submit(
        &e,
        &prior.transaction().unwrap(),
        &original(),
        &launch,
        &bytes,
        &mut Budget::new(),
    )
    .unwrap();

    let mut other = example(origins::other_run(), |_| {});
    assert_ne!(
        other.local.p.member["preparationCommit"],
        e.local.p.member["preparationCommit"]
    );
    let mut before = snapshot(&other);
    let mut db = stored::published(&other);
    let h = before.transaction().unwrap();
    for later in [false, true] {
        if later {
            retained::assess(&mut other, &db, |_| {});
        }
        let current = db.transaction().unwrap();
        let historical = retained::read(&other, &h, &current, &mut Budget::new()).unwrap();
        assert_eq!(historical.request, expected.request);
        assert_eq!(historical.response, expected.response);
        with_attempt(|attempt| {
            assert!(
                retained_at(&other, &h, &current, attempt, &mut Budget::new()).is_none(),
                "accepted a different attempt, later={later}"
            );
        });
    }
}

#[test]
fn two_individually_valid_prior_views_must_still_agree() {
    let e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut current = snapshot(&e);
    let h = before.transaction().unwrap();
    let now = current.transaction().unwrap();
    with_attempt(|attempt| {
        let unchanged = || prior_at(&e, &h, &now, attempt, &mut Budget::new());
        assert!(unchanged().is_some());
        stored::extra_proof(&now, "other");
        assert!(e.read_at(&h, &mut Budget::new()).is_some());
        assert!(e.read_at(&now, &mut Budget::new()).is_some());
        assert!(unchanged().is_none(), "an earlier proof appeared");
    });
}

#[test]
fn repeated_reads_identify_the_original_attempt_and_preserve_the_current_input() {
    with_attempt(|attempt| {
        let mut e = example(vec![], |_| {});
        let mut before = snapshot(&e);
        let mut db = stored::published(&e);
        let request = &vectors().1["registryComponents"];
        for later in [false, true] {
            if later {
                retained::assess(&mut e, &db, |_| {});
            }
            let changes = (before.total_changes(), db.total_changes());
            for _ in 0..2 {
                let h = before.transaction().unwrap();
                let now = db.transaction().unwrap();
                let b = retained_at(&e, &h, &now, attempt, &mut Budget::new()).unwrap();
                assert_eq!(b.request, canonical(&request["request"]).unwrap());
                assert_eq!(
                    b.response,
                    canonical(&request["receiptRow"]["value"]["response"]).unwrap()
                );
                let header: Vec<u8> = now
                    .query_row("SELECT latest FROM main.store_header", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(header, canonical(&e.local.view.predecessor).unwrap());
                assert!(prior_at(&e, &h, &now, attempt, &mut Budget::new()).is_none());
            }
            assert_eq!(changes, (before.total_changes(), db.total_changes()));
        }
    });
}

#[test]
fn matching_headers_and_member_do_not_identify_an_earlier_direct_proof() {
    let original = example(vec![], |_| {});
    let other = with_proofs(vec![], |seq, manifest| {
        if seq == SPAWN_INTENT {
            manifest["commandKind"] = json!("other-intent");
        }
    });
    assert_ne!(original.spawn_intent, other.spawn_intent);
    assert_eq!(original.local.p.member, other.local.p.member);
    assert_eq!(original.before.predecessor, other.before.predecessor);
    assert_eq!(original.after.predecessor, other.after.predecessor);
    let mut before = snapshot(&other);
    let mut current = stored::published(&other);
    let mut prior = snapshot(&other);
    let h = before.transaction().unwrap();
    let c = current.transaction().unwrap();
    let now = prior.transaction().unwrap();
    let alternative = retained::read(&other, &h, &c, &mut Budget::new()).unwrap();
    assert!(alternative == original.read(&mut Budget::new()).unwrap());
    with_attempt(|attempt| {
        assert!(retained_at(&other, &h, &c, attempt, &mut Budget::new()).is_none());
        assert!(prior_at(&other, &h, &now, attempt, &mut Budget::new()).is_none());
    });
}

#[test]
fn even_one_publication_effect_with_an_old_link_rules_out_an_unchanged_snapshot() {
    let e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut prior = snapshot(&e);
    let published = stored::published(&e);
    let h = before.transaction().unwrap();
    let manifest: Value = serde_json::from_slice(&e.local.proofs[&PUBLISH]).unwrap();
    let changes = manifest["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 11);
    with_attempt(|attempt| {
        let unchanged = |now: &Transaction<'_>| prior_at(&e, &h, now, attempt, &mut Budget::new());
        assert!(unchanged(&prior.transaction().unwrap()).is_some());
        for change in changes {
            let table = change["table"].as_str().unwrap();
            let key = canonical(&change["key"]).unwrap();
            let raw: Vec<u8> = published
                .query_row(
                    &format!("SELECT value FROM main.{table} WHERE key=?1"),
                    [&key],
                    |row| row.get(0),
                )
                .unwrap();
            let mut value: Value = serde_json::from_slice(&raw).unwrap();
            value["lastCommit"] = e.before.predecessor.clone();
            let now = prior.transaction().unwrap();
            now.execute(&format!("DELETE FROM main.{table} WHERE key=?1"), [&key])
                .unwrap();
            insert(
                &now,
                table,
                &key,
                &canonical(&value).unwrap(),
                &e.before.predecessor,
            );
            assert!(
                unchanged(&now).is_none(),
                "accepted partial change {change}"
            );
        }
        assert!(unchanged(&prior.transaction().unwrap()).is_some());
    });
}

#[test]
fn neither_missing_evidence_nor_a_closed_view_can_establish_prior_state() {
    let mut e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut prior = snapshot(&e);
    let mut published = stored::published(&e);
    let h = before.transaction().unwrap();
    with_attempt(|attempt| {
        let unchanged = |now: &Transaction<'_>| prior_at(&e, &h, now, attempt, &mut Budget::new());
        assert!(unchanged(&h).is_none());
        for sql in [
            format!("DELETE FROM main.commit_proof WHERE sequence={ATTACH}"),
            "UPDATE main.store_header SET storage_epoch='different'".into(),
            "DELETE FROM main.quota_usage".into(),
        ] {
            let now = prior.transaction().unwrap();
            assert!(now.execute(&sql, []).unwrap() > 0);
            assert!(unchanged(&now).is_none(), "{sql}");
        }
        let now = prior.transaction().unwrap();
        assert!(unchanged(&now).is_some());
        now.execute_batch("ROLLBACK").unwrap();
        assert!(unchanged(&now).is_none());
        drop(now);
        for later in [false, true] {
            if later {
                retained::assess(&mut e, &published, |_| {});
                assert!(prior_at(
                    &e,
                    &h,
                    &prior.transaction().unwrap(),
                    attempt,
                    &mut Budget::new()
                )
                .is_none());
            }
            for sql in [
                "DELETE FROM main.report_receipts".to_owned(),
                format!("DELETE FROM main.commit_proof WHERE sequence={PUBLISH}"),
            ] {
                let current = published.transaction().unwrap();
                assert_eq!(current.execute(&sql, []).unwrap(), 1);
                assert!(retained_at(&e, &h, &current, attempt, &mut Budget::new()).is_none());
                assert!(prior_at(&e, &h, &current, attempt, &mut Budget::new()).is_none());
            }
        }
    });
}

fn assert_limits(
    mut baseline: Budget,
    extra: usize,
    observations: usize,
    check: impl Fn(&mut Budget) -> bool,
) {
    let mut exact = Budget::new();
    exact.charge(baseline.remaining_bytes() - extra).unwrap();
    for _ in 0..observations {
        baseline.observe().unwrap();
    }
    while baseline.observe().is_some() {
        exact.observe().unwrap();
    }
    let mut short = exact;
    short.observe().unwrap();
    assert!(!check(&mut short));
    let mut short = exact;
    short.charge(1).unwrap();
    assert!(!check(&mut short));
    assert!(check(&mut exact));
    assert_eq!(exact.remaining_bytes(), 0);
    assert!(exact.observe().is_none());
}

#[test]
fn original_inputs_and_both_proof_streams_share_the_read_budget() {
    let e = example(vec![], |_| {});
    let mut before = snapshot(&e);
    let mut prior = snapshot(&e);
    let mut db = stored::published(&e);
    let h = before.transaction().unwrap();
    let now = prior.transaction().unwrap();
    let c = db.transaction().unwrap();
    with_attempt(|attempt| {
        // This example has no gaps containing unrelated rows. Every proof
        // through C participates in the original submission.
        let mut baseline = Budget::new();
        let binding = retained::read(&e, &h, &c, &mut baseline).unwrap();
        let (count, bytes): (i64, i64) = c
            .query_row(
                "SELECT count(*), sum(length(sequence)+length(body)) FROM main.commit_proof",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let extra = canonical(&e.local.p.member).unwrap().len()
            + canonical(&e.before.predecessor).unwrap().len()
            + canonical(&e.after.predecessor).unwrap().len()
            + canonical(&binding.source).unwrap().len()
            + binding.response.len()
            + usize::try_from(bytes).unwrap();
        assert_limits(
            baseline,
            extra,
            1 + usize::try_from(count).unwrap(),
            |budget| retained_at(&e, &h, &c, attempt, budget).is_some(),
        );

        // One unrelated row written before H must be counted once in each
        // supplied view, even though the direct lookups skip it.
        let mut baseline = Budget::new();
        prior_at(&e, &h, &now, attempt, &mut baseline).unwrap();
        stored::extra_proof(&h, "unrelated");
        stored::extra_proof(&now, "unrelated");
        let bytes: i64 = h
            .query_row(
                "SELECT length(sequence)+length(body)+length(change_digest)
                FROM main.commit_proof WHERE sequence=?1",
                [SUBJECT_DRAFT as i64],
                |r| r.get(0),
            )
            .unwrap();
        assert_limits(baseline, 2 * usize::try_from(bytes).unwrap(), 2, |budget| {
            prior_at(&e, &h, &now, attempt, budget).is_some()
        });
    });
}
