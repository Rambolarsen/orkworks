//! Private one-file qualification for an original research attempt.
//! The fixture supplies the approved scope and fresh observations. There is
//! no recovery by pathname and no durable or native authority here.
use super::*;
use crate::held_dir::{identity, stamp, HeldDir, Identity, Stamp};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
};

mod collection;
mod completion;
mod preparation;
mod submission;
#[cfg(test)]
mod tests;

// One original research task, one selected report, no review tasks or execution.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ChallengeScope {
    pub(super) binding: Binding,
    pub(super) parent_attachment: Id,
    // Binds both complete ordered role startups, including automatic inputs.
    pub(super) startup: Id,
    pub(super) group: Id,
    // Digest of the full approved line, including LF.
    pub(super) digest: Id,
    pub(super) report: ReportScope,
}

// The fixture supplies the reviewed labels as SHA-256 of their original text.
// The reservation's identifier and its source digest are distinct facts.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ReportScope {
    pub(super) plan_id: Id,
    pub(super) question_id: Id,
    pub(super) reference_id: Id,
    pub(super) revision: Id,
    pub(super) reservation_id: Id,
    pub(super) reservation: Id,
}

#[derive(Clone, Copy)]
pub(super) struct Submission<'a> {
    pub(super) current: &'a Binding,
    pub(super) child: Child,
    pub(super) now: Duration,
    // The owner supplies the next input revision independently of the child.
    pub(super) input: Id,
    pub(super) request: &'a [u8],
}

// Only the closed v1 body belongs to the child. The trial distinguishes a
// replay locally and never sends a response or asserts a durable commit.
pub(super) struct ReportReply<'a> {
    pub(super) body: &'a [u8],
    pub(super) replayed: bool,
}

pub(super) struct ReadAdmission<'a> {
    pub(super) current: &'a Binding,
    pub(super) approval: Id,
    pub(super) child: Child,
    pub(super) root: &'a HeldDir,
}

// Only an authorized read can pair the answer with a current snapshot.
// Avoid Debug or Clone on anything carrying the disclosed text.
pub(super) struct Collection {
    snapshot: events::Snapshot,
    answer: Option<[u8; 32]>,
}

impl Collection {
    pub(super) fn snapshot(&self) -> &events::Snapshot {
        &self.snapshot
    }

    pub(super) fn answer(&self) -> Option<&[u8; 32]> {
        self.answer.as_ref()
    }
}

pub(super) struct ParentResult<'a> {
    pub(super) current: &'a Binding,
    pub(super) parent: Runtime,
    pub(super) now: Duration,
    pub(super) read: Option<&'a Collection>,
    pub(super) request: &'a [u8],
}

pub(super) struct Trial {
    run: ResearchRun,
    source: Source,
    report_scope: ReportScope,
    parent_record: collection::Record,
    parent_attachment: Id,
    completion: completion::Record,
}

enum Source {
    Unprepared {
        digest: Id,
        startup: Id,
        group: Id,
    },
    Preparing(Box<preparation::Pending>),
    // Only the original handoff can make the file eligible for pinning.
    Waiting(Id),
    Held {
        file: ChallengeFile,
        answer: Option<Id>,
    },
    // The original request and reply share one lifetime outside decision
    // state, snapshots, event hints and diagnostics.
    Accepted {
        request: Box<[u8]>,
        receipt: Box<[u8]>,
    },
    Closed,
}

impl Trial {
    // A changed host observation ends custody even on a failed read or
    // pending poll. A wrong caller alone cannot close the original file.
    fn observe_binding(&mut self, current: &Binding) -> bool {
        if *current != self.run.state.binding {
            self.source = Source::Closed;
            self.parent_record = collection::Record::Revoked;
            self.completion = completion::Record::Empty;
            return false;
        }
        true
    }

