use super::super::preparation::*;
use super::*;
use proof::fixture::{recipe, Packet, CREATED};

fn before() -> Pair {
    Pair {
        hierarchy_epoch: id(31),
        ordinary_epoch: proof::fixture::CAPTURED_EPOCH,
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
        creation: digest(CREATED.as_bytes()),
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
        Self::at(source, saved())
    }

    fn at(source: Original, at: Pair) -> Self {
        let mut basis = capture();
        basis.permit.sidecar = source.scope.binding.sidecar;
        Self {
            owner: OwnerOutcome::Committed { capture: basis, at },
            current: at,
            lineage: Member {
                at,
                retained_at: at,
                effect: id(37),
                body: Lineage {
                    child: source.assignment.attempt.child_session,
                    creation: digest(CREATED.as_bytes()),
                    attachment: source.assignment.attachment,
                },
            },
            authorization: Member {
                at,
                retained_at: at,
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
            ..self.current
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

impl Fixture {
    fn packet(&self) -> Packet {
        self.packet_with_ordinary(&proof::fixture::ordinary())
    }

    fn packet_with_ordinary(&self, ordinary: &Value) -> Packet {
        let inputs = || {
            recipe(
                &self.run_id,
                &self.parent_id,
                &self.child_id,
                &self.attachment_id,
                true,
                ordinary,
                |_| {},
            )
        };
        Packet::new(inputs(), inputs())
    }
}

impl Packet {
    fn at(&self) -> Pair {
        Pair {
            header: self.header,
            ..saved()
        }
    }

    fn request(&self, f: &Fixture) -> Expected {
        Expected {
            commit: self.header,
            ..f.expected()
        }
    }

    fn saved(&self, f: &Fixture) -> Saved {
        Saved::at(f.original(), self.at())
    }

    fn published(&self) -> Publication {
        Publication {
            at: self.at(),
            ..published()
        }
    }
}

#[test]
fn a_resealed_authorization_must_identify_the_original_ordinary_database() {
    let f = Fixture::fresh();
    let resolve = |ordinary: &Value| {
        // Recompute the authorization, both byte charges, C and every outer link.
        let packet = f.packet_with_ordinary(ordinary);
        let saved = packet.saved(&f);
        packet.request(&f).resolve(
            f.reader(saved.current),
            saved.view(),
            Some(packet.proof(saved.current)),
        )
    };
    let original = proof::fixture::ordinary();
    assert_eq!(resolve(&original), Disposition::Prepared(f.packet().at()));
    for change in ["different", "missing", "noncanonical", "extra"] {
        let mut ordinary = original.clone();
        match change {
            "different" => {
                ordinary["databaseEpoch"] = json!("a13705af-a66b-4012-ad67-559e75c71b39")
            }
            "missing" => {
                ordinary.as_object_mut().unwrap().remove("databaseEpoch");
            }
            "noncanonical" => {
                ordinary["databaseEpoch"] =
                    json!(original["databaseEpoch"].as_str().unwrap().to_uppercase())
            }
            _ => ordinary["otherEpoch"] = original["databaseEpoch"].clone(),
        }
        assert_eq!(resolve(&ordinary), Disposition::Unavailable, "{change}");
    }
}

#[test]
fn a_rehashed_manifest_missing_a_charge_cannot_prove_preparation() {
    let f = Fixture::fresh();
    let mut packet = f.packet();
    let mut manifest = proof::fixture::parse(&packet.records.manifest);
    let changes = manifest["changes"].as_array_mut().unwrap();
    let charge = changes
        .iter()
        .position(|v| v["key"]["resource"] == "child-source-retained-bytes")
        .unwrap();
    changes.remove(charge);
    packet.reseal(&manifest);
    let saved = packet.saved(&f);
    assert_eq!(
        packet.request(&f).resolve(
            f.reader(saved.current),
            saved.view(),
            Some(packet.proof(saved.current))
        ),
        Disposition::Unavailable
    );
}

#[test]
fn committed_references_without_the_original_manifest_are_unavailable() {
    let f = Fixture::fresh();
    let saved = Saved::new(f.original());
    assert_eq!(
        f.expected()
            .resolve(f.reader(saved.current), saved.view(), None),
        Disposition::Unavailable
    );
}

#[test]
fn repeated_lookups_identify_the_original_commit_even_after_later_changes() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let mut evidence = packet.saved(&f);
    assert_eq!(
        expected.resolve(
            f.reader(evidence.current),
            evidence.view(),
            Some(packet.proof(evidence.current))
        ),
        Disposition::Prepared(packet.at())
    );
    evidence.later();
    for _ in 0..2 {
        assert_eq!(
            expected.resolve(
                f.reader(evidence.current),
                evidence.view(),
                Some(packet.proof(evidence.current))
            ),
            Disposition::Prepared(packet.at())
        );
    }
    evidence.lineage.retained_at = packet.at();
    assert_eq!(
        expected.resolve(
            f.reader(evidence.current),
            evidence.view(),
            Some(packet.proof(evidence.current))
        ),
        Disposition::Unavailable
    );
}

#[test]
fn a_reader_must_cover_the_current_pair_and_the_original_assignment() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let mut evidence = packet.saved(&f);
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
            expected.resolve(read, evidence.view(), Some(packet.proof(evidence.current))),
            Disposition::Unavailable
        );
    }
}

