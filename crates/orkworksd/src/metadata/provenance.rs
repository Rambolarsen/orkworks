//! Independent provenance scopes in the canonical session metadata record.
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MetadataProvenance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention_updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_metadata_updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_observed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) handover_checkpoint: Option<HandoverCheckpoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HandoverCheckpoint {
    pub(crate) text: String,
    kind: CheckpointKind,
    observed_at: String,
    branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) head_oid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) reported_boundary: Option<ReportedBoundary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) changed_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) failures: Vec<String>,
    // A comparison is valid only for this projection. Never trust a stored result.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) head_changed: Option<bool>,
}

/// Only inspect the ordinary workspace root. Never discover a parent repository
/// or follow an agent-supplied worktree path to attribute a checkpoint.
pub(crate) fn checkpoint_head(root: &std::path::Path) -> Option<String> {
    let repo = workspace_repo(root)?;
    let commit = repo.head().ok()?.peel_to_commit().ok()?;
    Some(commit.id().to_string())
}

fn workspace_repo(root: &std::path::Path) -> Option<git2::Repository> {
    let repo = git2::Repository::open(root).ok()?;
    if repo.is_bare() || repo.workdir()?.canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    Some(repo)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum ReportedBoundary {
    TestsPassed,
    Commit,
}

pub(super) fn safe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let sensitive = [
        "secret",
        "token",
        "credential",
        "password",
        "key",
        "private",
        "transcript",
        "auth",
        "pin",
    ];
    path.len() <= 80
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
        && matches!(
            path.rsplit_once('.').map(|(_, ext)| ext),
            Some("rs" | "ts" | "tsx" | "js" | "mjs" | "cs" | "py" | "md")
        )
        && !sensitive.iter().any(|marker| lower.contains(*marker))
        && checkpoint_allowed(path)
}

fn sample(repo: &git2::Repository, head: &git2::Commit<'_>, commit: bool) -> Option<Vec<String>> {
    if commit {
        let tree = head.tree().ok()?;
        let parent = if head.parent_count() > 0 {
            Some(head.parent(0).ok()?.tree().ok()?)
        } else {
            None
        };
        let diff = repo
            .diff_tree_to_tree(parent.as_ref(), Some(&tree), None)
            .ok()?;
        let paths = diff
            .deltas()
            .filter_map(|delta| {
                let path = delta.new_file().path()?.to_str()?;
                safe_path(path).then(|| path.to_owned())
            })
            .take(3)
            .collect();
        return Some(paths);
    }
    let mut options = git2::StatusOptions::new();
    options.include_untracked(false).include_ignored(false);
    let statuses = repo.statuses(Some(&mut options)).ok()?;
    let paths = statuses
        .iter()
        .filter_map(|entry| {
            let path = entry.path()?;
            safe_path(path).then(|| path.to_owned())
        })
        .take(3)
        .collect();
    Some(paths)
}

