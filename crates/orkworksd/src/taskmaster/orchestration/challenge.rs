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

#[cfg(test)]
mod tests;

pub(super) struct ChallengeScope {
    pub(super) binding: Binding,
    // Digest of the full approved line, including LF.
    pub(super) digest: Id,
}

pub(super) struct ReadAdmission<'a> {
    pub(super) current: &'a Binding,
    pub(super) approval: Id,
    pub(super) child: Child,
    pub(super) root: &'a HeldDir,
}

pub(super) struct Trial {
    run: ResearchRun,
    source: Source,
}

enum Source {
    Waiting(Id),
    Held {
        file: ChallengeFile,
        answer: Option<Id>,
    },
    Closed,
}

impl Trial {
    // A changed host observation ends custody even on a failed read or
    // pending poll. A wrong caller alone cannot close the original file.
    fn observe_binding(&mut self, current: &Binding) -> bool {
        if *current != self.run.state.binding {
            self.source = Source::Closed;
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
            source: Source::Waiting(scope.digest),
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
        if event.startup.is_some() {
            return Err(Refusal::Unauthorized);
        }
        let (next, decision) = self.run.staged(event.evidence, event.action)?;
        match event.action {
            Action::Launch(_, Step::Spawn(_)) => self.pin(root)?,
            Action::Publish(report) if self.run.state.report.is_none() => {
                self.check_report(report, root.as_ref())?;
            }
            _ => {}
        }
        if matches!(self.source, Source::Held { .. })
            && (!next.grant_eligible() || matches!(next.launch, Launch::Ended(_)))
        {
            self.source = Source::Closed;
        }
        self.run.state = next;
        Ok(decision)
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
        let Launch::Running(child) = self.run.state.launch else {
            return Err(Refusal::Unauthorized);
        };
        // The host supplies all three observations. A mismatch cannot be
        // repaired by presenting the original identifiers a second time.
        if self.run.state.binding != *admission.current
            || !self.run.state.has_grant(admission.approval)
            || child != admission.child
        {
            self.source = Source::Closed;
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

    fn check_report(&mut self, report: Report, root: Option<&HeldDir>) -> Result<(), Refusal> {
        let Source::Held {
            file,
            answer: Some(answer),
        } = &self.source
        else {
            return Err(Refusal::OutOfOrder);
        };
        // Once an admitted report reaches the answer check, success or
        // failure retires the handles. Only the decision receipt can replay.
        let verified = match root {
            _ if *answer != report.value => Err(Refusal::Conflict),
            Some(dir) if file.verify(dir).is_ok() => Ok(()),
            _ => Err(Refusal::Stale),
        };
        self.source = Source::Closed;
        verified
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
