use super::*;

fn after_read(f: &Fixture) -> Trial {
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    trial
}

#[test]
fn the_textual_reservation_id_cannot_stand_in_for_its_source_digest() {
    let f = Fixture::fresh();
    let mut trial = f.after(3);
    let original = f.launch()[3];
    let replaced = Event {
        action: Action::Reserve {
            expected_run: 4,
            reservation: digest(b"reservation-1"),
            child_session: f.child.assignment.attempt.child_session,
            occupied: 0,
        },
        ..original
    };
    assert_eq!(deny_step(&mut trial, replaced, None), Refusal::Unauthorized);
    assert!(!trial.run.state.occupied());
    trial.apply(original, None).unwrap();
    assert!(trial.run.state.occupied());
}

#[test]
fn a_changed_binding_seen_by_read_retires_the_replay_proof() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let bytes = f.bytes(7);
    trial.submit(f.submission(&bytes), Some(f.open())).unwrap();
    let changed = Binding {
        lease: id(29),
        ..f.binding
    };
    let root = f.open();
    deny_read(
        &mut trial,
        ReadAdmission {
            current: &changed,
            ..f.admission(&root)
        },
    );
    deny_report(&mut trial, f.submission(&bytes), None);
}

#[test]
fn replay_requires_the_stored_fingerprint_as_well_as_the_bytes() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let bytes = f.bytes(7);
    let submission = f.submission(&bytes);
    trial.submit(submission, Some(f.open())).unwrap();
    trial.run.state.report.as_mut().unwrap().request.request = id(99);
    assert_eq!(deny_report(&mut trial, submission, None), Refusal::Conflict);
}

#[test]
fn retry_rejects_another_childs_receipt_in_either_readiness_order() {
    let other = Fixture::fresh();
    let foreign = first_receipt(
        &mut after_read(&other),
        other.submission(&other.bytes(7)),
        other.open(),
    );
    for ready_first in [false, true] {
        let f = Fixture::fresh();
        let mut trial = after_read(&f);
        let bytes = f.bytes(if ready_first { 8 } else { 7 });
        let submission = f.submission(&bytes);
        if ready_first {
            trial.apply(f.ready(), None).unwrap();
        }
        let original = first_receipt(&mut trial, submission, f.open());
        if !ready_first {
            trial.apply(f.ready(), None).unwrap();
        }
        fs::remove_file(f.file()).unwrap();
        expect_replay(&mut trial, submission, &original);
        assert!(foreign != original);
        // Even an unchanged head cannot authorize extra fields in the reply.
        let mut extended: Value = serde_json::from_slice(&original).unwrap();
        extended["answer"] = json!(std::str::from_utf8(&f.line[..32]).unwrap());
        for swapped in [&foreign, &canonical(&extended).unwrap()] {
            let Source::Accepted { receipt, .. } = &mut trial.source else {
                panic!("missing accepted receipt");
            };
            *receipt = swapped.as_slice().into();
            assert_eq!(deny_report(&mut trial, submission, None), Refusal::Conflict);
        }
    }
}

#[test]
fn retry_checks_the_original_task_head_and_answer_against_the_accepted_request() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let bytes = f.bytes(7);
    let submission = f.submission(&bytes);
    first_receipt(&mut trial, submission, f.open());
    trial.apply(f.ready(), None).unwrap();
    let original = trial.run.state.report.unwrap().request;
    for changed in [
        Report {
            expected_task: 8,
            ..original
        },
        Report {
            head: id(61),
            ..original
        },
        Report {
            value: id(62),
            ..original
        },
    ] {
        trial.run.state.report.as_mut().unwrap().request = changed;
        assert_eq!(deny_report(&mut trial, submission, None), Refusal::Conflict);
    }
}

fn rejects_resealed(f: &Fixture, mutate: impl FnOnce(&mut Value)) {
    let mut trial = after_read(f);
    let mut request = f.request(7);
    mutate(&mut request);
    seal(&mut request);
    let bytes = canonical(&request).unwrap();
    assert_eq!(
        deny_report(&mut trial, f.submission(&bytes), Some(f.open())),
        Refusal::Unauthorized
    );
    // A malformed request was never admitted as the first answer.
    trial
        .submit(f.submission(&f.bytes(7)), Some(f.open()))
        .unwrap();
}

