use super::*;

impl Fixture {
    pub(super) fn collect(&self, trial: &mut Trial) -> Collection {
        trial.collect(&self.binding, self.binding.parent).unwrap()
    }

    pub(super) fn coordination(&self, version: u32, outcome: &str, summary: &str) -> Value {
        let task = json!({
            "workspaceId":"workspace", "runId":self.run_id, "planId":"plan",
            "planRevision":self.binding.plan.revision, "taskId":"challenge"
        });
        json!({
            "schemaVersion":1, "task":task,
            "reservation":{
                "task":task, "reservationId":"reservation-1",
                "reservationDigest":hex::encode(self.child.assignment.attempt.reservation.0)
            },
            "childSessionId":self.child_id, "expectedTaskVersion":version,
            "outcome":outcome, "summary":summary
        })
    }

    pub(super) fn completion(&self, read: &Collection) -> Vec<u8> {
        canonical(&self.coordination(
            read.snapshot().task_version().unwrap(),
            "completed",
            std::str::from_utf8(read.answer().unwrap()).unwrap(),
        ))
        .unwrap()
    }

    pub(super) fn returning<'a>(
        &'a self,
        read: Option<&'a Collection>,
        request: &'a [u8],
    ) -> ParentResult<'a> {
        ParentResult {
            current: &self.binding,
            parent: self.binding.parent,
            now: Duration::ZERO,
            read,
            request,
        }
    }
}

pub(super) fn deny_result(trial: &mut Trial, result: ParentResult<'_>) -> Refusal {
    let before = trial.run.state.clone();
    let reason = trial.coordinate(result).unwrap_err();
    assert_eq!(trial.run.state, before);
    reason
}

#[test]
fn metadata_and_an_answer_digest_cannot_stand_in_for_the_parents_returned_value() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    trial
        .submit(f.submission(&f.bytes(7)), Some(f.open()))
        .unwrap();
    trial.apply(f.ready(), None).unwrap();
    let snapshot = f.snapshot(&mut trial);
    let projection = f.projected_result(&snapshot, snapshot.report().unwrap());
    assert_eq!(
        deny_step(&mut trial, projection, None),
        Refusal::Unauthorized
    );
    assert!(trial.run.state.result.is_none());
    assert!(matches!(
        trial.parent_events(&f.binding, f.binding.parent).wait(
            snapshot.cursor(),
            Duration::ZERO,
            0
        ),
        Ok(events::Reply::NoChange)
    ));
}

fn published(f: &Fixture) -> Trial {
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    trial
        .submit(f.submission(&f.bytes(7)), Some(f.open()))
        .unwrap();
    trial
}

fn ready(f: &Fixture) -> (Trial, Collection) {
    let mut trial = published(f);
    trial.apply(f.ready(), None).unwrap();
    let read = f.collect(&mut trial);
    (trial, read)
}

#[test]
fn original_parent_must_read_from_this_owner_even_with_identical_labels_and_counters() {
    let f = Fixture::fresh();
    let (mut trial, read) = ready(&f);
    let (_, elsewhere) = ready(&f);
    let bytes = f.completion(&read);
    let other = Runtime {
        generation: id(56),
        ..f.binding.parent
    };
    assert!(matches!(
        trial.collect(&f.binding, other),
        Err(Refusal::Unauthorized)
    ));
    for attempt in [
        f.returning(None, &bytes),
        f.returning(Some(&elsewhere), &bytes),
        f.returning(Some(&elsewhere), b"unrelated"),
        ParentResult {
            parent: other,
            ..f.returning(Some(&read), &bytes)
        },
    ] {
        assert_eq!(deny_result(&mut trial, attempt), Refusal::Unauthorized);
    }
    let receipt = trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    assert!(trial.collect(&f.binding, f.binding.parent).is_err());
    for attempt in [
        f.returning(Some(&elsewhere), b"changed"),
        f.returning(Some(&elsewhere), &bytes),
        ParentResult {
            parent: other,
            ..f.returning(None, &bytes)
        },
    ] {
        assert_eq!(deny_result(&mut trial, attempt), Refusal::Unauthorized);
    }
    assert_eq!(trial.coordinate(f.returning(None, &bytes)), Ok(receipt));
}

#[test]
fn ordinary_exit_can_supply_readiness_and_retire_the_child_without_losing_the_answer() {
    let f = Fixture::fresh();
    let mut trial = published(&f);
    fs::remove_file(f.file()).unwrap();
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    assert!(!trial.run.state.occupied());
    assert!(matches!(trial.source, Source::Closed));
    deny_report(&mut trial, f.submission(&f.bytes(7)), None);
    let read = f.collect(&mut trial);
    assert!(read.snapshot().ready());
    assert!(read.answer().unwrap() == &f.line[..32]);
    let receipt = trial
        .coordinate(f.returning(Some(&read), &f.completion(&read)))
        .unwrap();
    assert_eq!(receipt.phase, Phase::Synthesizing);
}