pub(super) fn snapshot(root: &std::path::Path, commit: bool) -> Option<(String, Vec<String>)> {
    let repo = workspace_repo(root)?;
    let head = repo.head().ok()?.peel_to_commit().ok()?;
    let paths = sample(&repo, &head, commit).unwrap_or_default();
    if repo.head().ok()?.peel_to_commit().ok()?.id() != head.id() {
        return None;
    }
    Some((head.id().to_string(), paths))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum CheckpointKind {
    Automatic,
    Structured,
}

pub(super) fn structured_note(text: &str) -> bool {
    text.starts_with("Progress: ")
        && text.contains(" | Decision: ")
        && text.contains(" | Tried/failed: ")
        && text.contains(" | Verification: ")
        && text.contains(" | Next: ")
}

pub(super) fn checkpoint_allowed(text: &str) -> bool {
    if text.len() > 2048 || text.trim().is_empty() || text.chars().any(char::is_control) {
        return false;
    }
    let lower = text.to_ascii_lowercase().replace(['"', '\''], "");
    let lower = lower.replace(char::is_whitespace, " ");
    let compact: String = lower.split_whitespace().collect();
    let markers = [
        "authorization:",
        "authorization=",
        "pin=",
        "pin:",
        "bearer=",
        "bearer:",
        "-----begin",
        "token=",
        "token:",
        "secret=",
        "secret:",
        "apikey:",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
    ];
    let arguments = [
        "--pin ",
        "bearer ",
        "token ",
        "secret ",
        "api-key ",
        "api_key ",
        "apikey ",
        "authorization ",
        "x-orkworks-",
    ];
    !crate::peon_evaluation_capture::sensitive(text)
        && !markers.iter().any(|marker| compact.contains(marker))
        && !arguments.iter().any(|marker| lower.contains(marker))
        && !lower
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
            .any(|word| {
                (word.starts_with("sk-") && word.len() >= 11)
                    || word
                        .split_once("-sk-")
                        .is_some_and(|(_, key)| key.len() >= 8)
            })
        && !lower.split("://").skip(1).any(|part| {
            part.split('/')
                .next()
                .is_some_and(|host| host.contains('@'))
        })
}

impl super::SessionMetadata {
    pub(super) fn remember_failure(&mut self, report: String) {
        if !checkpoint_allowed(&report) {
            return;
        }
        let checkpoint =
            self.provenance
                .handover_checkpoint
                .get_or_insert_with(|| HandoverCheckpoint {
                    text: "Agent reported a failure".into(),
                    kind: CheckpointKind::Automatic,
                    observed_at: crate::workspace_runtime::iso_now(),
                    branch: None,
                    head_oid: None,
                    head_changed: None,
                    reported_boundary: None,
                    changed_paths: Vec::new(),
                    failures: Vec::new(),
                });
        checkpoint.failures.retain(|old| old != &report);
        checkpoint.failures.insert(0, report);
        checkpoint.failures.truncate(3);
    }

    /// Called only within an admitted summary mutation. Never retain terminal
    /// excerpts or carry forward a previous failure as a new boundary.
    pub(super) fn checkpoint_summary(&mut self, boundary: bool) {
        let _ = self.capture_checkpoint(boundary);
    }

    pub(super) fn capture_checkpoint(&mut self, boundary: bool) -> Option<&mut HandoverCheckpoint> {
        let text = self.summary.as_deref()?;
        let observed_at = self.provenance.summary_observed_at.as_ref()?;
        let from_agent = self.provenance.summary_source.as_deref() == Some("agent");
        let structured = from_agent && structured_note(text);
        let previous = self.provenance.handover_checkpoint.as_ref();
        let kind = if structured {
            CheckpointKind::Structured
        } else if boundary && !previous.is_some_and(|c| c.kind == CheckpointKind::Structured) {
            CheckpointKind::Automatic
        } else {
            return None;
        };
        if !checkpoint_allowed(text) {
            return None;
        }
        self.provenance.handover_checkpoint = Some(HandoverCheckpoint {
            text: text.to_owned(),
            kind,
            observed_at: observed_at.clone(),
            branch: self.branch.clone().filter(|name| checkpoint_allowed(name)),
            head_oid: None,
            head_changed: None,
            reported_boundary: None,
            changed_paths: Vec::new(),
            failures: previous.map(|c| c.failures.clone()).unwrap_or_default(),
        });
        self.provenance.handover_checkpoint.as_mut()
    }
}

/// Read interpretation of one current-summary snapshot.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CurrentSummary<'a> {
    Absent,
    DisplayOnly(&'a str),
    Eligible(&'a str),
}

impl<'a> CurrentSummary<'a> {
    pub(crate) fn display_text(self) -> Option<&'a str> {
        match self {
            Self::Absent => None,
            Self::DisplayOnly(text) | Self::Eligible(text) => Some(text),
        }
    }
}

impl MetadataProvenance {
    pub(crate) fn current_summary<'a>(&self, text: Option<&'a str>) -> CurrentSummary<'a> {
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            return CurrentSummary::Absent;
        };
        if matches!(self.summary_source.as_deref(), Some("agent" | "peon"))
            && self
                .summary_confidence
                .is_some_and(|confidence| (0.0..=1.0).contains(&confidence))
            && self
                .summary_observed_at
                .as_deref()
                .is_some_and(|observed_at| {
                    chrono::DateTime::parse_from_rfc3339(observed_at).is_ok()
                })
        {
            CurrentSummary::Eligible(text)
        } else {
            CurrentSummary::DisplayOnly(text)
        }
    }

    /// Populate legacy authority in memory. `None` age is deliberately kept
    /// unknown so Peon cannot infer that a protected source is stale.
    pub(crate) fn hydrate_legacy(
        &mut self,
        legacy_source: &str,
        legacy_confidence: f64,
        modified: Option<SystemTime>,
    ) {
        let modified =
            modified.map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339());
        if self.attention_source.is_none() && self.attention_origin.is_none() {
            self.attention_source = Some(if legacy_source == "codex_hook" {
                "agent".to_string()
            } else {
                legacy_source.to_string()
            });
            self.attention_confidence = Some(legacy_confidence);
            self.attention_origin = Some("legacy_unknown".to_string());
        }
        if self.attention_updated_at.is_none()
            && self.attention_origin.as_deref() == Some("legacy_unknown")
        {
            self.attention_updated_at = modified.clone();
        }
        if self.work_metadata_updated_at.is_none() {
            self.work_metadata_updated_at = modified;
        }
    }

    pub(crate) fn attention_source_or<'a>(&'a self, legacy_source: &'a str) -> &'a str {
        self.attention_source.as_deref().unwrap_or(legacy_source)
    }

    pub(crate) fn attention_age_secs(&self) -> Option<u64> {
        Self::age_secs(self.attention_updated_at.as_deref())
    }

    pub(crate) fn work_age_secs(&self) -> Option<u64> {
        Self::age_secs(self.work_metadata_updated_at.as_deref())
    }

    fn age_secs(value: Option<&str>) -> Option<u64> {
        let then = chrono::DateTime::parse_from_rfc3339(value?)
            .ok()?
            .with_timezone(&chrono::Utc);
        let elapsed = chrono::Utc::now().signed_duration_since(then);
        u64::try_from(elapsed.num_seconds()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBSERVED_AT: &str = "2026-10-31T10:00:00+01:00";

    #[test]
    fn current_summary_classifies_only_dedicated_provenance() {
        let valid_time = Some(OBSERVED_AT);
        let cases = [
            (
                "agent lower bound",
                Some("agent"),
                Some(0.0),
                valid_time,
                true,
            ),
            (
                "peon upper bound",
                Some("peon"),
                Some(1.0),
                valid_time,
                true,
            ),
            ("missing source", None, Some(0.8), valid_time, false),
            (
                "codex alias",
                Some("codex_hook"),
                Some(0.8),
                valid_time,
                false,
            ),
            (
                "legacy alias",
                Some("agent_hook"),
                Some(0.8),
                valid_time,
                false,
            ),
            ("other source", Some("user"), Some(0.8), valid_time, false),
            ("missing confidence", Some("agent"), None, valid_time, false),
            ("below range", Some("agent"), Some(-0.1), valid_time, false),
            ("above range", Some("agent"), Some(1.1), valid_time, false),
            ("NaN", Some("agent"), Some(f64::NAN), valid_time, false),
            (
                "infinity",
                Some("agent"),
                Some(f64::INFINITY),
                valid_time,
                false,
            ),
            ("missing time", Some("agent"), Some(0.8), None, false),
            (
                "invalid time",
                Some("agent"),
                Some(0.8),
                Some("yesterday"),
                false,
            ),
        ];
        let text = "  Current task  ";
        for (label, source, confidence, observed_at, eligible) in cases {
            let provenance = MetadataProvenance {
                attention_source: Some("agent".into()),
                attention_confidence: Some(1.0),
                attention_updated_at: Some(OBSERVED_AT.into()),
                work_metadata_updated_at: Some(OBSERVED_AT.into()),
                summary_source: source.map(str::to_owned),
                summary_confidence: confidence,
                summary_observed_at: observed_at.map(str::to_owned),
                ..Default::default()
            };
            let expected = if eligible {
                CurrentSummary::Eligible(text)
            } else {
                CurrentSummary::DisplayOnly(text)
            };
            let summary = provenance.current_summary(Some(text));
            assert_eq!(summary, expected, "{label}");
            assert_eq!(summary.display_text(), Some(text), "{label}");
        }
    }

    #[test]
    fn current_summary_treats_missing_or_blank_text_as_absent() {
        let provenance = MetadataProvenance {
            summary_source: Some("peon".into()),
            summary_confidence: Some(1.0),
            summary_observed_at: Some(OBSERVED_AT.into()),
            ..Default::default()
        };
        for text in [None, Some(""), Some(" \t\n")] {
            let summary = provenance.current_summary(text);
            assert_eq!(summary, CurrentSummary::Absent);
            assert_eq!(summary.display_text(), None);
        }
    }
}

#[test]
fn git_samples_distinguish_committed_and_pending_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repo = git2::Repository::init(root).unwrap();
    let mut index = repo.index().unwrap();
    let sensitive = "fixture-sk-abcdefgh12345678.ts";
    for name in ["main.rs", "secret.ts", ".env.py", sensitive] {
        std::fs::write(root.join(name), "base").unwrap();
        index.add_path(std::path::Path::new(name)).unwrap();
    }
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::now("test", "test@example.com").unwrap();
    let oid = repo
        .commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
        .unwrap();
    std::fs::write(root.join(sensitive), "edited").unwrap();
    std::fs::write(root.join("unknown.ts"), "untracked").unwrap();
    std::fs::write(root.join("pending.ts"), "staged").unwrap();
    index.add_path(std::path::Path::new("pending.ts")).unwrap();
    index.write().unwrap();
    let (observed, committed) = snapshot(root, true).unwrap();
    assert_eq!(observed, oid.to_string());
    assert_eq!(committed, ["main.rs"]);
    assert_eq!(snapshot(root, false).unwrap().1, ["pending.ts"]);
}