#[test]
fn a_report_id_cannot_echo_the_file_answer_into_the_receipt() {
    let f = Fixture::fresh();
    let answer = std::str::from_utf8(&f.line[..32]).unwrap();
    for label in [
        answer.to_owned(),
        format!("report-{}-1", answer.to_ascii_uppercase()),
    ] {
        rejects_resealed(&f, |r| r["report"]["reportId"] = json!(label));
    }
}

#[test]
fn consistent_stream_and_descriptor_cannot_choose_the_assignment() {
    let f = Fixture::fresh();
    for field in [
        "workspaceId",
        "runId",
        "planId",
        "planRevision",
        "taskId",
        "reservationId",
        "childSessionId",
        "configurationDigest",
    ] {
        rejects_resealed(&f, |r| {
            let other = match field {
                "planRevision" => json!(2),
                "configurationDigest" => json!("a".repeat(64)),
                _ => json!("other"),
            };
            if field != "workspaceId" {
                r["report"][field] = other.clone();
            }
            r["stream"][field] = other;
        });
    }
    for field in ["sidecarGeneration", "launchGeneration"] {
        rejects_resealed(&f, |r| r["report"][field] = json!("a".repeat(64)));
    }
    rejects_resealed(&f, |r| r["report"]["author"]["kind"] = json!("user"));
    rejects_resealed(&f, |r| r["report"]["reportVersion"] = json!(2));
    rejects_resealed(&f, |r| r["report"]["taskId"] = json!("foreign"));
}

#[test]
fn established_answer_requires_the_reviewed_question_and_exact_file_reference() {
    let f = Fixture::fresh();
    rejects_resealed(&f, |r| {
        r["report"]["questionIds"] = json!(["other"]);
        r["report"]["findings"][0]["questionIds"] = json!(["other"]);
    });
    rejects_resealed(&f, |r| {
        r["report"]["evidenceReferences"][0]["id"] = json!("different");
        r["report"]["findings"][0]["evidenceReferenceIds"] = json!(["different"]);
    });
    for (field, value) in [
        ("path", json!("other.txt")),
        ("revision", json!("fixture-next")),
        ("location", json!("bytes:0-32")),
        ("excerptDigest", json!(hex::encode(digest(&f.line[..32]).0))),
    ] {
        rejects_resealed(&f, |r| r["report"]["evidenceReferences"][0][field] = value);
    }
    rejects_resealed(&f, |r| {
        r["report"]["findings"][0]["classification"] = json!("inferred")
    });
    rejects_resealed(&f, |r| {
        r["report"]["findings"][0]["evidenceReferenceIds"] = json!([])
    });
    rejects_resealed(&f, |r| r["report"]["findings"] = json!([]));
    rejects_resealed(&f, |r| {
        let finding = r["report"]["findings"][0].clone();
        r["report"]["findings"]
            .as_array_mut()
            .unwrap()
            .push(finding);
    });
}

#[test]
fn only_the_closed_canonical_first_request_is_admitted() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let valid = f.bytes(7);
    let mut duplicate = br#"{"schemaVersion":1,"#.to_vec();
    duplicate.extend_from_slice(&valid[1..]);
    let mut padded = valid.clone();
    padded.push(b'\n');
    let mut forged = f.request(7);
    forged["report"]["contentDigest"] = json!("f".repeat(64));
    for bytes in [duplicate, padded, canonical(&forged).unwrap()] {
        assert_eq!(
            deny_report(&mut trial, f.submission(&bytes), Some(f.open())),
            Refusal::Unauthorized
        );
    }
    for (key, value) in [
        ("operation", json!("correctResearchReport")),
        ("expectedRunVersion", json!(10)),
        ("expectedReportHead", json!({})),
        ("schemaVersion", json!(2)),
        ("extra", json!(null)),
    ] {
        let mut request = f.request(7);
        request[key] = value;
        let bytes = canonical(&request).unwrap();
        assert_eq!(
            deny_report(&mut trial, f.submission(&bytes), Some(f.open())),
            Refusal::Unauthorized
        );
    }
    let mut missing = f.request(7);
    missing
        .as_object_mut()
        .unwrap()
        .remove("expectedReportHead");
    let bytes = canonical(&missing).unwrap();
    assert_eq!(
        deny_report(&mut trial, f.submission(&bytes), Some(f.open())),
        Refusal::Unauthorized
    );
    trial.submit(f.submission(&valid), Some(f.open())).unwrap();
}