#[test]
fn exact_retry_recovers_the_original_decision_only_and_never_republishes() {
    let f = Fixture::fresh();
    let (mut trial, read) = ready(&f);
    let bytes = f.completion(&read);
    let receipt = trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    let report = read.snapshot().report().unwrap();
    assert!(trial.run.state.occupied());
    trial
        .apply(
            f.event(
                Evidence::Parent(f.binding.parent, Duration::ZERO),
                Action::Synthesize {
                    expected_run: receipt.versions.run,
                    input: report.input,
                    head: report.head,
                    summary: id(26),
                },
            ),
            None,
        )
        .unwrap();
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    let after = f.snapshot(&mut trial);
    let installed = trial.run.state.clone();
    for evidence in [None, Some(&read)] {
        assert_eq!(trial.coordinate(f.returning(evidence, &bytes)), Ok(receipt));
        assert_eq!(trial.run.state, installed);
    }
    let mut changed: Value = serde_json::from_slice(&bytes).unwrap();
    changed["expectedTaskVersion"] = json!(after.task_version().unwrap());
    for request in [
        canonical(&changed).unwrap(),
        [bytes.as_slice(), b" "].concat(),
    ] {
        assert_eq!(
            deny_result(&mut trial, f.returning(None, &request)),
            Refusal::Conflict
        );
    }
    assert!(matches!(
        trial
            .parent_events(&f.binding, f.binding.parent)
            .wait(after.cursor(), Duration::ZERO, 0),
        Ok(events::Reply::NoChange)
    ));
    let close = f.main(Review {
        context: id(27),
        expected_run: installed.versions.run,
        input: report.input,
        target: Target::FinishResearch(id(26)),
    });
    assert_eq!(trial.apply(close, None).unwrap().phase, Phase::Complete);
    assert_eq!(
        deny_result(&mut trial, f.returning(None, &bytes)),
        Refusal::Unauthorized
    );
}

#[test]
fn the_parent_cannot_select_a_different_task_reservation_or_child() {
    let f = Fixture::fresh();
    for (path, replacement) in [
        ("/task/workspaceId", json!("elsewhere")),
        ("/task/runId", json!("other")),
        ("/task/planId", json!("replanned")),
        ("/task/planRevision", json!(2)),
        ("/task/taskId", json!("another")),
        ("/reservation/task/taskId", json!("split")),
        ("/reservation/reservationId", json!("reservation-2")),
        (
            "/reservation/reservationDigest",
            json!(hex::encode(digest(b"reservation-1").0)),
        ),
        ("/childSessionId", json!("reassigned")),
    ] {
        let (mut trial, read) = ready(&f);
        let mut request: Value = serde_json::from_slice(&f.completion(&read)).unwrap();
        *request.pointer_mut(path).unwrap() = replacement;
        if path.starts_with("/task/") {
            request["reservation"]["task"] = request["task"].clone();
        }
        let bytes = canonical(&request).unwrap();
        assert_eq!(
            deny_result(&mut trial, f.returning(Some(&read), &bytes)),
            Refusal::Unauthorized,
            "{path}"
        );
    }
}

#[test]
fn only_closed_canonical_requests_with_valid_versions_and_bounded_summaries_are_admitted() {
    let f = Fixture::fresh();
    let request = f.coordination(8, "failed", "unavailable");
    let valid = canonical(&request).unwrap();
    let mut invalid = vec![
        [b"{\"schemaVersion\":1,".as_slice(), &valid[1..]].concat(),
        [valid.as_slice(), b"\n"].concat(),
        vec![b'x'; 16 * 1024 + 1],
        vec![0xff],
    ];
    for (field, value) in [
        ("extra", json!(true)),
        ("schemaVersion", json!(2)),
        ("expectedTaskVersion", json!(0)),
        ("expectedTaskVersion", json!(COUNTER_MAX + 1)),
        ("expectedTaskVersion", json!("8")),
        ("outcome", json!("complete")),
        ("summary", json!("")),
        ("summary", json!("é".repeat(1024) + "x")),
    ] {
        let mut changed = request.clone();
        changed[field] = value;
        invalid.push(canonical(&changed).unwrap());
    }
    for target in ["task", "reservation"] {
        let mut changed = request.clone();
        changed[target]["extra"] = json!(true);
        invalid.push(canonical(&changed).unwrap());
    }
    for bytes in invalid {
        let (mut trial, read) = ready(&f);
        assert_eq!(
            deny_result(&mut trial, f.returning(Some(&read), &bytes)),
            Refusal::Unauthorized
        );
    }
    let (mut trial, read) = ready(&f);
    let boundary = canonical(&f.coordination(8, "failed", &"é".repeat(1024))).unwrap();
    let result = trial
        .coordinate(f.returning(Some(&read), &boundary))
        .unwrap();
    assert_eq!(result.phase, Phase::Blocked);
    assert!(trial.run.state.occupied());
    assert!(!trial.run.state.has_grant(f.approval));
    assert_eq!(trial.coordinate(f.returning(None, &boundary)), Ok(result));
}