#[test]
fn the_owner_must_prove_rollback_and_the_complete_old_pair() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let evidence = packet.saved(&f);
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
        expected.resolve(f.reader(old.current), old, None),
        Disposition::RolledBack
    );
    assert_eq!(
        expected.resolve(f.reader(old.current), old, Some(packet.proof(old.current))),
        Disposition::Unavailable
    );
    for partial in [
        Observation {
            owner: OwnerOutcome::Unknown,
            ..old
        },
        Observation {
            current: packet.at(),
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
            expected.resolve(f.reader(partial.current), partial, None),
            Disposition::Unavailable
        );
    }
}

#[test]
fn partial_duplicate_or_unrelated_members_do_not_prove_a_save() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let evidence = packet.saved(&f);
    let view = evidence.view();
    let other = packet.saved(&f);
    let more = packet.saved(&f);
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
            expected.resolve(
                f.reader(incomplete.current),
                incomplete,
                Some(packet.proof(incomplete.current))
            ),
            Disposition::Unavailable
        );
    }
}

#[test]
fn reject_a_different_original_even_when_the_commit_and_current_view_match() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let changes: &[fn(&mut Saved)] = &[
        |s| s.lineage.at.generation += 1,
        |s| s.lineage.at.ordinary_epoch = uuid::Uuid::from_u128(80),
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
        let mut s = packet.saved(&f);
        change(&mut s);
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view(), Some(packet.proof(s.current))),
            Disposition::Unavailable,
            "case {index}"
        );
    }
}

#[test]
fn restored_files_cannot_replace_the_owners_last_known_pair() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let mut saved = packet.saved(&f);
    let commit = packet.at();
    saved.later();
    let latest = saved.current;

    // An ordinary-only deletion advances generation without changing lineage.
    // A subsequent hierarchy write advances the other side independently.
    let after_delete = Pair {
        generation: latest.generation,
        ..commit
    };
    let old_ordinary = Pair {
        generation: commit.generation,
        ..latest
    };
    for (known, restored) in [
        (after_delete, commit),
        (latest, old_ordinary),
        (latest, after_delete),
        (latest, commit),
    ] {
        // Even the retained members and proof agree with the restored files.
        saved.current = restored;
        saved.lineage.retained_at = restored;
        saved.authorization.retained_at = restored;
        assert_eq!(
            expected.resolve(f.reader(known), saved.view(), Some(packet.proof(restored))),
            Disposition::Unavailable
        );

        // After restart the files alone cannot supply the lost owner outcome.
        let reopened = Observation {
            owner: OwnerOutcome::Unknown,
            ..saved.view()
        };
        assert_eq!(
            expected.resolve(f.reader(restored), reopened, Some(packet.proof(restored))),
            Disposition::Unavailable
        );
    }
}

#[test]
fn a_later_view_needs_continuity_in_both_stores() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let mut s = packet.saved(&f);
    for divergent in [
        Pair {
            ordinary_epoch: uuid::Uuid::from_u128(90),
            ..packet.at()
        },
        Pair {
            hierarchy_epoch: id(90),
            ..packet.at()
        },
        Pair {
            revision: 16,
            ..packet.at()
        },
        Pair {
            header: id(91),
            ..packet.at()
        },
        Pair {
            generation: 81,
            ..packet.at()
        },
        before(),
    ] {
        s.current = divergent;
        s.lineage.retained_at = divergent;
        s.authorization.retained_at = divergent;
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view(), Some(packet.proof(s.current))),
            Disposition::Unavailable
        );
    }
}

#[test]
fn matching_projections_cannot_cover_drift_or_overflow_at_the_cutoff() {
    let f = Fixture::fresh();
    let packet = f.packet();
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
        let mut s = packet.saved(&f);
        s.owner = OwnerOutcome::Committed {
            capture: basis,
            at: packet.at(),
        };
        assert_eq!(
            packet.request(&f).resolve(
                f.reader(s.current),
                s.view(),
                Some(packet.proof(s.current))
            ),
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
            header: packet.at().header,
            ..before()
        },
    ] {
        let mut expected = packet.request(&f);
        expected.capture.before = invalid;
        let mut s = packet.saved(&f);
        s.owner = OwnerOutcome::Committed {
            capture: expected.capture,
            at: packet.at(),
        };
        assert_eq!(
            expected.resolve(f.reader(s.current), s.view(), Some(packet.proof(s.current))),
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

#[test]
fn a_later_ordinary_edit_requires_current_custody_of_the_original_records() {
    let f = Fixture::fresh();
    let packet = f.packet();
    let expected = packet.request(&f);
    let mut saved = packet.saved(&f);
    saved.current.generation += 1;
    saved.lineage.retained_at = saved.current;
    saved.authorization.retained_at = saved.current;
    let read = f.reader(saved.current);
    assert_eq!(
        expected.resolve(read, saved.view(), Some(packet.proof(packet.at()))),
        Disposition::Unavailable
    );
    assert_eq!(
        expected.resolve(
            f.reader(saved.current),
            saved.view(),
            Some(packet.proof(saved.current))
        ),
        Disposition::Prepared(packet.at())
    );
}

#[test]
fn a_valid_commit_for_another_child_cannot_identify_this_assignment() {
    let f = Fixture::fresh();
    let other = Fixture::fresh();
    let p = other.packet();
    // Even consistent references from the two owners must agree with
    // the labels inside the independently committed wire assignment.
    let saved = p.saved(&f);
    assert_eq!(
        p.request(&f).resolve(
            f.reader(saved.current),
            saved.view(),
            Some(p.proof(saved.current))
        ),
        Disposition::Unavailable
    );
}