#[test]
fn the_size_limit_covers_the_whole_request_not_just_the_descriptor() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let report_id = "r".repeat(128);
    let padded = |size: usize| {
        let mut request = f.request(7);
        request["report"]["reportId"] = json!(report_id);
        request["report"]["limitations"] = json!(vec![""; 16]);
        let remaining = size - canonical(&request).unwrap().len();
        for i in 0..16 {
            let n = remaining / 16 + usize::from(i < remaining % 16);
            assert!((1..=2048).contains(&n));
            request["report"]["limitations"][i] = json!("x".repeat(n));
        }
        seal(&mut request);
        assert!(canonical(&request["report"]).unwrap().len() < 32768);
        let bytes = canonical(&request).unwrap();
        assert_eq!(bytes.len(), size);
        bytes
    };
    let too_large = padded(32769);
    assert_eq!(
        deny_report(&mut trial, f.submission(&too_large), Some(f.open())),
        Refusal::Unauthorized
    );
    let largest = padded(32768);
    let receipt = first_receipt(&mut trial, f.submission(&largest), f.open());
    // A maximum-width v1 head is independent of the rest of the 32 KiB request.
    assert_eq!(receipt.len(), 279);
    let body: Value = serde_json::from_slice(&receipt).unwrap();
    assert!(body["acceptedHead"]["reportId"] == report_id);
    expect_replay(&mut trial, f.submission(&largest), &receipt);
}

#[test]
fn malformed_and_duplicate_requests_share_the_authenticated_child_limit() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let bytes = f.bytes(7);
    let request = f.submission(&bytes);
    let mut foreign = request;
    foreign.child.generation = id(30);
    for _ in 0..10 {
        assert_eq!(
            deny_report(&mut trial, foreign, None),
            Refusal::Unauthorized
        );
        assert_eq!(
            deny_report(&mut trial, f.submission(b"{"), None),
            Refusal::Unauthorized
        );
    }
    assert_eq!(deny_report(&mut trial, request, None), Refusal::RateLimited);
    let current = Submission {
        now: Duration::from_secs(60),
        ..request
    };
    let receipt = first_receipt(&mut trial, current, f.open());
    let accepted = trial.run.state.clone();
    for _ in 1..10 {
        expect_replay(&mut trial, current, &receipt);
    }
    assert_eq!(deny_report(&mut trial, current, None), Refusal::RateLimited);
    let later = Submission {
        now: Duration::from_secs(120),
        ..current
    };
    expect_replay(&mut trial, later, &receipt);
    assert_eq!(trial.run.state, accepted);
}

#[test]
fn a_fingerprint_cannot_replace_missing_or_different_request_bytes() {
    let f = Fixture::fresh();
    let mut trial = after_read(&f);
    let bytes = f.bytes(7);
    let request = f.submission(&bytes);
    trial.submit(request, Some(f.open())).unwrap();
    assert_eq!(
        deny_report(
            &mut trial,
            Submission {
                input: id(33),
                ..request
            },
            None
        ),
        Refusal::Conflict
    );
    let Source::Accepted { request: saved, .. } = &mut trial.source else {
        panic!("missing accepted request");
    };
    *saved = f.bytes(8).into();
    assert_eq!(deny_report(&mut trial, request, None), Refusal::Conflict);
    trial.source = Source::Closed;
    assert_eq!(deny_report(&mut trial, request, None), Refusal::Conflict);
}

