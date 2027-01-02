use super::super::preparation::*;
use super::*;

fn before() -> Pair {
    Pair {
        hierarchy_epoch: id(31),
        ordinary_epoch: id(32),
        revision: 14,
        header: id(33),
        generation: 81,
    }
}

fn saved() -> Pair {
    Pair {
        revision: 15,
        header: id(34),
        generation: 82,
        ..before()
    }
}

fn capture() -> Capture {
    Capture {
        before: before(),
        reads: id(35),
        permit: Permit {
            sidecar: id(4),
            sequence: 8,
        },
    }
}

fn original(scope: ChallengeScope, review: Review, assignment: Assignment) -> Original {
    Original {
        scope,
        review,
        assignment,
        creation: id(36),
        versions: Versions {
            run: 7,
            plan: Some(2),
            task: Some(4),
        },
    }
}

fn expected(source: Original) -> Expected {
    Expected {
        capture: Capture {
            permit: Permit {
                sidecar: source.scope.binding.sidecar,
                sequence: 8,
            },
            ..capture()
        },
        source,
        commit: id(34),
        ordinary: id(37),
        hierarchy: id(38),
    }
}

// Owner inputs are built separately from the expected effects. Each can
// disagree with the request, the other owner or the current retained view.
struct Saved {
    owner: OwnerOutcome<'static>,
    current: Pair,
    lineage: Member<Lineage>,
    authorization: Member<Authorization>,
}

impl Saved {
    fn new(source: Original) -> Self {
        let mut basis = capture();
        basis.permit.sidecar = source.scope.binding.sidecar;
        Self {
            owner: OwnerOutcome::Committed {
                capture: basis,
                at: saved(),
            },
            current: saved(),
            lineage: Member {
                at: saved(),
                retained_at: saved(),
                effect: id(37),
                body: Lineage {
                    child: source.assignment.attempt.child_session,
                    creation: id(36),
                    attachment: source.assignment.attachment,
                },
            },
            authorization: Member {
                at: saved(),
                retained_at: saved(),
                effect: id(38),
                body: Authorization {
                    profile: Profile::OneFile,
                    permit: basis.permit,
                    source,
                },
            },
        }
    }

    fn view(&self) -> Observation<'_> {
        Observation {
            current: self.current,
            owner: self.owner,
            ordinary: std::slice::from_ref(&self.lineage),
            hierarchy: std::slice::from_ref(&self.authorization),
        }
    }

    fn later(&mut self) {
        let later = Pair {
            revision: 19,
            header: id(39),
            generation: 90,
            ..saved()
        };
        self.current = later;
        self.lineage.retained_at = later;
        self.authorization.retained_at = later;
    }
}

impl Fixture {
    fn reader(&self, current: Pair) -> Lookup {
        Lookup {
            workspace: self.binding.workspace,
            run: self.binding.run,
            assignment: self.child.assignment,
            current,
        }
    }

    fn original(&self) -> Original {
        let Action::Ui(review) = self.launch()[2].action else {
            unreachable!()
        };
        original(self.scope(), review, self.child.assignment)
    }

    fn expected(&self) -> Expected {
        expected(self.original())
    }
}

#[test]
fn repeated_lookups_identify_the_original_commit_even_after_later_changes() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let mut evidence = Saved::new(f.original());
    assert_eq!(
        expected.resolve(f.reader(evidence.current), evidence.view()),
        Disposition::Prepared(saved())
    );
    evidence.later();
    for _ in 0..2 {
        assert_eq!(
            expected.resolve(f.reader(evidence.current), evidence.view()),
            Disposition::Prepared(saved())
        );
    }
    evidence.lineage.retained_at = saved();
    assert_eq!(
        expected.resolve(f.reader(evidence.current), evidence.view()),
        Disposition::Unavailable
    );
}

#[test]
fn a_reader_must_cover_the_current_pair_and_the_original_assignment() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let mut evidence = Saved::new(f.original());
    let stale = f.reader(evidence.current);
    evidence.later();
    let current = evidence.current;
    for read in [
        stale,
        Lookup {
            workspace: id(77),
            ..f.reader(current)
        },
        Lookup {
            run: id(77),
            ..f.reader(current)
        },
        Lookup {
            assignment: Assignment {
                attachment: id(77),
                ..f.child.assignment
            },
            ..f.reader(current)
        },
    ] {
        assert_eq!(
            expected.resolve(read, evidence.view()),
            Disposition::Unavailable
        );
    }
}

#[test]
fn the_owner_must_prove_rollback_and_the_complete_old_pair() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let evidence = Saved::new(f.original());
    let source = f.original();
    let other = Fixture::fresh().original();
    let old = Observation {
        current: before(),
        owner: OwnerOutcome::RolledBack {
            source: &source,
            capture: capture(),
            restored_reads: id(35),
        },
        ordinary: &[],
        hierarchy: &[],
    };
    assert_eq!(
        expected.resolve(f.reader(old.current), old),
        Disposition::RolledBack
    );
    for partial in [
        Observation {
            owner: OwnerOutcome::Unknown,
            ..old
        },
        Observation {
            current: saved(),
            ..old
        },
        Observation {
            owner: OwnerOutcome::RolledBack {
                source: &other,
                capture: capture(),
                restored_reads: id(35),
            },
            ..old
        },
        Observation {
            ordinary: evidence.view().ordinary,
            ..old
        },
        Observation {
            hierarchy: evidence.view().hierarchy,
            ..old
        },
        Observation {
            owner: OwnerOutcome::RolledBack {
                source: &source,
                capture: capture(),
                restored_reads: id(90),
            },
            ..old
        },
    ] {
        assert_eq!(
            expected.resolve(f.reader(partial.current), partial),
            Disposition::Unavailable
        );
    }
}