    pub(super) fn parent_events<'a>(
        &'a mut self,
        current: &'a Binding,
        parent: Runtime,
    ) -> events::ParentEvents<'a> {
        self.observe_binding(current);
        self.run.parent_events(current, parent)
    }

    pub(super) fn new(scope: ChallengeScope) -> Result<Self, Refusal> {
        check_platform(std::env::consts::OS)?;
        Ok(Self {
            run: ResearchRun::new(scope.binding)?,
            source: Source::Unprepared {
                digest: scope.digest,
                startup: scope.startup,
                group: scope.group,
            },
            report_scope: scope.report,
            parent_record: collection::Record::Waiting,
            parent_attachment: scope.parent_attachment,
            completion: completion::Record::Empty,
        })
    }

    pub(super) fn apply(
        &mut self,
        event: Event<'_>,
        root: Option<HeldDir>,
    ) -> Result<Decision, Refusal> {
        if !self.observe_binding(event.current) {
            return Err(Refusal::Stale);
        }
        // This trial has its own input and custody contract. A delivered
        // retained-input assignment cannot qualify a different file.
        // Only the complete child and parent requests can produce these decisions.
        if event.startup.is_some()
            || matches!(
                event.action,
                Action::Launch(_, Step::Prepare(_))
                    | Action::Publish(_)
                    | Action::Coordinate(_)
                    | Action::Synthesize { .. }
                    | Action::Ui(Review {
                        target: Target::FinishResearch(_),
                        ..
                    })
            )
        {
            return Err(Refusal::Unauthorized);
        }
        // An interruption while saving or waiting to spawn closes the
        // one-file attempt. Keep the last proven launch state and its slot.
        let state = &self.run.state;
        let interrupted = matches!(
            (event.evidence, event.action),
            (Evidence::Owner, Action::Interrupted(attempt))
                if state.attempt == Some(attempt) && state.grant_eligible()
                    && matches!(state.launch, Launch::Allocated(_) | Launch::Prepared(_))
        );
        let (next, decision) = if interrupted {
            self.source = Source::Closed;
            self.run.stage(event.action, |next| {
                next.phase = Phase::Blocked;
                next.advance(Change::Task)
            })?
        } else {
            self.run.staged(event.evidence, event.action)?
        };
        match event.action {
            Action::Reserve { reservation, .. } if reservation != self.report_scope.reservation => {
                return Err(Refusal::Unauthorized);
            }
            Action::Launch(_, Step::Spawn(_)) => self.pin(root)?,
            _ => {}
        }
        self.install(next);
        Ok(decision)
    }

    fn install(&mut self, next: RunState) {
        if next.workspace_lost || !next.parent_present || next.phase == Phase::Cancelled {
            self.completion = completion::Record::Empty;
        }
        if next.closed() || next.workspace_lost || !next.parent_present {
            self.parent_record = collection::Record::Revoked;
        }
        if next.closed()
            || next.workspace_lost
            || matches!(next.launch, Launch::Ended(_))
            || (matches!(
                self.source,
                Source::Preparing(_) | Source::Waiting(_) | Source::Held { .. }
            ) && !next.grant_eligible())
        {
            self.source = Source::Closed;
        }
        self.run.state = next;
    }

    fn pin(&mut self, root: Option<HeldDir>) -> Result<(), Refusal> {
        let Source::Waiting(digest) = std::mem::replace(&mut self.source, Source::Closed) else {
            return Err(Refusal::OutOfOrder);
        };
        let file =
            ChallengeFile::pin(root.ok_or(Refusal::Stale)?, digest).map_err(|_| Refusal::Stale)?;
        self.source = Source::Held { file, answer: None };
        Ok(())
    }

    pub(super) fn read(&mut self, admission: ReadAdmission<'_>) -> Result<[u8; 32], Refusal> {
        if !self.observe_binding(admission.current) {
            return Err(Refusal::Unauthorized);
        }
        let Launch::Running(child) = self.run.state.launch else {
            return Err(Refusal::Unauthorized);
        };
        if !self.run.state.has_grant(admission.approval) || child != admission.child {
            if matches!(self.source, Source::Held { .. }) {
                self.source = Source::Closed;
            }
            return Err(Refusal::Unauthorized);
        }
        let Source::Held { file, answer } = &mut self.source else {
            return Err(Refusal::OutOfOrder);
        };
        if answer.is_some() {
            return Err(Refusal::Conflict);
        }
        let Ok(digits) = file.verify(admission.root) else {
            self.source = Source::Closed;
            return Err(Refusal::Stale);
        };
        *answer = Some(Id(Sha256::digest(digits).into()));
        Ok(digits)
    }

    pub(super) fn submit(
        &mut self,
        submission: Submission<'_>,
        root: Option<HeldDir>,
    ) -> Result<ReportReply<'_>, Refusal> {
        if !self.observe_binding(submission.current) {
            return Err(Refusal::Stale);
        }
        let mut published = None;
        let (next, _) = self
            .run
            .stage_report(submission.child, submission.now, |state| {
                let (report, publication) =
                    self.source
                        .project(state, &self.report_scope, submission, root.as_ref())?;
                published = publication;
                Ok(report)
            })?;
        let replayed = published.is_none();
        if let Some(publication) = published {
            self.parent_record = collection::Record::Answer(publication.answer);
            self.completion = completion::Record::Report(publication.citation);
            self.source = Source::Accepted {
                request: submission.request.into(),
                receipt: publication.receipt,
            };
        }
        let Source::Accepted { receipt, .. } = &self.source else {
            return Err(Refusal::Conflict);
        };
        self.run.state = next;
        Ok(ReportReply {
            body: receipt,
            replayed,
        })
    }
}

fn check_platform(os: &str) -> Result<(), Refusal> {
    match os {
        "linux" | "macos" => Ok(()),
        _ => Err(Refusal::Unauthorized),
    }
}

const NAME: &str = "challenge.txt";

struct ChallengeFile {
    root: HeldDir,
    directory: Identity,
    original: File,
    pinned: Stamp,
    digest: Id,
}

impl ChallengeFile {
    fn open(root: &HeldDir) -> io::Result<File> {
        root.open_file(NAME)?.ok_or(io::ErrorKind::NotFound.into())
    }

    fn pin(root: HeldDir, digest: Id) -> io::Result<Self> {
        let directory = identity(root.file())?;
        let original = Self::open(&root)?;
        let pinned = stamp(&original)?;
        if pinned.len != 33 || root.entry(NAME)? != Some(pinned.identity) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            root,
            directory,
            original,
            pinned,
            digest,
        })
    }

    fn check(&self, opened: &File) -> io::Result<()> {
        if stamp(&self.original)? != self.pinned
            || stamp(opened)? != self.pinned
            || self.root.entry(NAME)? != Some(self.pinned.identity)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    fn verify(&self, observed: &HeldDir) -> io::Result<[u8; 32]> {
        if identity(observed.file())? != self.directory {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut file = Self::open(&self.root)?;
        self.check(&file)?;
        let mut line = [0; 33];
        file.read_exact(&mut line)?;
        let eof = file.read(&mut [0])? == 0;
        self.check(&file)?;
        let Some((digits, [b'\n'])) = line.split_first_chunk::<32>() else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if !eof
            || !digits
                .iter()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || Id(Sha256::digest(line).into()) != self.digest
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(*digits)
    }
}
