use super::*;
use crate::held_dir::HeldDir;
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use tempfile::TempDir;

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod collection;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use collection::deny_result;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod completion;
mod preparation;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod submissions;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod workflow;

fn id(n: u8) -> Id {
    Id([n; 32])
}

fn digest(bytes: &[u8]) -> Id {
    Id(Sha256::digest(bytes).into())
}

fn seal(request: &mut Value) {
    let report = &mut request["report"];
    report.as_object_mut().unwrap().remove("contentDigest");
    let mut hash = Sha256::new();
    hash.update(b"orkworks.research-report.v1\n");
    hash.update(canonical(report).unwrap());
    report["contentDigest"] = json!(hex::encode(hash.finalize()));
}

struct Fixture {
    run_id: String,
    parent_id: String,
    child_id: String,
    attachment_id: String,
    root: TempDir,
    line: [u8; 33],
    binding: Binding,
    approval: Id,
    child: Child,
}

impl Fixture {
    fn fresh() -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let mut line = [b'\n'; 33];
        hex::encode_to_slice(random, &mut line[..32]).unwrap();
        fs::write(root.path().join("challenge.txt"), line).unwrap();
        let key = || {
            let mut bytes = [0; 32];
            getrandom::fill(&mut bytes).unwrap();
            Id(bytes)
        };
        let run_id = hex::encode(key().0);
        let child_id = hex::encode(key().0);
        let attachment_id = hex::encode(key().0);
        let parent_id = hex::encode(key().0);
        let binding = Binding {
            run: digest(run_id.as_bytes()),
            workspace: digest(b"workspace"),
            lease: id(3),
            sidecar: id(4),
            repository: id(5),
            source_tree: id(6),
            parent: Runtime {
                session: digest(parent_id.as_bytes()),
                generation: key(),
            },
            initial_input: id(9),
            plan: Plan {
                definition: key(),
                revision: 1,
                input: key(),
                configuration: id(12),
                task: digest(b"challenge"),
                destination: key(),
            },
        };
        let child = Child {
            assignment: Assignment {
                attempt: Attempt {
                    reservation: key(),
                    child_session: digest(child_id.as_bytes()),
                    frozen_task: 2,
                },
                allocation: key(),
                attachment: digest(attachment_id.as_bytes()),
            },
            generation: key(),
        };
        Self {
            run_id,
            parent_id,
            child_id,
            attachment_id,
            root,
            line,
            binding,
            approval: key(),
            child,
        }
    }

    fn file(&self) -> PathBuf {
        self.root.path().join("challenge.txt")
    }

    fn open(&self) -> HeldDir {
        HeldDir::open(self.root.path()).unwrap()
    }

    // The reviewed labels come from the disposable fixture, never the request.
    fn scope(&self) -> ChallengeScope {
        ChallengeScope {
            binding: self.binding,
            parent_attachment: digest(b"parent-attachment"),
            startup: digest(b"one-file-startups"),
            group: digest(b"worktree-group"),
            digest: digest(&self.line),
            report: ReportScope {
                plan_id: digest(b"plan"),
                question_id: digest(b"value"),
                reference_id: digest(b"challenge"),
                revision: digest(b"fixture-base"),
                reservation_id: digest(b"reservation-1"),
                reservation: self.child.assignment.attempt.reservation,
            },
        }
    }

    fn trial(&self) -> Trial {
        Trial::new(self.scope()).unwrap()
    }

    fn event<'a>(&'a self, evidence: Evidence<'a>, action: Action) -> Event<'a> {
        Event {
            current: &self.binding,
            startup: None,
            evidence,
            action,
        }
    }

    fn main(&self, review: Review) -> Event<'_> {
        self.event(Evidence::Main(&self.binding, review), Action::Ui(review))
    }

    fn launch(&self) -> [Event<'_>; 9] {
        let parent = self.binding.parent;
        let grant = Evidence::Grant {
            approved: &self.binding,
            approval: self.approval,
        };
        let assignment = self.child.assignment;
        let attempt = assignment.attempt;
        let step = |s| self.event(grant, Action::Launch(attempt, s));
        [
            self.event(Evidence::Owner, Action::AttachParent(parent)),
            self.event(
                Evidence::Parent(parent, Duration::ZERO),
                Action::Propose { expected_run: 2 },
            ),
            self.main(Review {
                context: id(21),
                expected_run: 3,
                input: self.binding.plan.input,
                target: Target::Approve(self.approval),
            }),
            self.event(
                grant,
                Action::Reserve {
                    expected_run: 4,
                    reservation: attempt.reservation,
                    child_session: attempt.child_session,
                    occupied: 0,
                },
            ),
            step(Step::Allocate),
            step(Step::Allocated(assignment.allocation)),
            step(Step::Prepare(assignment)),
            step(Step::Spawn(self.child)),
            step(Step::Running(self.child)),
        ]
    }

    fn after(&self, count: usize) -> Trial {
        let mut trial = self.trial();
        for event in self.launch().into_iter().take(count) {
            self.apply_launch(&mut trial, event);
        }
        trial
    }

    fn apply_launch(&self, trial: &mut Trial, event: Event<'_>) {
        if matches!(event.action, Action::Launch(_, Step::Prepare(_))) {
            trial.prepare_fixture(self.scope(), event);
            return;
        }
        let spawn = matches!(event.action, Action::Launch(_, Step::Spawn(_)));
        trial.apply(event, spawn.then(|| self.open())).unwrap();
    }

    fn admission<'a>(&'a self, root: &'a HeldDir) -> ReadAdmission<'a> {
        ReadAdmission {
            current: &self.binding,
            approval: self.approval,
            child: self.child,
            root,
        }
    }

    fn bytes(&self, version: u32) -> Vec<u8> {
        canonical(&self.request(version)).unwrap()
    }

    fn request(&self, version: u32) -> Value {
        self.request_for(version, &self.line[..32])
    }

    fn request_for(&self, version: u32, digits: &[u8]) -> Value {
        let stream = json!({
            "workspaceId": "workspace", "runId": self.run_id, "planId": "plan",
            "planRevision": self.binding.plan.revision, "taskId": "challenge",
            "reservationId": "reservation-1", "childSessionId": self.child_id,
            "configurationDigest": hex::encode(self.binding.plan.configuration.0)
        });
        let mut report = stream.clone();
        report.as_object_mut().unwrap().remove("workspaceId");
        let fields = json!({
            "schemaVersion": 1, "reportId": "original", "reportVersion": 1,
            "sidecarGeneration": hex::encode(self.binding.sidecar.0),
            "launchGeneration": hex::encode(self.child.generation.0),
            "questionIds": ["value"], "author": {"kind": "child"},
            "findings": [{
                "questionIds":["value"], "answer": std::str::from_utf8(digits).unwrap(),
                "classification":"established", "evidenceReferenceIds":["challenge"]
            }],
            "evidenceReferences": [{
                "kind":"file", "id":"challenge", "path":"challenge.txt",
                "revision":"fixture-base", "location":"bytes:0-33",
                "excerptDigest": hex::encode(digest(&self.line).0)
            }],
            "uncertainties": [], "blockers": [], "recommendations": [], "limitations": []
        });
        report
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let mut request = json!({
            "schemaVersion":1, "operation":"submitResearchReport", "stream":stream,
            "expectedTaskVersion":version, "expectedRunVersion":null, "expectedReportHead":null,
            "report":report
        });
        seal(&mut request);
        request
    }

    fn submission<'a>(&'a self, bytes: &'a [u8]) -> Submission<'a> {
        Submission {
            current: &self.binding,
            child: self.child,
            now: Duration::ZERO,
            request: bytes,
            input: id(24),
        }
    }

    fn ready(&self) -> Event<'_> {
        self.event(Evidence::CodexStop(self.child), Action::Ready)
    }

    fn snapshot(&self, trial: &mut Trial) -> events::Snapshot {
        trial
            .parent_events(&self.binding, self.binding.parent)
            .snapshot()
            .unwrap()
    }

    fn projected_result<'a>(&'a self, read: &'a events::Snapshot, report: &Report) -> Event<'a> {
        self.event(
            Evidence::Collected(self.binding.parent, Duration::ZERO, read),
            Action::Coordinate(Coordination {
                child: read.child().unwrap(),
                expected_task: read.task_version().unwrap(),
                request: id(25),
                outcome: Outcome::Completed {
                    head: report.head,
                    value: report.value,
                },
            }),
        )
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_digest_only_projection_cannot_publish_the_read_or_notify_the_parent() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    let digits = trial.read(f.admission(&f.open())).unwrap();
    let start = f.snapshot(&mut trial);
    let report = Report {
        child: f.child,
        expected_task: 7,
        request: id(22),
        head: id(23),
        value: digest(&digits),
        input: id(24),
    };
    let event = f.event(
        Evidence::Child(f.child, Duration::ZERO),
        Action::Publish(report),
    );
    assert_eq!(
        trial.apply(event, Some(f.open())),
        Err(Refusal::Unauthorized)
    );
    assert!(trial.run.state.report.is_none());
    assert!(matches!(
        trial
            .parent_events(&f.binding, f.binding.parent)
            .wait(start.cursor(), Duration::ZERO, 0),
        Ok(events::Reply::NoChange)
    ));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn two_fresh_reads_reach_the_same_parents_result_in_either_order() {
    let first = Fixture::fresh();
    let second = Fixture::fresh();
    assert!(first.line != second.line);
    for (f, ready_first) in [(&first, false), (&second, true)] {
        let mut trial = f.after(9);
        let before = trial.run.state.clone();
        let wrong_parent = Runtime {
            session: f.child.assignment.attempt.child_session,
            ..f.binding.parent
        };
        assert_eq!(
            trial
                .parent_events(&f.binding, wrong_parent)
                .snapshot()
                .unwrap_err(),
            Refusal::Unauthorized
        );
        let digits = trial.read(f.admission(&f.open())).unwrap();
        assert!(digits == f.line[..32]);
        assert_eq!(trial.run.state, before);
        let expected_task = if ready_first { 8 } else { 7 };
        let request = f.request_for(expected_task, &digits);
        let bytes = canonical(&request).unwrap();
        if ready_first {
            trial.apply(f.ready(), None).unwrap();
        }
        let start = f.snapshot(&mut trial);
        assert!(start.report().is_none());
        let events::Reply::Pending(ticket) = trial
            .parent_events(&f.binding, f.binding.parent)
            .wait(start.cursor(), Duration::ZERO, 30)
            .unwrap()
        else {
            panic!("expected a pending parent wait")
        };
        let receipt = first_receipt(&mut trial, f.submission(&bytes), f.open());
        let expected = canonical(&json!({
            "schemaVersion": 1,
            "acceptedHead": {
                "reportId": "original", "reportVersion": 1,
                "contentDigest": request["report"]["contentDigest"]
            }
        }))
        .unwrap();
        assert!(receipt == expected);
        let published = trial.run.state.report.unwrap().decision;
        assert_eq!(published.versions.task, Some(expected_task));
        let report = trial.run.state.report.unwrap().request;
        assert_ne!(report.value, digest(&f.line));
        assert_eq!(
            hex::encode(report.head.0),
            request["report"]["contentDigest"]
        );
        let mut hash = Sha256::new();
        hash.update(b"orkworks.research-report-request.v1\n");
        hash.update(&bytes);
        assert_eq!(report.request, Id(hash.finalize().into()));
        assert!(trial.run.state.occupied());
        let events::Reply::Changed(hints) = trial
            .parent_events(&f.binding, f.binding.parent)
            .poll(ticket, Duration::from_secs(1))
            .unwrap()
        else {
            panic!("expected one committed report")
        };
        assert_eq!(
            hints,
            [events::Hint {
                cursor: published.versions.run - 1,
                run: published.versions.run,
                notice: events::Notice::Report(report.head),
            }]
        );
        if !ready_first {
            trial.apply(f.ready(), None).unwrap();
        }
        let read = f.collect(&mut trial);
        let delivered = read.snapshot().report().unwrap();
        assert!(read.snapshot().ready() && delivered.value == digest(&digits));
        assert!(read.answer() == Some(&digits));
        let bytes = f.completion(&read);
        let result = trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
        assert_eq!(result.phase, Phase::Synthesizing);
        assert_eq!(
            result.versions,
            Versions {
                run: 13,
                plan: Some(3),
                task: Some(9)
            }
        );
        let publication = f.synthesize(&mut trial);
        assert_eq!(f.finish(&mut trial, &publication).phase, Phase::Complete);
        assert!(matches!(trial.source, Source::Closed));
        assert!(trial.run.state.occupied());
        assert!(fs::read(f.file()).unwrap() == f.line);
    }
}

fn deny_read(trial: &mut Trial, admission: ReadAdmission<'_>) -> Refusal {
    let before = trial.run.state.clone();
    let Err(reason) = trial.read(admission) else {
        panic!("unexpected disclosure");
    };
    assert_eq!(trial.run.state, before);
    reason
}

fn first_receipt(trial: &mut Trial, request: Submission<'_>, root: HeldDir) -> Vec<u8> {
    let reply = trial.submit(request, Some(root)).unwrap();
    assert!(!reply.replayed);
    reply.body.to_vec()
}

fn expect_replay(trial: &mut Trial, request: Submission<'_>, original: &[u8]) {
    let before = trial.run.state.clone();
    let reply = trial.submit(request, None).unwrap();
    assert!(reply.replayed && reply.body == original);
    assert_eq!(trial.run.state, before);
}

fn deny_report(trial: &mut Trial, request: Submission<'_>, root: Option<HeldDir>) -> Refusal {
    let before = trial.run.state.clone();
    let Err(reason) = trial.submit(request, root) else {
        panic!("unexpected report receipt");
    };
    assert_eq!(trial.run.state, before);
    reason
}

fn deny_step(trial: &mut Trial, event: Event<'_>, root: Option<HeldDir>) -> Refusal {
    let before = trial.run.state.clone();
    let reason = trial.apply(event, root).unwrap_err();
    assert_eq!(trial.run.state, before);
    reason
}

#[test]
fn unsupported_hosts_cannot_start_a_trial() {
    for os in ["windows", "freebsd", "unknown", ""] {
        assert_eq!(check_platform(os), Err(Refusal::Unauthorized));
    }
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        let f = Fixture::fresh();
        assert!(matches!(Trial::new(f.scope()), Err(Refusal::Unauthorized)));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn only_the_granted_spawn_pins_and_only_its_confirmed_child_reads() {
    let f = Fixture::fresh();
    let dir = f.open();
    let events = f.launch();
    let mut trial = f.after(2);
    deny_step(&mut trial, events[3], None);
    deny_step(&mut trial, events[7], Some(f.open()));
    deny_read(&mut trial, f.admission(&dir));
    assert!(!trial.run.state.occupied());

    let mut trial = f.after(7);
    let wrong = Evidence::Grant {
        approved: &f.binding,
        approval: id(99),
    };
    deny_step(&mut trial, f.event(wrong, events[7].action), Some(f.open()));
    assert!(matches!(trial.source, Source::Waiting(_)));
    trial.apply(events[7], Some(f.open())).unwrap();
    deny_read(&mut trial, f.admission(&dir));
    let interrupted = f.event(
        Evidence::Owner,
        Action::Interrupted(f.child.assignment.attempt),
    );
    trial.apply(interrupted, None).unwrap();
    assert!(matches!(trial.source, Source::Closed));
    assert_eq!(trial.run.state.launch, Launch::SpawnUnknown(f.child));
    assert!(trial.run.state.occupied());
    deny_read(&mut trial, f.admission(&dir));
    deny_step(&mut trial, events[8], None);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn loss_of_the_independently_observed_identity_closes_the_read() {
    let f = Fixture::fresh();
    let dir = f.open();
    let adm = || f.admission(&dir);
    let reject = |admission: ReadAdmission<'_>| {
        let mut trial = f.after(9);
        assert_eq!(deny_read(&mut trial, admission), Refusal::Unauthorized);
        assert!(matches!(trial.source, Source::Closed));
        deny_read(&mut trial, adm());
        assert!(trial.run.state.occupied());
    };
    let binding_changes: &[fn(&mut Binding)] = &[
        |b| b.run = id(99),
        |b| b.workspace = id(99),
        |b| b.lease = id(99),
        |b| b.sidecar = id(99),
        |b| b.repository = id(99),
        |b| b.source_tree = id(99),
        |b| b.parent.generation = id(99),
        |b| b.plan.task = id(99),
        |b| b.plan.destination = id(99),
        |b| b.plan.configuration = id(99),
        |b| b.plan.input = id(99),
        |b| b.plan.revision = 2,
    ];
    for change in binding_changes {
        let mut current = f.binding;
        change(&mut current);
        reject(ReadAdmission {
            current: &current,
            ..adm()
        });
    }
    reject(ReadAdmission {
        approval: id(99),
        ..adm()
    });
    let child_changes: &[fn(&mut Child)] = &[
        |c| c.assignment.attempt.child_session = id(99),
        |c| c.assignment.attempt.reservation = id(99),
        |c| c.assignment.attempt.frozen_task = 3,
        |c| c.assignment.allocation = id(99),
        |c| c.assignment.attachment = id(99),
        |c| c.generation = id(99),
    ];
    for change in child_changes {
        let mut child = f.child;
        change(&mut child);
        reject(ReadAdmission { child, ..adm() });
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn lost_binding_at_publication_cannot_be_restored_by_a_later_observation() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    let changed = Binding {
        lease: id(99),
        ..f.binding
    };
    let bytes = f.bytes(7);
    let publish = f.submission(&bytes);
    deny_report(
        &mut trial,
        Submission {
            current: &changed,
            ..publish
        },
        Some(f.open()),
    );
    assert!(matches!(trial.source, Source::Closed));
    deny_report(&mut trial, publish, Some(f.open()));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn failed_pin_never_retries_or_advances_spawn() {
    for bytes in [
        None,
        Some(vec![]),
        Some(vec![b'0'; 32]),
        Some(vec![b'0'; 34]),
    ] {
        let f = Fixture::fresh();
        let mut trial = f.after(7);
        if let Some(contents) = bytes {
            fs::write(f.file(), contents).unwrap();
        } else {
            fs::remove_file(f.file()).unwrap();
        }
        let spawn = f.launch()[7];
        assert_eq!(deny_step(&mut trial, spawn, Some(f.open())), Refusal::Stale);
        fs::write(f.file(), f.line).unwrap();
        assert!(matches!(trial.source, Source::Closed));
        deny_step(&mut trial, spawn, Some(f.open()));
        assert!(trial.run.state.occupied());
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn syntax_and_approved_line_digest_are_independent_requirements() {
    for (index, bad) in [(0, b'A'), (19, b'g'), (31, 0xff), (32, b'\r')] {
        let mut f = Fixture::fresh();
        f.line[index] = bad;
        fs::write(f.file(), f.line).unwrap();
        // Scope deliberately contains the digest of the malformed line.
        let mut trial = f.after(9);
        assert_eq!(
            deny_read(&mut trial, f.admission(&f.open())),
            Refusal::Stale
        );
        assert!(matches!(trial.source, Source::Closed));
    }

    let f = Fixture::fresh();
    let other = Fixture::fresh();
    fs::write(f.file(), other.line).unwrap();
    let mut trial = f.after(9);
    assert_eq!(
        deny_read(&mut trial, f.admission(&f.open())),
        Refusal::Stale
    );
    assert!(matches!(trial.source, Source::Closed));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn losing_the_original_before_read_or_first_report_is_permanent() {
    use std::os::unix::fs::symlink;

    enum Change {
        Directory,
        EqualCopy,
        Missing,
        Link,
        Alias,
        NonFile,
        Rewrite,
    }
    for publish in [false, true] {
        for change in [
            Change::Directory,
            Change::EqualCopy,
            Change::Missing,
            Change::Link,
            Change::Alias,
            Change::NonFile,
            Change::Rewrite,
        ] {
            let f = Fixture::fresh();
            let mut trial = f.after(9);
            if publish {
                trial.read(f.admission(&f.open())).unwrap();
            }
            let saved = tempfile::tempdir().unwrap();
            let original = saved.path().join("original");
            match change {
                Change::Directory => {
                    fs::rename(f.root.path(), &original).unwrap();
                    fs::create_dir(f.root.path()).unwrap();
                    fs::write(f.file(), f.line).unwrap();
                }
                Change::Alias => fs::hard_link(f.file(), &original).unwrap(),
                Change::Rewrite => {
                    let mut line = f.line;
                    line[0] = if line[0] == b'0' { b'1' } else { b'0' };
                    fs::write(f.file(), line).unwrap();
                }
                _ => {
                    fs::rename(f.file(), &original).unwrap();
                    match change {
                        Change::EqualCopy => fs::write(f.file(), f.line).unwrap(),
                        Change::Missing => {}
                        Change::Link => symlink(&original, f.file()).unwrap(),
                        Change::NonFile => fs::create_dir(f.file()).unwrap(),
                        _ => unreachable!(),
                    }
                }
            }
            let bytes = f.bytes(7);
            let event = f.submission(&bytes);
            let reason = if publish {
                deny_report(&mut trial, event, Some(f.open()))
            } else {
                deny_read(&mut trial, f.admission(&f.open()))
            };
            assert_eq!(reason, Refusal::Stale);
            assert_eq!(format!("{reason:?}"), "Stale");
            assert!(matches!(trial.source, Source::Closed));
            assert!(trial.run.state.occupied());
            assert!(trial.run.state.report.is_none());
            if !matches!(change, Change::Rewrite) {
                let path = if original.is_dir() {
                    original.join("challenge.txt")
                } else {
                    original
                };
                assert!(fs::read(path).unwrap() == f.line);
            }
            deny_read(&mut trial, f.admission(&f.open()));
            deny_report(&mut trial, event, Some(f.open()));
            trial
                .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
                .unwrap();
            assert!(!trial.run.state.occupied());
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_missing_directory_observation_never_falls_back_to_the_held_directory() {
    let f = Fixture::fresh();
    for count in [7, 9] {
        let mut trial = f.after(count);
        if count == 9 {
            trial.read(f.admission(&f.open())).unwrap();
        }
        let deny = |trial: &mut Trial, root| {
            if count == 7 {
                deny_step(trial, f.launch()[7], root)
            } else {
                deny_report(trial, f.submission(&f.bytes(7)), root)
            }
        };
        assert_eq!(deny(&mut trial, None), Refusal::Stale);
        assert!(matches!(trial.source, Source::Closed));
        deny(&mut trial, Some(f.open()));
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn parent_collection_cannot_ignore_a_changed_file_trial_binding() {
    #[derive(Debug)]
    enum Operation {
        Read,
        Wait,
        Poll,
    }
    let f = Fixture::fresh();
    let changed = Binding {
        lease: id(90),
        ..f.binding
    };
    let parent = f.binding.parent;
    for read in [false, true] {
        for operation in [Operation::Read, Operation::Wait, Operation::Poll] {
            let mut trial = f.after(9);
            let before = trial.run.state.clone();
            if read {
                trial.read(f.admission(&f.open())).unwrap();
            }
            let start = f.snapshot(&mut trial);
            match operation {
                Operation::Read => assert_eq!(
                    trial
                        .parent_events(&changed, parent)
                        .snapshot()
                        .unwrap_err(),
                    Refusal::Stale
                ),
                Operation::Wait => assert_eq!(
                    trial
                        .parent_events(&changed, parent)
                        .wait(start.cursor(), Duration::ZERO, 1)
                        .unwrap_err(),
                    Refusal::Stale
                ),
                Operation::Poll => {
                    let events::Reply::Pending(ticket) = trial
                        .parent_events(&f.binding, parent)
                        .wait(start.cursor(), Duration::ZERO, 1)
                        .unwrap()
                    else {
                        panic!("expected a pending parent wait")
                    };
                    assert!(matches!(
                        trial
                            .parent_events(&changed, parent)
                            .poll(ticket, Duration::ZERO),
                        Ok(events::Reply::Revoked)
                    ));
                }
            }
            assert!(matches!(trial.source, Source::Closed), "{operation:?}");
            assert_eq!(trial.run.state, before);
            deny_read(&mut trial, f.admission(&f.open()));
            deny_report(&mut trial, f.submission(&f.bytes(7)), Some(f.open()));
            assert!(trial.run.state.occupied());
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_report_rejected_by_the_file_check_still_uses_one_request() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    let start = f.snapshot(&mut trial);
    let bytes = f.bytes(7);
    let report = f.submission(&bytes);
    for _ in 0..10 {
        assert_eq!(
            deny_report(&mut trial, report, Some(f.open())),
            Refusal::OutOfOrder
        );
    }
    trial.read(f.admission(&f.open())).unwrap();
    assert_eq!(
        deny_report(&mut trial, report, Some(f.open())),
        Refusal::RateLimited
    );

    assert!(matches!(
        trial
            .parent_events(&f.binding, f.binding.parent)
            .wait(start.cursor(), Duration::ZERO, 0),
        Ok(events::Reply::NoChange)
    ));

    // A second child in the same workspace has its own allowance.
    let other = Fixture::fresh();
    let mut independent = other.after(9);
    independent.read(other.admission(&other.open())).unwrap();
    independent
        .submit(other.submission(&other.bytes(7)), Some(other.open()))
        .unwrap();
    assert_eq!(
        deny_report(&mut trial, report, Some(f.open())),
        Refusal::RateLimited
    );

    let later = Submission {
        now: Duration::from_secs(60),
        ..report
    };
    let receipt = first_receipt(&mut trial, later, f.open());
    assert_eq!(trial.run.state.versions.run, 11);
    expect_replay(&mut trial, later, &receipt);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_report_needs_the_read_and_the_parent_still_needs_readiness() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    let bytes = f.bytes(7);
    let submission = f.submission(&bytes);
    deny_report(&mut trial, submission, Some(f.open()));
    trial.read(f.admission(&f.open())).unwrap();
    assert_eq!(
        deny_read(&mut trial, f.admission(&f.open())),
        Refusal::Conflict
    );
    let stale = f.bytes(6);
    assert_eq!(
        deny_report(&mut trial, f.submission(&stale), Some(f.open())),
        Refusal::Stale
    );
    let other = Fixture::fresh();
    let foreign = other.bytes(7);
    deny_report(&mut trial, f.submission(&foreign), Some(f.open()));
    let receipt = first_receipt(&mut trial, submission, f.open());
    assert!(
        matches!(&trial.source, Source::Accepted { request, .. } if request.as_ref() == submission.request)
    );
    let unready = f.collect(&mut trial);
    let early = f.completion(&unready);
    assert_eq!(
        deny_result(&mut trial, f.returning(Some(&unready), &early)),
        Refusal::Stale
    );
    trial.apply(f.ready(), None).unwrap();
    let read = f.collect(&mut trial);
    let bytes = f.completion(&read);
    for (snapshot, request) in [(&unready, &bytes), (&read, &early)] {
        assert_eq!(
            deny_result(&mut trial, f.returning(Some(snapshot), request)),
            Refusal::Stale
        );
    }
    let wrong = canonical(&f.coordination(
        8,
        "completed",
        std::str::from_utf8(&other.line[..32]).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        deny_result(&mut trial, f.returning(Some(&read), &wrong)),
        Refusal::Stale
    );

    // An exact replay is a receipt lookup after authority checks. The entry
    // no longer exists, and the live task version has advanced.
    fs::remove_file(f.file()).unwrap();
    expect_replay(&mut trial, submission, &receipt);
    let mut changed = f.request(7);
    changed["report"]["limitations"] = json!(["changed"]);
    seal(&mut changed);
    assert_eq!(
        deny_report(
            &mut trial,
            f.submission(&canonical(&changed).unwrap()),
            None
        ),
        Refusal::Conflict
    );
    let stale_child = Submission {
        child: other.child,
        ..submission
    };
    assert_eq!(
        deny_report(&mut trial, stale_child, None),
        Refusal::Unauthorized
    );
    trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    assert!(trial.run.state.occupied());
    trial
        .apply(f.event(Evidence::Owner, Action::Ended(f.child)), None)
        .unwrap();
    deny_report(&mut trial, submission, None);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_first_admitted_answer_cannot_be_corrected_after_a_mismatch() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    let mut wrong = f.request(7);
    let first = if f.line[0] == b'a' { 'b' } else { 'a' };
    wrong["report"]["findings"][0]["answer"] = json!(first.to_string().repeat(32));
    seal(&mut wrong);
    assert_eq!(
        deny_report(
            &mut trial,
            f.submission(&canonical(&wrong).unwrap()),
            Some(f.open())
        ),
        Refusal::Conflict
    );
    assert!(matches!(trial.source, Source::Closed));
    deny_report(&mut trial, f.submission(&f.bytes(7)), Some(f.open()));
    assert!(trial.run.state.occupied());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn readiness_alone_and_a_report_from_another_trial_cannot_finish() {
    let f = Fixture::fresh();
    let other = Fixture::fresh();
    let mut trial = f.after(9);
    trial.apply(f.ready(), None).unwrap();
    let read = f.collect(&mut trial);
    assert!(read.answer().is_none());
    let guessed =
        canonical(&f.coordination(8, "completed", std::str::from_utf8(&f.line[..32]).unwrap()))
            .unwrap();
    assert_eq!(
        deny_result(&mut trial, f.returning(Some(&read), &guessed)),
        Refusal::Stale
    );
    deny_report(&mut trial, f.submission(&f.bytes(8)), Some(f.open()));
    trial.read(f.admission(&f.open())).unwrap();
    let foreign = other.bytes(8);
    deny_report(&mut trial, other.submission(&foreign), Some(other.open()));
    assert!(trial.run.state.report.is_none());
    assert!(trial.run.state.result.is_none());
    assert!(trial.run.state.occupied());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn loss_closes_both_unread_and_read_files_without_releasing_a_live_slot() {
    let f = Fixture::fresh();
    let owner = |action| f.event(Evidence::Owner, action);
    let cancel = f.main(Review {
        context: id(30),
        expected_run: 10,
        input: f.binding.plan.input,
        target: Target::Cancel(id(31)),
    });
    for event in [
        owner(Action::ParentLost(f.binding.parent)),
        owner(Action::WorkspaceLost),
        owner(Action::Ended(f.child)),
        cancel,
    ] {
        for read in [false, true] {
            let mut trial = f.after(9);
            if read {
                trial.read(f.admission(&f.open())).unwrap();
            }
            trial.apply(event, None).unwrap();
            assert!(matches!(trial.source, Source::Closed));
            assert_eq!(
                trial.run.state.occupied(),
                !matches!(event.action, Action::Ended(_))
            );
            deny_read(&mut trial, f.admission(&f.open()));
            deny_report(&mut trial, f.submission(&f.bytes(7)), Some(f.open()));
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_blocked_result_closes_the_file_and_keeps_cancellation_available() {
    let f = Fixture::fresh();
    let mut trial = f.after(9);
    trial.read(f.admission(&f.open())).unwrap();
    trial.apply(f.ready(), None).unwrap();
    let read = f.collect(&mut trial);
    let bytes = canonical(&f.coordination(8, "blocked", "No usable answer")).unwrap();
    trial.coordinate(f.returning(Some(&read), &bytes)).unwrap();
    assert!(matches!(trial.source, Source::Closed));
    deny_report(&mut trial, f.submission(&f.bytes(8)), Some(f.open()));
    let cancel = f.main(Review {
        context: id(30),
        expected_run: 12,
        input: f.binding.plan.input,
        target: Target::Cancel(id(31)),
    });
    assert_eq!(trial.apply(cancel, None).unwrap().phase, Phase::Cancelled);
    assert!(trial.run.state.occupied());
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn spawn_never_pins_a_link_or_an_alias_even_when_the_line_matches() {
    use std::os::unix::fs::symlink;

    for hard_link in [false, true] {
        let f = Fixture::fresh();
        let original = f.root.path().join("original");
        fs::rename(f.file(), &original).unwrap();
        if hard_link {
            fs::hard_link(&original, f.file()).unwrap();
        } else {
            symlink(&original, f.file()).unwrap();
        }
        let mut trial = f.after(7);
        assert_eq!(
            deny_step(&mut trial, f.launch()[7], Some(f.open())),
            Refusal::Stale
        );
        assert!(matches!(trial.source, Source::Closed));
        assert!(fs::read(original).unwrap() == f.line);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn dropping_a_trial_cannot_restore_the_read_from_a_report_or_file() {
    let f = Fixture::fresh();
    {
        let mut original = f.after(9);
        original.read(f.admission(&f.open())).unwrap();
    }
    let mut fresh = f.trial();
    deny_read(&mut fresh, f.admission(&f.open()));
    deny_step(&mut fresh, f.launch()[8], None);
    deny_report(&mut fresh, f.submission(&f.bytes(7)), Some(f.open()));
    assert!(fresh.run.state.report.is_none());
    assert!(fs::read(f.file()).unwrap() == f.line);
}
