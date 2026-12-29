//! A point-in-time check of the original owner's direct program. The
//! disposable owner is test-only. No request can select or open a program.
use crate::held_dir::{identity, stamp, HeldDir, Stamp};
use crate::session_location::normalize_windows_path;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

// Same read ceiling as the native inference executable check. No buffers
// sized by the file, and a growing file cannot extend the read.
const MAX_EXECUTABLE_BYTES: u64 = 1024 * 1024 * 1024;

pub(super) struct Executable {
    pub(super) program: String,
    directory: HeldDir,
    original: File,
    pinned: Stamp,
}

// HeldDir refuses a linked final component. Require the complete spelling
// too, so a link higher up the path cannot stand in for the approved root.
fn program_directory(program: &str) -> Option<(HeldDir, &str)> {
    let path = Path::new(program);
    let parent = path.parent()?;
    let name = path.file_name()?.to_str()?;
    let canonical = parent.canonicalize().ok()?.join(name);
    if normalize_windows_path(canonical.to_str()?) != program {
        return None;
    }
    Some((HeldDir::open(parent).ok()?, name))
}

impl Executable {
    #[cfg(test)]
    pub(super) fn hold(program: &str) -> Option<Self> {
        let (directory, name) = program_directory(program)?;
        let original = directory.open_file(name).ok()??;
        Some(Self {
            program: program.to_owned(),
            directory,
            pinned: stamp(&original).ok()?,
            original,
        })
    }

    pub(super) fn current_name(&self) -> Option<&str> {
        let (current, name) = program_directory(&self.program)?;
        (identity(current.file()).ok()? == identity(self.directory.file()).ok()?
            && self.directory.entry(name).ok()? == Some(self.pinned.identity)
            && stamp(&self.original).ok()? == self.pinned)
            .then_some(name)
    }

    // Reopen relative to the held directory for an independent file cursor.
    // Check the path and both handles on each side of the actual read.
    pub(super) fn verify(&self, digest: &str) -> Option<()> {
        let name = self.current_name()?;
        let file = self.directory.open_file(name).ok()??;
        if stamp(&file).ok()? != self.pinned {
            return None;
        }
        let actual = read_digest(&file, self.pinned.len)?;
        self.current_name()?;
        (stamp(&file).ok()? == self.pinned && actual == digest).then_some(())
    }
}

fn read_digest(reader: impl Read, length: u64) -> Option<String> {
    if !(1..=MAX_EXECUTABLE_BYTES).contains(&length) {
        return None;
    }
    let mut hash = Sha256::new();
    let copied = io::copy(&mut reader.take(length + 1), &mut hash).ok()?;
    (copied == length).then(|| hex::encode(hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskmaster::root_bootstrap::wire::hash;

    #[test]
    fn executable_read_is_bounded_and_requires_exact_length() {
        let bytes = &[0x5a; 32769][..];
        assert_eq!(read_digest(bytes, bytes.len() as u64), Some(hash(bytes)));
        assert!(read_digest(bytes, bytes.len() as u64 + 1).is_none());
        assert!(read_digest(io::empty(), 0).is_none());
        let mut growing = bytes;
        assert!(read_digest(&mut growing, 32).is_none());
        assert_eq!(growing.len(), bytes.len() - 33);
        let mut oversized = bytes;
        assert!(read_digest(&mut oversized, MAX_EXECUTABLE_BYTES + 1).is_none());
        assert_eq!(oversized.len(), bytes.len());
    }

    #[cfg(unix)]
    #[test]
    fn the_same_program_through_a_link_is_not_the_approved_path() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("bin")).unwrap();
        let program = root.join("bin/codex");
        let alias = root.join("alias");
        std::fs::write(&program, b"fixture").unwrap();
        symlink(&program, &alias).unwrap();
        assert!(Executable::hold(alias.to_str().unwrap()).is_none());
        let linked_root = root.join("link");
        symlink(&root, &linked_root).unwrap();
        let alias = linked_root.join("bin/codex");
        assert!(Executable::hold(alias.to_str().unwrap()).is_none());
    }
}
