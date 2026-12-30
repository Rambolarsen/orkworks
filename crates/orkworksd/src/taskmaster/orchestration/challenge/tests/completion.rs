use super::*;

fn completed_task(f: &Fixture) -> Trial {
    let (mut trial, read) = collection::ready(f);
    let bytes = f.completion(&read);
    trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    trial
}

#[test]
fn a_summary_identifier_cannot_replace_the_parents_synthesis() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let report = trial.run.state.report.unwrap().request;
    let invented = f.event(
        Evidence::Parent(f.binding.parent, Duration::ZERO),
        Action::Synthesize {
            expected_run: 13,
            input: report.input,
            head: report.head,
            summary: id(26),
        },
    );
    assert_eq!(deny_step(&mut trial, invented, None), Refusal::Unauthorized);
    assert!(trial.run.state.summary.is_none());
}

impl Fixture {
    pub(super) fn summary(&self, trial: &mut Trial) -> Value {
        let parent = self.binding.parent;
        let selected = trial.summary_source(&self.binding, parent).unwrap().clone();
        let read = self.snapshot(trial);
        let input = read.report().unwrap().input;
        json!({
            "schemaVersion":1, "expectedRunVersion":read.decision().versions.run,
            "summary":{
                "schemaVersion":1, "run":{"workspaceId":"workspace","runId":self.run_id}, "summaryVersion":1,
                "researchPlan":{
                    "workspaceId":"workspace", "runId":self.run_id, "planId":"plan",
                    "planRevision":self.binding.plan.revision, "planDefinitionDigest":hex::encode(self.binding.plan.definition.0)
                },
                "input":{
                    "workspaceId":"workspace", "runId":self.run_id, "preparationRevision":3,
                    "inputRevision":3, "inputDigest":hex::encode(input.0)
                },
                "producer":{
                    "workspaceId":"workspace", "runId":self.run_id, "kind":"parent",
                    "sessionId":self.parent_id, "sidecarGeneration":hex::encode(self.binding.sidecar.0),
                    "launchGeneration":hex::encode(parent.generation.0),
                    "attachmentDigest":hex::encode(self.scope().parent_attachment.0)
                },
                "findings":["The child answered the assigned question."],
                "uncertainties":[], "assignmentChoices":[], "reportReferences":[selected], "reviewReferences":[]
            }
        })
    }

    pub(super) fn publish_summary(
        &self,
        trial: &mut Trial,
        publication: &Value,
    ) -> Result<Decision, Refusal> {
        trial.synthesize(
            &self.binding,
            self.binding.parent,
            Duration::ZERO,
            &canonical(publication).unwrap(),
        )
    }

    pub(super) fn synthesize(&self, trial: &mut Trial) -> Value {
        let publication = self.summary(trial);
        self.publish_summary(trial, &publication).unwrap();
        publication
    }

    pub(super) fn closing(
        &self,
        trial: &mut Trial,
        publication: &Value,
        disposition: &str,
    ) -> (Review, Value) {
        let read = self.snapshot(trial);
        let summary = &publication["summary"];
        let id = read.summary().unwrap();
        let action = Review {
            context: digest(b"shown-finish"),
            expected_run: read.decision().versions.run,
            input: read.report().unwrap().input,
            target: Target::FinishResearch(id),
        };
        let request = json!({
            "schemaVersion":1, "kind":"finish-research", "run":summary["run"],
            "input":summary["input"], "researchPlan":summary["researchPlan"],
            "summary":{"workspaceId":"workspace","runId":self.run_id,"summaryVersion":1,"summaryDigest":hex::encode(id.0)},
            "expectedRunVersion":action.expected_run, "decisionId":"finish-1", "disposition":disposition,
            "reviewContextId":hex::encode(action.context.0), "sidecarGeneration":hex::encode(self.binding.sidecar.0)
        });
        (action, request)
    }

    pub(super) fn finish(&self, trial: &mut Trial, publication: &Value) -> Decision {
        let (action, request) = self.closing(trial, publication, "research-only");
        let bytes = canonical(&request).unwrap();
        let review = trial
            .review_finish(&self.binding, &self.binding, action, &bytes)
            .unwrap();
        assert!(review.summary() == canonical(&publication["summary"]).unwrap());
        trial
            .finish(&self.binding, &self.binding, &review, &bytes)
            .unwrap()
    }
}

