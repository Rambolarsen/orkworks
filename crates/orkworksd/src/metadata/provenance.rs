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
    // A comparison is valid only for this projection. Never trust a stored result.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) head_changed: Option<bool>,
}

/// Only inspect the ordinary workspace root. Never discover a parent repository
/// or follow an agent-supplied worktree path to attribute a checkpoint.
pub(crate) fn checkpoint_head(root: &std::path::Path) -> Option<String> {
    let repo = git2::Repository::open(root).ok()?;
    if repo.is_bare() || repo.workdir()?.canonicalize().ok()? != root.canonicalize().ok()? {
        return None;
    }
    let commit = repo.head().ok()?.peel_to_commit().ok()?;
    Some(commit.id().to_string())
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
            .any(|word| word.starts_with("sk-") && word.len() >= 11)
        && !lower.split("://").skip(1).any(|part| {
            part.split('/')
                .next()
                .is_some_and(|host| host.contains('@'))
        })
}

impl super::SessionMetadata {
    /// Called only within an admitted summary mutation. Never retain terminal
    /// excerpts or carry forward a previous failure as a new boundary.
    pub(super) fn checkpoint_summary(&mut self, boundary: bool) {
        let Some(text) = self.summary.as_deref() else {
            return;
        };
        let Some(observed_at) = self.provenance.summary_observed_at.as_ref() else {
            return;
        };
        let from_agent = self.provenance.summary_source.as_deref() == Some("agent");
        let structured = from_agent && structured_note(text);
        let previous = self.provenance.handover_checkpoint.as_ref();
        let kind = if structured {
            CheckpointKind::Structured
        } else if boundary && !previous.is_some_and(|c| c.kind == CheckpointKind::Structured) {
            CheckpointKind::Automatic
        } else {
            return;
        };
        if !checkpoint_allowed(text) {
            return;
        }
        self.provenance.handover_checkpoint = Some(HandoverCheckpoint {
            text: text.to_owned(),
            kind,
            observed_at: observed_at.clone(),
            branch: self.branch.clone().filter(|name| checkpoint_allowed(name)),
            head_oid: None,
            head_changed: None,
        });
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
