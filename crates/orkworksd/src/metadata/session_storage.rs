//! Which owner holds a workspace's ordinary sessions, and the only route to
//! the legacy JSON record directories.
//!
//! The selection is made once, at workspace open, and never changes for an open
//! store. After activation the JSON records are not current, so reads are
//! refused as well as writes: a stale record must not look like a live one, and
//! an unreadable store must not look like an empty one.
use std::{
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionStorage {
    LegacyJson,
    /// Not selected by any production path until activated workspaces can open.
    #[cfg_attr(not(test), allow(dead_code))]
    ActivatedSql,
}

/// Typed payload of every refusal. Its `io::ErrorKind` is `Unsupported`, never
/// `NotFound`, so callers cannot mistake it for an absent record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JsonSessionsRefused;

impl std::fmt::Display for JsonSessionsRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON session records are not authoritative in this workspace")
    }
}

impl std::error::Error for JsonSessionsRefused {}

impl SessionStorage {
    pub(crate) fn require_json(self) -> io::Result<()> {
        match self {
            Self::LegacyJson => Ok(()),
            Self::ActivatedSql => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                JsonSessionsRefused,
            )),
        }
    }
}

/// A legacy record directory whose path is available only while JSON is
/// selected. Fields stay private so an owner cannot bypass the check.
#[derive(Debug)]
pub(crate) struct JsonRecordDir {
    path: PathBuf,
    storage: SessionStorage,
}

impl JsonRecordDir {
    pub(crate) fn sessions(root: &Path, storage: SessionStorage) -> Self {
        Self {
            path: root.join("sessions"),
            storage,
        }
    }

    pub(crate) fn organization(root: &Path, storage: SessionStorage) -> Self {
        Self {
            path: root.join("session-state"),
            storage,
        }
    }

    pub(crate) fn storage(&self) -> SessionStorage {
        self.storage
    }

    pub(crate) fn path(&self) -> io::Result<&Path> {
        self.storage.require_json()?;
        Ok(&self.path)
    }

    #[cfg(test)]
    pub(super) fn path_for_test(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
#[path = "session_storage_tests.rs"]
mod tests;
