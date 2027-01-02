//! Check the outcome of the actual transaction in an isolated SQLite fixture.
//! A second connection supplies H. No caller selects a successor for a read.
use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::first_report_codec::publication::settlement::{Finish, Observation, SettledAttempt};

fn exercise(
    e: &Example,
    owner: &mut Connection,
    reference: &mut Connection,
    stage: impl FnOnce(&Connection) -> Finish,
    budget: &mut Budget,
    check: impl FnOnce(&mut SettledAttempt<'_, '_>),
) -> Option<()> {
    e.with_publication(|p, local| {
        let mut settled = with_submission(|child| {
            SettledAttempt::in_memory(owner, reference, &p, local, child, stage, budget)
        })?;
        check(&mut settled);
        Some(())
    })
}

fn with_owner(finish: Finish, check: impl FnOnce(&mut SettledAttempt<'_, '_>)) {
    let e = example(vec![], |_| {});
    let mut owner = snapshot(&e);
    let mut reference = snapshot(&e);
    exercise(
        &e,
        &mut owner,
        &mut reference,
        |writer| {
            stored::stage(writer, &e);
            finish
        },
        &mut Budget::new(),
        check,
    )
    .unwrap();
    assert!(owner.is_autocommit());
    assert!(reference.is_autocommit());
}

fn read(
    e: &Example,
    settled: &mut SettledAttempt<'_, '_>,
    budget: &mut Budget,
) -> Option<Observation> {
    e.with_publication(|p, local| settled.read(&p, local, budget))
}