#[test]
fn partial_duplicate_or_unrelated_members_do_not_prove_a_save() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let evidence = Saved::new(f.original());
    let view = evidence.view();
    let other = Saved::new(f.original());
    let more = Saved::new(f.original());
    let duplicates = [other.lineage, more.lineage];
    let repeated = [other.authorization, more.authorization];
    for incomplete in [
        Observation {
            ordinary: &[],
            ..view
        },
        Observation {
            hierarchy: &[],
            ..view
        },
        Observation {
            ordinary: &duplicates,
            ..view
        },
        Observation {
            hierarchy: &repeated,
            ..view
        },
        Observation {
            owner: OwnerOutcome::Unknown,
            ..view
        },
    ] {
        assert_eq!(
            expected.resolve(f.reader(incomplete.current), incomplete),
            Disposition::Unavailable
        );
    }
}

#[test]
fn reject_a_different_original_even_when_the_commit_and_current_view_match() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let changes: &[fn(&mut Saved)] = &[
        |s| s.lineage.at.generation += 1,
        |s| s.lineage.at.ordinary_epoch = id(80),
        |s| s.lineage.effect = id(80),
        |s| s.lineage.body.child = id(80),
        |s| s.lineage.body.creation = id(80),
        |s| s.lineage.body.attachment = id(80),
        |s| s.authorization.at.hierarchy_epoch = id(80),
        |s| s.authorization.at.header = id(80),
        |s| s.authorization.effect = id(80),
        |s| s.authorization.body.profile = Profile::Retained,
        |s| s.authorization.body.permit.sequence += 1,
        |s| s.authorization.body.source.creation = id(80),
        |s| s.authorization.body.source.review.context = id(80),
        |s| s.authorization.body.source.scope.binding.parent.generation = id(80),
        |s| s.authorization.body.source.scope.parent_attachment = id(80),
        |s| s.authorization.body.source.scope.digest = id(80),
        |s| s.authorization.body.source.scope.startup = id(80),
        |s| s.authorization.body.source.scope.group = id(80),
        |s| s.authorization.body.source.scope.report.revision = id(80),
        |s| s.authorization.body.source.scope.report.question_id = id(80),
        |s| s.authorization.body.source.assignment.attempt.reservation = id(80),
        |s| s.authorization.body.source.assignment.attempt.frozen_task = 4,
        |s| s.authorization.body.source.assignment.allocation = id(80),
        |s| s.authorization.body.source.assignment.attachment = id(80),
        |s| s.authorization.body.source.versions.task = Some(2),
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut s = Saved::new(f.original());
        change(&mut s);
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view()),
            Disposition::Unavailable,
            "case {index}"
        );
    }
}

#[test]
fn a_later_view_needs_continuity_in_both_stores() {
    let f = Fixture::fresh();
    let expected = f.expected();
    let mut s = Saved::new(f.original());
    for divergent in [
        Pair {
            ordinary_epoch: id(90),
            ..saved()
        },
        Pair {
            hierarchy_epoch: id(90),
            ..saved()
        },
        Pair {
            revision: 16,
            ..saved()
        },
        Pair {
            header: id(91),
            ..saved()
        },
        Pair {
            generation: 81,
            ..saved()
        },
        before(),
    ] {
        s.current = divergent;
        s.lineage.retained_at = divergent;
        s.authorization.retained_at = divergent;
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view()),
            Disposition::Unavailable
        );
    }
}

#[test]
fn matching_projections_cannot_cover_drift_or_overflow_at_the_cutoff() {
    let f = Fixture::fresh();
    for basis in [
        Capture {
            reads: id(70),
            ..capture()
        },
        Capture {
            before: Pair {
                header: id(70),
                ..before()
            },
            ..capture()
        },
        Capture {
            before: Pair {
                generation: 82,
                ..before()
            },
            ..capture()
        },
        Capture {
            permit: Permit {
                sequence: 9,
                ..capture().permit
            },
            ..capture()
        },
    ] {
        let mut s = Saved::new(f.original());
        s.owner = OwnerOutcome::Committed {
            capture: basis,
            at: saved(),
        };
        assert_eq!(
            f.expected().resolve(f.reader(s.current), s.view()),
            Disposition::Unavailable
        );
    }
    for invalid in [
        Pair {
            revision: u64::MAX,
            ..before()
        },
        Pair {
            generation: i64::MAX,
            ..before()
        },
        Pair {
            header: saved().header,
            ..before()
        },
    ] {
        let mut expected = f.expected();
        expected.capture.before = invalid;
        let mut s = Saved::new(f.original());
        s.owner = OwnerOutcome::Committed {
            capture: expected.capture,
            at: saved(),
        };
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view()),
            Disposition::Unavailable
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod handoff;

// Only test owners can supply a paired publication. The retained bridge
// regression also uses this helper to reach a genuinely prepared trial.
impl Trial {
    pub(in crate::taskmaster::orchestration) fn prepare_fixture(
        &mut self,
        scope: ChallengeScope,
        event: Event<'_>,
    ) {
        let Action::Launch(attempt, Step::Prepare(assignment)) = event.action else {
            unreachable!()
        };
        assert!(event.startup.is_none());
        assert_eq!(attempt, assignment.attempt);
        let review = self.run.state.approval.unwrap().request;
        let request = expected(original(scope.clone(), review, assignment));
        let worker = self
            .begin_preparation(event.current, event.evidence, request)
            .unwrap();
        let evidence = Saved::new(original(scope, review, assignment));
        let reply = worker.publish(evidence.view(), published()).unwrap();
        self.prepare(event.current, event.evidence, reply).unwrap();
    }
}

fn published() -> Publication {
    Publication {
        at: saved(),
        ordinary: id(37),
        hierarchy: id(38),
    }
}