#[test]
fn the_only_selected_report_and_original_parent_bind_the_first_summary() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let original = f.summary(&mut trial);
    let wrong = Runtime {
        generation: id(77),
        ..f.binding.parent
    };
    assert!(matches!(
        trial.summary_source(&f.binding, wrong),
        Err(Refusal::Unauthorized)
    ));
    let before = trial.run.state.clone();
    let submitted = canonical(&original).unwrap();
    assert_eq!(
        trial.synthesize(&f.binding, wrong, Duration::ZERO, &submitted),
        Err(Refusal::Unauthorized)
    );
    for (path, value) in [
        ("/summary/reportReferences", json!([])),
        (
            "/summary/reportReferences/0/reportIdentity/reportId",
            json!("another"),
        ),
        ("/summary/reportReferences/0/sizeBytes", json!(1)),
        (
            "/summary/reportReferences/0/contentDigest",
            json!(hex::encode(id(17).0)),
        ),
        ("/summary/reviewReferences", json!([{}])),
        (
            "/summary/producer/attachmentDigest",
            json!(hex::encode(id(28).0)),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(f.publish_summary(&mut trial, &changed).is_err(), "{path}");
        assert_eq!(trial.run.state, before);
    }
    let decision = f.publish_summary(&mut trial, &original).unwrap();
    assert_eq!(decision.versions.run, 14);
    assert_eq!(decision.versions.task, Some(9));
    assert_eq!(trial.run.state.input, before.input);
    assert!(trial.run.state.occupied());
}

#[test]
fn only_the_reviewed_finish_can_close_the_run() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let publication = f.synthesize(&mut trial);
    let (action, request) = f.closing(&mut trial, &publication, "research-only");
    assert_eq!(
        deny_step(&mut trial, f.main(action), None),
        Refusal::Unauthorized
    );
    let bytes = canonical(&request).unwrap();
    let review = trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .unwrap();
    let mut alternate = request.clone();
    alternate["disposition"] = json!("no-go");
    let different = canonical(&alternate).unwrap();
    let other = trial
        .review_finish(&f.binding, &f.binding, action, &different)
        .unwrap();
    let before = trial.run.state.clone();
    assert!(trial
        .finish(&f.binding, &f.binding, &review, &different)
        .is_err());
    assert_eq!(before, trial.run.state);
    let finished = trial
        .finish(&f.binding, &f.binding, &review, &bytes)
        .unwrap();
    assert_eq!(finished.phase, Phase::Complete);
    assert!(trial.run.state.occupied());
    assert!(matches!(trial.source, Source::Closed));
    assert!(matches!(
        trial.parent_events(&f.binding, f.binding.parent).snapshot(),
        Err(Refusal::Unauthorized)
    ));
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    assert!(!trial.run.state.occupied());
    let after = trial.run.state.clone();
    assert_eq!(
        trial.finish(&f.binding, &f.binding, &review, &bytes),
        Ok(finished)
    );
    assert_eq!(
        trial.finish(&f.binding, &f.binding, &other, &different),
        Err(Refusal::Conflict)
    );
    assert_eq!(trial.run.state, after);
}

#[test]
fn a_review_expires_on_a_new_version_or_loss_and_cannot_cross_owner_boundaries() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let publication = f.synthesize(&mut trial);
    let (action, request) = f.closing(&mut trial, &publication, "research-only");
    let bytes = canonical(&request).unwrap();
    let review = trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .unwrap();
    let mut identical = completed_task(&f);
    f.synthesize(&mut identical);
    assert_eq!(
        identical.finish(&f.binding, &f.binding, &review, &bytes),
        Err(Refusal::Unauthorized)
    );
    let wrong = Binding {
        sidecar: id(98),
        ..f.binding
    };
    assert_eq!(
        trial.finish(&f.binding, &wrong, &review, &bytes),
        Err(Refusal::Unauthorized)
    );
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    assert_eq!(
        trial.finish(&f.binding, &f.binding, &review, &bytes),
        Err(Refusal::Stale)
    );
    assert!(trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .is_err());
    let (fresh, request) = f.closing(&mut trial, &publication, "no-go");
    let fresh_bytes = canonical(&request).unwrap();
    let now = trial
        .review_finish(&f.binding, &f.binding, fresh, &fresh_bytes)
        .unwrap();
    assert!(trial
        .finish(&wrong, &f.binding, &now, &fresh_bytes)
        .is_err());
    assert!(trial
        .finish(&f.binding, &f.binding, &now, &fresh_bytes)
        .is_err());
    assert!(trial.run.state.closure.is_none());
}