#[test]
fn loss_or_cancellation_discards_the_original_bytes_and_prevents_replay() {
    let f = Fixture::fresh();
    let bytes = f.bytes(7);
    let submission = f.submission(&bytes);
    let cancel = f.main(Review {
        context: id(30),
        expected_run: 11,
        input: submission.input,
        target: Target::Cancel(id(31)),
    });
    for event in [
        f.event(Evidence::Owner, Action::WorkspaceLost),
        f.event(Evidence::Owner, Action::Ended(f.child)),
        cancel,
    ] {
        let mut trial = after_read(&f);
        trial.submit(submission, Some(f.open())).unwrap();
        trial.apply(event, None).unwrap();
        assert!(matches!(trial.source, Source::Closed));
        assert_eq!(
            deny_report(&mut trial, submission, None),
            Refusal::Unauthorized
        );
    }
}

#[test]
fn accepts_the_offline_javascript_trace_through_reviewed_research_finish() {
    // Only this cross-language vector has a fixed, public synthetic answer.
    let mut f = Fixture::fresh();
    f.line = *b"0123456789abcdef0123456789abcdef\n";
    fs::write(f.file(), f.line).unwrap();
    f.run_id = "run".into();
    f.child_id = "child-1".into();
    f.binding.run = digest(f.run_id.as_bytes());
    f.binding.sidecar = digest(b"sidecar");
    f.parent_id = "parent-1".into();
    f.binding.parent.session = digest(f.parent_id.as_bytes());
    f.binding.parent.generation = digest(b"parent-launch");
    f.binding.plan.definition = digest(b"plan-definition");
    f.child.assignment.attempt.child_session = digest(f.child_id.as_bytes());
    f.child.generation = digest(b"launch-1");
    f.child.assignment.attempt.reservation = digest(b"reservation-source-1");
    let config = json!({"root":"fixture","digest":hex::encode(digest(&f.line).0)});
    f.binding.plan.configuration = digest(&canonical(&config).unwrap());

    let mut trial = after_read(&f);
    let bytes =
        include_str!("../../../../../../../docs/validation/fixtures/research-file-request.json")
            .lines()
            .next()
            .unwrap()
            .as_bytes();
    assert!(bytes == f.bytes(7));
    let receipt = first_receipt(&mut trial, f.submission(bytes), f.open());
    let expected =
        include_str!("../../../../../../../docs/validation/fixtures/research-file-receipt.json")
            .lines()
            .next()
            .unwrap()
            .as_bytes();
    assert!(receipt == expected);
    let report = f.snapshot(&mut trial).report().copied().unwrap();
    assert_eq!(
        hex::encode(report.request.0),
        "28d2c6c84da105827f423d5bff0801c9b98748e650b1e350fc6fafb9a9d2523a"
    );
    assert_eq!(report.value, digest(&f.line[..32]));

    trial.apply(f.ready(), None).unwrap();
    expect_replay(&mut trial, f.submission(bytes), expected);
    let read = f.collect(&mut trial);
    let returned =
        include_str!("../../../../../../../docs/validation/fixtures/research-file-result.json")
            .lines()
            .next()
            .unwrap()
            .as_bytes();
    assert!(returned == f.completion(&read));
    let result = trial
        .coordinate(f.returning(Some(&read), returned))
        .unwrap();
    assert_eq!(result.versions.task, Some(9));
    assert_eq!(
        hex::encode(trial.run.state.result.unwrap().request.request.0),
        "92b7ee6f605c8d2525f724a1198ee36c66c4dbee8c0e47bad42736312934e6e6"
    );

    let completion: Value = serde_json::from_str(include_str!(
        "../../../../../../../docs/validation/fixtures/research-file-completion.json"
    ))
    .unwrap();
    let publication = &completion["publication"];
    assert!(publication == &f.summary(&mut trial));
    let summarized = f.publish_summary(&mut trial, publication).unwrap();
    assert_eq!(summarized.versions.run, 14);
    let (action, finish) = f.closing(&mut trial, publication, "research-only");
    assert!(finish == completion["finish"]);
    let bytes = canonical(&completion["finish"]).unwrap();
    let shown = trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .unwrap();
    assert_eq!(
        trial
            .finish(&f.binding, &f.binding, &shown, &bytes)
            .unwrap()
            .phase,
        Phase::Complete
    );
}