#[test]
fn committed_report_survives_fresh_reads_after_parent_changes() {
    with_owner(Finish::Commit, |settled| {
        let mut e = example(vec![], |_| {});
        let expected = &vectors().1["registryComponents"];
        for revision in 0..=2 {
            if revision != 0 {
                retained::assess(&mut e, settled.fixture_owner(), |_| {});
            }
            let changes = settled.fixture_owner().total_changes();
            for _ in 0..2 {
                let Some(Observation::Retained(binding)) = read(&e, settled, &mut Budget::new())
                else {
                    panic!("missing original receipt after {revision} assessments");
                };
                assert_eq!(binding.request, canonical(&expected["request"]).unwrap());
                assert_eq!(
                    binding.response,
                    canonical(&expected["receiptRow"]["value"]["response"]).unwrap()
                );
                let db = settled.fixture_owner();
                assert!(db.is_autocommit());
                assert_eq!(db.total_changes(), changes);
                let head: Vec<u8> = db
                    .query_row("SELECT latest FROM main.store_header", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(head, canonical(&e.local.view.predecessor).unwrap());
            }
        }
    });
}

#[test]
fn rollback_requires_all_of_h_even_if_a_later_write_matches_the_request() {
    with_owner(Finish::Rollback, |settled| {
        let e = example(vec![], |_| {});
        for _ in 0..2 {
            assert!(matches!(
                read(&e, settled, &mut Budget::new()),
                Some(Observation::Prior)
            ));
        }
        let later = settled.fixture_owner().unchecked_transaction().unwrap();
        stored::stage(&later, &e);
        later.commit().unwrap();
        assert!(read(&e, settled, &mut Budget::new()).is_none());
    });
}

#[test]
fn no_fallback_when_the_committed_receipt_or_original_proof_is_missing() {
    for sql in [
        "DELETE FROM main.report_receipts".to_owned(),
        format!("DELETE FROM main.commit_proof WHERE sequence={PUBLISH}"),
    ] {
        with_owner(Finish::Commit, |settled| {
            let mut e = example(vec![], |_| {});
            retained::assess(&mut e, settled.fixture_owner(), |_| {});
            assert!(matches!(
                read(&e, settled, &mut Budget::new()),
                Some(Observation::Retained(_))
            ));
            assert_eq!(settled.fixture_owner().execute(&sql, []).unwrap(), 1);
            assert!(read(&e, settled, &mut Budget::new()).is_none());
        });
    }
}

#[test]
fn preexisting_mismatch_stops_the_writer_before_staging() {
    let e = example(vec![], |_| {});
    let other = example(origins::other_run(), |_| {});
    for case in [
        "extra owner proof",
        "extra reference proof",
        "epoch",
        "isolation",
        "preparation",
    ] {
        let mut owner = snapshot(&e);
        let mut reference = snapshot(&e);
        match case {
            "extra owner proof" => stored::extra_proof(&owner, "other"),
            "extra reference proof" => stored::extra_proof(&reference, "other"),
            "epoch" => owner
                .execute_batch("UPDATE main.store_header SET storage_epoch='other'")
                .unwrap(),
            "isolation" => owner.pragma_update(None, "read_uncommitted", true).unwrap(),
            "preparation" => {
                owner = snapshot(&other);
                reference = snapshot(&other);
            }
            _ => unreachable!(),
        }
        let changes = owner.total_changes();
        let candidate = if case == "preparation" { &other } else { &e };
        assert!(exercise(
            candidate,
            &mut owner,
            &mut reference,
            |_| panic!("staged despite {case}"),
            &mut Budget::new(),
            |_| unreachable!()
        )
        .is_none());
        assert_eq!(owner.total_changes(), changes);
        assert!(owner.is_autocommit());
        assert!(reference.is_autocommit());
    }
}

#[test]
fn only_the_original_transaction_can_supply_a_disposition() {
    let e = example(vec![], |_| {});
    for case in ["missing effect", "ended", "replacement"] {
        let mut owner = snapshot(&e);
        let mut reference = snapshot(&e);
        let mut staged = false;
        let result = exercise(
            &e,
            &mut owner,
            &mut reference,
            |writer| {
                staged = true;
                stored::stage(writer, &e);
                match case {
                    "missing effect" => {
                        assert_eq!(
                            writer.execute("DELETE FROM main.report_heads", []).unwrap(),
                            1
                        );
                        Finish::Commit
                    }
                    "ended" => {
                        writer.execute_batch("ROLLBACK").unwrap();
                        Finish::Rollback
                    }
                    "replacement" => {
                        writer.execute_batch("ROLLBACK; BEGIN IMMEDIATE").unwrap();
                        stored::stage(writer, &e);
                        Finish::Commit
                    }
                    _ => unreachable!(),
                }
            },
            &mut Budget::new(),
            |_| panic!("accepted {case}"),
        );
        assert!(staged && result.is_none());
        assert!(owner.is_autocommit());
        assert!(e
            .read_at(&owner.transaction().unwrap(), &mut Budget::new())
            .is_some());
    }
}

#[test]
fn a_read_cannot_use_or_end_an_existing_transaction() {
    let e = example(vec![], |_| {});
    for finish in [Finish::Commit, Finish::Rollback] {
        with_owner(finish, |settled| {
            for begin in ["BEGIN", "BEGIN IMMEDIATE"] {
                settled.fixture_owner().execute_batch(begin).unwrap();
                assert!(read(&e, settled, &mut Budget::new()).is_none());
                assert!(!settled.fixture_owner().is_autocommit());
                settled.fixture_owner().execute_batch("ROLLBACK").unwrap();
            }
            settled
                .fixture_owner()
                .pragma_update(None, "read_uncommitted", true)
                .unwrap();
            assert!(read(&e, settled, &mut Budget::new()).is_none());
            assert!(settled.fixture_owner().is_autocommit());
            settled
                .fixture_owner()
                .pragma_update(None, "read_uncommitted", false)
                .unwrap();
            assert!(read(&e, settled, &mut Budget::new()).is_some());
        });
    }
}

#[test]
fn staging_and_each_new_read_respect_their_own_limits() {
    let e = example(vec![], |_| {});
    let commit = |budget: &mut Budget| {
        let mut owner = snapshot(&e);
        let mut reference = snapshot(&e);
        let committed = exercise(
            &e,
            &mut owner,
            &mut reference,
            |writer| {
                stored::stage(writer, &e);
                Finish::Commit
            },
            budget,
            |_| {},
        )
        .is_some();
        if !committed {
            assert!(owner.is_autocommit());
            assert!(e
                .read_at(&owner.transaction().unwrap(), &mut Budget::new())
                .is_some());
        }
        committed
    };
    let mut baseline = Budget::new();
    assert!(commit(&mut baseline));
    history::assert_limits(baseline, 0, 0, commit);
    for finish in [Finish::Commit, Finish::Rollback] {
        with_owner(finish, |settled| {
            let mut baseline = Budget::new();
            assert!(read(&e, settled, &mut baseline).is_some());
            history::assert_limits(baseline, 0, 0, |budget| read(&e, settled, budget).is_some());
            assert!(settled.fixture_owner().is_autocommit());
        });
    }
}
