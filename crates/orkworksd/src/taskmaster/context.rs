use crate::taskmaster::runtime::ContextLevel;
use std::path::Path;

pub(crate) const MAX_FILES: usize = 32;
pub(crate) const MAX_FILE_BYTES: usize = 8 * 1024;
pub(crate) const MAX_TOTAL_BYTES: usize = 64 * 1024;
pub(crate) const MAX_DEPTH: usize = 5;
pub(crate) const MAX_PATHS: usize = 2_000;
pub(crate) const MAX_RECENT_WORKFLOW_OBSERVATIONS: usize = 16;
pub(crate) const MAX_ASSESSMENT_WORKFLOW_OBSERVATIONS: usize = 128;
pub(crate) const MAX_PROPOSED_RECOMMENDATIONS: usize = 16;

/// Recency is a derived selection decision, never a rewrite of durable evidence.
pub(super) fn observation_is_recent(
    observed_at: &str,
    as_of: chrono::DateTime<chrono::Utc>,
) -> bool {
    chrono::DateTime::parse_from_rfc3339(observed_at).is_ok_and(|observed| {
        let age = as_of.signed_duration_since(observed);
        age >= chrono::Duration::zero() && age <= chrono::Duration::days(14)
    })
}

/// Ordinary Brain input uses a distinct, age-bounded view; assessment and
/// readiness deliberately retain their own shared helper contract.
#[cfg(test)]
pub(super) fn recent_workflow_observations(
    observations: &[crate::workflow_observations::WorkflowObservation],
    as_of: chrono::DateTime<chrono::Utc>,
) -> impl Iterator<Item = &crate::workflow_observations::WorkflowObservation> {
    recent_observations(observations, observations.len())
        .filter(move |item| observation_is_recent(&item.observed_at, as_of))
        .take(MAX_RECENT_WORKFLOW_OBSERVATIONS)
}

/// Both analysis modes filter before bounding; persisted evidence is untouched.
pub(super) fn recent_observations(
    observations: &[crate::workflow_observations::WorkflowObservation],
    limit: usize,
) -> impl Iterator<Item = &crate::workflow_observations::WorkflowObservation> {
    observations
        .iter()
        .rev()
        .filter(|item| item.evidence.chars().any(char::is_alphanumeric))
        .take(limit)
}

pub(super) fn path_is_excluded(relative: &str, configured: &str) -> bool {
    let configured = configured.replace('\\', "/");
    #[cfg(windows)]
    let (relative, configured) = (relative.to_lowercase(), configured.to_lowercase());
    let configured = configured.trim().trim_matches('/');
    !configured.is_empty()
        && (relative == configured || relative.starts_with(&format!("{configured}/")))
}

/// Applies the collector's access policy to an immutable saved snapshot.
pub(super) fn fact_is_permitted(path: &str, level: ContextLevel, excluded: &[String]) -> bool {
    level != ContextLevel::SessionObservations
        && !Path::new(path).is_absolute()
        && !Path::new(path)
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        && !excluded.iter().any(|prefix| path_is_excluded(path, prefix))
        && !builtin_excluded(Path::new(path))
        && allowed_file(Path::new(path), level)
}

fn builtin_excluded(relative: &Path) -> bool {
    if relative.components().any(|part| {
        matches!(
            part.as_os_str()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            ".git"
                | ".orkworks"
                | "node_modules"
                | "target"
                | "dist"
                | "build"
                | ".ssh"
                | ".aws"
                | ".azure"
                | ".gcloud"
                | ".codex"
                | ".claude"
        )
    }) {
        return true;
    }
    let name = relative
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    name == ".env"
        || name.starts_with(".env.")
        || name.contains("credential")
        || name.contains("secret")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
}

fn allowed_file(path: &Path, level: ContextLevel) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if matches!(
        name,
        "AGENTS.md"
            | "CLAUDE.md"
            | "README.md"
            | "Cargo.toml"
            | "package.json"
            | "pyproject.toml"
            | "go.mod"
            | ".gitignore"
    ) {
        return true;
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if extension == "md"
        || (path.starts_with(".github/workflows") && matches!(extension, "yml" | "yaml"))
    {
        return true;
    }
    level == ContextLevel::SourceCode
        && matches!(
            extension,
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "java" | "kt" | "cs"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_exclusions_accept_native_separators_and_sensitive_directory_case() {
        assert!(path_is_excluded("private/docs/README.md", r"private\docs"));
        assert!(!path_is_excluded(
            "private/documents/README.md",
            r"private\docs"
        ));
        if cfg!(windows) {
            assert!(path_is_excluded("Private/Docs/README.md", "private/docs"));
        }
        for name in [".AWS", ".SSH", ".CODEX"] {
            assert!(builtin_excluded(&Path::new(name).join("README.md")));
        }
    }
}