#[test]
fn the_parent_may_recover_the_first_summary_by_body_before_version_cas() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    assert!(matches!(trial.source, Source::Closed));
    let mut request = f.summary(&mut trial);
    request["expectedRunVersion"] = json!(13);
    assert_eq!(f.publish_summary(&mut trial, &request), Err(Refusal::Stale));
    request["expectedRunVersion"] = json!(14);
    let receipt = f.publish_summary(&mut trial, &request).unwrap();
    let installed = trial.run.state.clone();
    request["expectedRunVersion"] = json!(1);
    assert_eq!(f.publish_summary(&mut trial, &request), Ok(receipt));
    let mut changed = request.clone();
    changed["summary"]["findings"] = json!(["different"]);
    assert_eq!(
        f.publish_summary(&mut trial, &changed),
        Err(Refusal::Conflict)
    );
    assert_eq!(trial.run.state, installed);
    assert_eq!(f.finish(&mut trial, &request).phase, Phase::Complete);
    assert_eq!(
        f.publish_summary(&mut trial, &request),
        Err(Refusal::Unauthorized)
    );
}

#[test]
fn a_missing_finish_request_cannot_be_replaced_with_an_equivalent_projection() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let publication = f.synthesize(&mut trial);
    let (action, request) = f.closing(&mut trial, &publication, "research-only");
    let bytes = canonical(&request).unwrap();
    let review = trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .unwrap();
    trial
        .finish(&f.binding, &f.binding, &review, &bytes)
        .unwrap();
    let super::super::completion::Record::Published { finish, .. } = &mut trial.completion else {
        panic!("missing summary")
    };
    *finish = None;
    let terminal = trial.run.state.clone();
    assert_eq!(
        trial.finish(&f.binding, &f.binding, &review, &bytes),
        Err(Refusal::Conflict)
    );
    assert_eq!(trial.run.state, terminal);
}

#[test]
fn canonical_publication_requires_the_original_generation_plan_and_post_report_input() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let publication = f.summary(&mut trial);
    let before = trial.run.state.clone();
    for (path, replacement) in [
        ("/summary/run/runId", json!("elsewhere")),
        (
            "/summary/researchPlan/planDefinitionDigest",
            json!(hex::encode(id(32).0)),
        ),
        (
            "/summary/producer/launchGeneration",
            json!(hex::encode(id(45).0)),
        ),
        ("/summary/producer/sessionId", json!("other")),
        (
            "/summary/input/inputDigest",
            json!(hex::encode(f.binding.plan.input.0)),
        ),
        ("/summary/input/preparationRevision", json!(2)),
        ("/summary/summaryVersion", json!(2)),
        ("/expectedRunVersion", json!(0)),
    ] {
        let mut request = publication.clone();
        *request.pointer_mut(path).unwrap() = replacement;
        assert_eq!(
            f.publish_summary(&mut trial, &request),
            Err(Refusal::Unauthorized),
            "{path}"
        );
        assert_eq!(trial.run.state, before);
    }
    assert_eq!(
        f.publish_summary(&mut trial, &publication),
        Err(Refusal::RateLimited)
    );
    trial
        .synthesize(
            &f.binding,
            f.binding.parent,
            Duration::from_secs(60),
            &canonical(&publication).unwrap(),
        )
        .unwrap();
}