#[test]
fn a_parent_request_window_charges_invalid_bytes_and_retries_but_preserves_other_operations() {
    let f = Fixture::fresh();
    let (mut trial, read) = ready(&f);
    let bytes = f.completion(&read);
    let timed = |time| ParentResult {
        now: Duration::from_secs(time),
        ..f.returning(Some(&read), &bytes)
    };
    for _ in 0..10 {
        assert_eq!(
            deny_result(
                &mut trial,
                ParentResult {
                    parent: Runtime {
                        session: id(90),
                        ..f.binding.parent
                    },
                    ..timed(0)
                }
            ),
            Refusal::Unauthorized
        );
    }
    // The proposal already spent one of this parent's ten admissions.
    for _ in 0..9 {
        assert_eq!(
            deny_result(&mut trial, f.returning(Some(&read), b"{")),
            Refusal::Unauthorized
        );
    }
    assert_eq!(deny_result(&mut trial, timed(59)), Refusal::RateLimited);
    assert!(matches!(
        trial.parent_events(&f.binding, f.binding.parent).wait(
            read.snapshot().cursor(),
            Duration::ZERO,
            0
        ),
        Ok(events::Reply::NoChange)
    ));
    assert!(f.collect(&mut trial).answer().is_some());
    trial.submit(f.submission(&f.bytes(7)), None).unwrap();
    let receipt = trial.coordinate(timed(60)).unwrap();
    for _ in 0..9 {
        assert_eq!(trial.coordinate(timed(60)), Ok(receipt));
    }
    assert_eq!(deny_result(&mut trial, timed(119)), Refusal::RateLimited);
    assert_eq!(deny_result(&mut trial, timed(59)), Refusal::Stale);
    let cancel = f.main(Review {
        context: id(32),
        expected_run: receipt.versions.run,
        input: id(24),
        target: Target::Cancel(id(31)),
    });
    assert_eq!(trial.apply(cancel, None).unwrap().phase, Phase::Cancelled);
    assert_eq!(deny_result(&mut trial, timed(120)), Refusal::Unauthorized);
}

#[test]
fn loss_or_cancellation_retires_pending_answers_and_accepted_receipts() {
    use super::super::collection::Record;

    let f = Fixture::fresh();
    for accepted in [false, true] {
        let cancel = f.main(Review {
            context: id(30),
            expected_run: if accepted { 13 } else { 12 },
            input: id(24),
            target: Target::Cancel(id(31)),
        });
        for control in [
            Some(f.event(Evidence::Owner, Action::ParentLost(f.binding.parent))),
            Some(f.event(Evidence::Owner, Action::WorkspaceLost)),
            Some(cancel),
            None,
        ] {
            let (mut trial, read) = ready(&f);
            let bytes = f.completion(&read);
            if accepted {
                trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
            }
            if let Some(action) = control {
                trial.apply(action, None).unwrap();
            } else {
                let changed = Binding {
                    lease: id(80),
                    ..f.binding
                };
                assert!(trial.collect(&changed, f.binding.parent).is_err());
            }
            assert!(matches!(trial.parent_record, Record::Revoked));
            assert!(trial.collect(&f.binding, f.binding.parent).is_err());
            assert_eq!(
                deny_result(&mut trial, f.returning(Some(&read), &bytes)),
                Refusal::Unauthorized
            );
            assert!(trial.run.state.occupied());
        }
    }
}

#[test]
fn the_original_bytes_and_the_recorded_fingerprint_are_both_required_for_retry() {
    use super::super::collection::Record;

    let f = Fixture::fresh();
    let (mut trial, read) = ready(&f);
    let bytes = f.completion(&read);
    trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    trial.parent_record = Record::Waiting;
    assert_eq!(
        deny_result(&mut trial, f.returning(None, &bytes)),
        Refusal::Conflict
    );
    trial.parent_record = Record::Receipt(bytes.clone().into());
    trial.run.state.result.as_mut().unwrap().request.request = id(55);
    assert_eq!(
        deny_result(&mut trial, f.returning(None, &bytes)),
        Refusal::Conflict
    );
}
