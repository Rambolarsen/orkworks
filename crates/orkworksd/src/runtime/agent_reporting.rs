//! Whether an agent may be told to report through the sidecar API only.
//!
//! In a SQLite workspace no session file accepts writes, so an agent that still
//! writes one would lose its report. Only Codex receives general reporting
//! instructions, from the hook that OrkWorks installs, and only the installed files
//! that match this build are known to follow them.

use crate::harness::integrations::ReporterPlatform;
use crate::metadata::session_storage::SessionStorage;
use crate::AppState;
use std::path::{Path, PathBuf};

pub(crate) const MARKER: (&str, &str) = ("ORKWORKS_SESSION_STORAGE_PROTOCOL", "sidecar-v1");

pub(crate) fn installed_reporter_dir() -> Option<PathBuf> {
    crate::harness::integration::default_reporter_path()?
        .parent()
        .map(Path::to_path_buf)
}

/// Files of another version may give other instructions, so only equal ones count.
fn reporters_match(dir: &Path) -> bool {
    let reporter: &[u8] = match ReporterPlatform::current() {
        ReporterPlatform::Posix => include_bytes!("../../scripts/report-harness-event.sh"),
        ReporterPlatform::WindowsPowerShell => {
            include_bytes!("../../scripts/report-harness-event.ps1")
        }
    };
    let helper: &[u8] = include_bytes!("../../scripts/session-metadata.py");
    [
        (ReporterPlatform::current().asset_name(), reporter),
        ("session-metadata.py", helper),
    ]
    .iter()
    .all(|(name, expected)| std::fs::read(dir.join(name)).is_ok_and(|found| found == *expected))
}

/// The variable that makes a Codex launch report through the API, or `None` where
/// the launch goes on without explicit reports.
pub(crate) fn codex_marker(
    state: &AppState,
    reporter_dir: Option<&Path>,
) -> Option<(&'static str, &'static str)> {
    let storage = {
        let workspace = state.workspace.lock().unwrap();
        workspace.as_ref()?.metadata.session_storage()
    };
    (storage == SessionStorage::ActivatedSql && reporters_match(reporter_dir?)).then_some(MARKER)
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(crate) fn install_current_reporters(dir: &Path) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts");
    for name in [
        ReporterPlatform::current().asset_name(),
        "session-metadata.py",
    ] {
        std::fs::copy(source.join(name), dir.join(name)).unwrap();
    }
}