#[test]
fn summaries_reject_ambiguous_bytes_and_apply_prose_and_complete_body_bounds() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let mut request = f.summary(&mut trial);
    let bytes = canonical(&request).unwrap();
    let before = trial.run.state.clone();
    for invalid in [
        [b"{\"schemaVersion\":1,".as_slice(), &bytes[1..]].concat(),
        [bytes.as_slice(), b" "].concat(),
    ] {
        assert_eq!(
            trial.synthesize(&f.binding, f.binding.parent, Duration::ZERO, &invalid),
            Err(Refusal::Unauthorized)
        );
    }
    for (key, content) in [
        ("findings", json!(["é".repeat(1024) + "x"])),
        ("uncertainties", json!(vec!["x"; 17])),
        (
            "assignmentChoices",
            json!([{"description":"x","reason":""}]),
        ),
        (
            "assignmentChoices",
            json!([{"description":"x","reason":"x","unknown":0}]),
        ),
    ] {
        let mut changed = request.clone();
        changed["summary"][key] = content;
        assert_eq!(
            f.publish_summary(&mut trial, &changed),
            Err(Refusal::Unauthorized)
        );
    }
    let body = &mut request["summary"];
    body["findings"] = json!(["é".repeat(1024), "x".repeat(2048), "x".repeat(2048), ""]);
    let remaining = 8192 - canonical(body).unwrap().len();
    assert!((1..2048).contains(&remaining));
    body["findings"][3] = json!("x".repeat(remaining + 1));
    assert_eq!(
        f.publish_summary(&mut trial, &request),
        Err(Refusal::Unauthorized)
    );
    assert_eq!(trial.run.state, before);
    request["summary"]["findings"][3] = json!("x".repeat(remaining));
    assert_eq!(canonical(&request["summary"]).unwrap().len(), 8192);
    f.publish_summary(&mut trial, &request).unwrap();
}

#[test]
fn finish_checks_the_shown_context_generation_current_summary_and_disposition() {
    let f = Fixture::fresh();
    let mut trial = completed_task(&f);
    let publication = f.synthesize(&mut trial);
    let (action, request) = f.closing(&mut trial, &publication, "declined-execution");
    let before = trial.run.state.clone();
    for (path, replacement) in [
        ("/decisionId", json!("")),
        ("/reviewContextId", json!(hex::encode(id(90).0))),
        ("/sidecarGeneration", json!(hex::encode(id(90).0))),
        ("/expectedRunVersion", json!(13)),
        ("/disposition", json!("execute")),
        ("/summary/summaryDigest", json!(hex::encode(id(90).0))),
        ("/summary/summaryVersion", json!(2)),
        ("/researchPlan/planRevision", json!(2)),
        ("/input/inputRevision", json!(2)),
    ] {
        let mut changed = request.clone();
        *changed.pointer_mut(path).unwrap() = replacement;
        let bytes = canonical(&changed).unwrap();
        assert!(
            trial
                .review_finish(&f.binding, &f.binding, action, &bytes)
                .is_err(),
            "{path}"
        );
        assert_eq!(trial.run.state, before);
    }
    let bytes = canonical(&request).unwrap();
    let review = trial
        .review_finish(&f.binding, &f.binding, action, &bytes)
        .unwrap();
    let receipt = trial
        .finish(&f.binding, &f.binding, &review, &bytes)
        .unwrap();
    assert_eq!(receipt.phase, Phase::Complete);
    assert!(!trial.run.state.has_grant(f.approval));
    assert!(trial.run.state.occupied());
    let wrong = Binding {
        lease: id(88),
        ..f.binding
    };
    assert!(trial.finish(&f.binding, &wrong, &review, &bytes).is_err());
    assert_eq!(
        trial.finish(&f.binding, &f.binding, &review, &bytes),
        Ok(receipt)
    );
    trial
        .apply(f.event(Evidence::Owner, Action::WorkspaceLost), None)
        .unwrap();
    assert!(trial
        .finish(&f.binding, &f.binding, &review, &bytes)
        .is_err());
}

#[test]
fn neither_a_review_nor_a_summary_retry_survives_parent_loss_or_cancellation() {
    let f = Fixture::fresh();
    for cancel in [false, true] {
        let mut trial = completed_task(&f);
        let publication = f.synthesize(&mut trial);
        let (action, request) = f.closing(&mut trial, &publication, "no-go");
        let bytes = canonical(&request).unwrap();
        let review = trial
            .review_finish(&f.binding, &f.binding, action, &bytes)
            .unwrap();
        let control = if cancel {
            f.main(Review {
                target: Target::Cancel(id(72)),
                context: id(71),
                ..action
            })
        } else {
            f.event(Evidence::Owner, Action::ParentLost(f.binding.parent))
        };
        trial.apply(control, None).unwrap();
        let before = trial.run.state.clone();
        assert_eq!(
            trial.finish(&f.binding, &f.binding, &review, &bytes),
            Err(Refusal::Unauthorized)
        );
        assert_eq!(
            f.publish_summary(&mut trial, &publication),
            Err(Refusal::Unauthorized)
        );
        assert_eq!(trial.run.state, before);
        assert!(trial.run.state.occupied());
    }
}
