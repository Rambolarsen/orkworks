//! What opening a switched workspace left for the user to see. It lives as long as
//! the open store; the log keeps the same facts.
use serde::Serialize;

const MAX_EXAMPLES: usize = 20;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(crate) enum LegacyFiles {
    #[default]
    Pending,
    /// The old files could not be compared, so changes to them are unknown.
    Unavailable,
    /// Old JSON session files that changed after the switch. They are not used.
    Checked {
        changed: usize,
        missing: usize,
        examples: Vec<String>,
    },
}

impl LegacyFiles {
    pub(crate) fn checked(changed: &[String], missing: &[String]) -> Self {
        Self::Checked {
            changed: changed.len(),
            missing: missing.len(),
            examples: changed
                .iter()
                .chain(missing)
                .take(MAX_EXAMPLES)
                .cloned()
                .collect(),
        }
    }
}

/// Resuming the deletions that an earlier process left unfinished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub(crate) enum Cleanup {
    #[default]
    Pending,
    /// The queue could not be read to its end, so what is left is unknown.
    Unavailable,
    #[serde(rename_all = "camelCase")]
    Finished { pending_deletions: usize },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeptWorktree {
    pub(crate) preserved_worktree_path: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpeningNotices {
    pub(crate) legacy_files: LegacyFiles,
    pub(crate) cleanup: Cleanup,
    /// Worktrees of deleted sessions, which no session record names any more.
    pub(crate) kept_worktrees: Vec<KeptWorktree>,
}
