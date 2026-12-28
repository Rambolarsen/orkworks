//! Format-1 admission check used by production workspace open and startup GC.
//!
//! This build can serve only format-1 JSON. ADR 0103 forbids treating that JSON
//! as current while any cutover or restore evidence exists, whether or not the
//! evidence is valid. Presence alone therefore refuses; diagnosing the evidence
//! belongs to `activation::inspect_workspace_storage_format` and recovery.

use super::activation::{
    ACTIVATION_MARKER_FILE, ACTIVATION_MARKER_TMP_FILE, RESTORE_FENCE_FILE, RESTORE_FENCE_TMP_FILE,
    SESSION_STORE_DIR,
};
use crate::metadata::session_storage::SessionStorage;
use std::{io, path::Path};

/// The one storage choice for a workspace open. This build has no activated
/// opener, so it selects format-1 JSON or refuses. Call while holding the lease.
pub(crate) fn select_session_storage(workspace_root: &Path) -> io::Result<SessionStorage> {
    require_no_cutover_evidence(workspace_root)?;
    Ok(SessionStorage::LegacyJson)
}

fn first_cutover_evidence(workspace_root: &Path) -> io::Result<Option<&'static str>> {
    for name in [
        ACTIVATION_MARKER_FILE,
        ACTIVATION_MARKER_TMP_FILE,
        SESSION_STORE_DIR,
        RESTORE_FENCE_FILE,
        RESTORE_FENCE_TMP_FILE,
    ] {
        match std::fs::symlink_metadata(workspace_root.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("unable to inspect {name}: {error}"),
                ))
            }
            Ok(_) => return Ok(Some(name)),
        }
    }
    Ok(None)
}

/// Returns `Ok(true)` if any SQLite cutover or restore-fence entry exists
/// (without following symlinks), `Ok(false)` when every entry is proven absent,
/// and `Err` when an entry cannot be inspected. Call while holding the lease.
pub(crate) fn has_cutover_evidence(workspace_root: &Path) -> io::Result<bool> {
    Ok(first_cutover_evidence(workspace_root)?.is_some())
}

/// Succeeds only when every evidence name is proven absent. Links are not
/// followed, so a dangling link counts as evidence, and an unreadable entry is
/// refused rather than assumed absent. Call while holding the workspace lease.
pub(crate) fn require_no_cutover_evidence(workspace_root: &Path) -> io::Result<()> {
    if let Some(name) = first_cutover_evidence(workspace_root)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{name} is present; format-1 JSON is not authoritative"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_format_1_directory_is_admitted() {
        let root = tempfile::tempdir().unwrap();
        for dir in ["sessions", "events", "session-state"] {
            std::fs::create_dir(root.path().join(dir)).unwrap();
        }
        std::fs::write(root.path().join("workspace.json"), "{}").unwrap();

        assert_eq!(
            select_session_storage(root.path()).unwrap(),
            SessionStorage::LegacyJson
        );
    }

    #[cfg(unix)]
    #[test]
    fn dangling_and_uninspectable_evidence_is_refused() {
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("missing", root.path().join(SESSION_STORE_DIR)).unwrap();
        assert!(require_no_cutover_evidence(root.path()).is_err());
        assert!(select_session_storage(root.path()).is_err());

        // A regular file as root makes every probe fail with ENOTDIR, which
        // is not proof of absence.
        let file = root.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(require_no_cutover_evidence(&file).is_err());
    }
}
