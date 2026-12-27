//! Metadata-only lifecycle decisions; live runtime authority stays at the caller.
use super::session_transactions::WriteScope;
use super::{ObservedStatusSnapshotMetadata, SessionMetadata};
/// Validated newly produced lifecycle inputs. Persisted legacy statuses remain strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalStatus {
    Killed,
    Ended,
    Error,
}
impl TerminalStatus {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "killed" => Some(Self::Killed),
            "ended" => Some(Self::Ended),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Killed => "killed",
            Self::Ended => "ended",
            Self::Error => "error",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransitionStatus {
    Creating,
    Running,
    Terminal(TerminalStatus),
}
impl TransitionStatus {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "creating" => Some(Self::Creating),
            "running" => Some(Self::Running),
            _ => TerminalStatus::parse(value).map(Self::Terminal),
        }
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Running => "running",
            Self::Terminal(status) => status.as_str(),
        }
    }
    pub(crate) fn is_terminal(self) -> bool {
        matches!(self, Self::Terminal(_))
    }
}

/// Raw internal command representation. SQL admission independently validates
/// it, and its serialized bytes remain compatible with the existing budget.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) enum LifecycleMutation {
    Transition {
        status: String,
        had_live_handle: bool,
        already_ending: bool,
        live_phase: Option<String>,
        resume: Option<crate::harness::ResumeMemory>,
        resumed_from: Option<String>,
        timestamp: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        startup_failure: Option<crate::startup_failure::StartupFailure>,
    },
    /// A new run of an ended session.
    Resume {
        /// Whether the run continues the saved native conversation.
        exact: bool,
        resume: Option<crate::harness::ResumeMemory>,
        resume_options: Vec<super::ResumeOption>,
        resumed_from: Option<String>,
        timestamp: String,
    },
    Finalize {
        snapshot: ObservedStatusSnapshotMetadata,
        fallback_status: String,
        timestamp: String,
    },
    /// Startup only: the process that ran this session is gone.
    #[cfg_attr(not(any(test, feature = "sqlite-activation")), allow(dead_code))]
    ReconcileOrphan { timestamp: String },
}
impl LifecycleMutation {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Transition { status, .. } => TransitionStatus::parse(status).is_some(),
            Self::Resume { .. } | Self::ReconcileOrphan { .. } => true,
            Self::Finalize {
                fallback_status,
                snapshot,
                ..
            } => {
                TerminalStatus::parse(fallback_status).is_some()
                    && snapshot.confidence.is_none_or(f64::is_finite)
            }
        }
    }
    pub(crate) fn apply(&self, meta: &mut SessionMetadata) -> Option<WriteScope> {
        use crate::session_view::{connectivity_for_status, terminal_outcome_for_status};
        match self {
            Self::Transition {
                status,
                had_live_handle,
                already_ending,
                live_phase,
                resume,
                resumed_from,
                timestamp,
                startup_failure,
            } => {
                let is_terminal = matches!(status.as_str(), "killed" | "ended" | "error");
                if (is_terminal
                    && *already_ending
                    && matches!(meta.lifecycle_phase.as_str(), "ending" | "ended"))
                    || (is_terminal
                        && meta.lifecycle_phase == "ended"
                        && (!had_live_handle
                            || live_phase.as_deref() == Some("ended")
                            || (live_phase.as_deref() == Some("ending")
                                && matches!(meta.status.as_str(), "killed" | "ended" | "error"))))
                    || (!is_terminal && matches!(live_phase.as_deref(), Some("ending" | "ended")))
                    || (!had_live_handle
                        && matches!(meta.lifecycle_phase.as_str(), "ending" | "ended"))
                {
                    return None;
                }
                if is_terminal {
                    meta.status = "running".into();
                    meta.lifecycle_phase = "ending".into();
                    meta.lifecycle = "stopping".into();
                    meta.attention = None;
                    meta.connectivity = connectivity_for_status("running").into();
                    meta.terminal_outcome = None;
                    meta.pending_terminal_status = Some(status.clone());
                    meta.ending_observed_status_snapshot = Some(ObservedStatusSnapshotMetadata {
                        attention_origin: Some(meta.attention_origin().to_string()),
                        value: meta.observed_status.clone(),
                        source: meta.attention_source().to_string(),
                        confidence: Some(meta.attention_confidence()),
                        observed_at: Some(timestamp.clone()),
                    });
                    meta.observed_status = None;
                    meta.clear_manual_attention_ownership();
                } else {
                    meta.status = status.clone();
                    meta.lifecycle_phase = if status == "creating" {
                        "creating"
                    } else {
                        "active"
                    }
                    .into();
                    meta.lifecycle = if status == "creating" {
                        "creating"
                    } else {
                        "alive"
                    }
                    .into();
                    meta.connectivity = connectivity_for_status(status).into();
                    meta.terminal_outcome = terminal_outcome_for_status(status);
                }
                meta.last_activity = timestamp.clone();
                if resume.is_some() {
                    meta.resume = resume.clone();
                }
                if resumed_from.is_some() {
                    meta.resumed_from = resumed_from.clone();
                }
                if startup_failure.is_some() {
                    meta.startup_failure = startup_failure.clone();
                }
                Some(if is_terminal {
                    WriteScope::ATTENTION
                } else {
                    WriteScope::NONE
                })
            }
            Self::Resume {
                exact,
                resume,
                resume_options,
                resumed_from,
                timestamp,
            } => {
                meta.status = "creating".into();
                meta.lifecycle_phase = "creating".into();
                meta.lifecycle = "creating".into();
                meta.attention = None;
                meta.pending_terminal_status = None;
                meta.ending_observed_status_snapshot = None;
                meta.final_observed_status_snapshot = None;
                meta.observed_status = None;
                // A previous run's owner can block the replacement runtime's
                // first status update, including Claude's committed input.
                if (meta.harness == "antigravity" && meta.attention_source() == "agent")
                    || (meta.harness == "claude-code" && meta.attention_source() == "peon")
                    || meta.attention_source() == "user"
                {
                    meta.needs_user_input = None;
                    meta.detected_question = None;
                    meta.suggested_options = None;
                    meta.provenance.attention_source = Some("unknown".into());
                    meta.provenance.attention_origin = Some("process".into());
                    meta.provenance.attention_confidence = None;
                }
                meta.connectivity = connectivity_for_status("creating").into();
                meta.terminal_outcome = None;
                meta.startup_failure = None;
                meta.last_activity = timestamp.clone();
                meta.resume = resume.clone();
                meta.resume_options = resume_options.clone();
                if !exact {
                    meta.harness_session_id_source = None;
                    meta.harness_session_id_confidence = None;
                    meta.harness_session_id_captured_at = None;
                }
                meta.resumed_from = resumed_from.clone();
                Some(WriteScope::ATTENTION)
            }
            Self::Finalize {
                snapshot,
                fallback_status,
                timestamp,
            } => {
                if meta.lifecycle_phase == "ended" {
                    return None;
                }
                let pending = meta
                    .pending_terminal_status
                    .clone()
                    .unwrap_or_else(|| fallback_status.clone());
                meta.status = pending.clone();
                meta.lifecycle_phase = "ended".into();
                meta.lifecycle = "dead".into();
                meta.attention = None;
                meta.connectivity = connectivity_for_status(&pending).into();
                meta.terminal_outcome = terminal_outcome_for_status(&pending);
                meta.pending_terminal_status = None;
                meta.ending_observed_status_snapshot = None;
                meta.final_observed_status_snapshot = Some(snapshot.clone());
                meta.observed_status = None;
                meta.clear_manual_attention_ownership();
                meta.last_activity = timestamp.clone();
                Some(WriteScope::ATTENTION)
            }
            Self::ReconcileOrphan { timestamp } => {
                if !super::is_orphan_candidate(&meta.status) {
                    return None;
                }
                *meta = super::reconcile_orphaned_session(meta.clone(), timestamp);
                Some(WriteScope::ATTENTION)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_intent_serialization_retains_existing_wire_bytes() {
        for status in ["creating", "running", "killed", "ended", "error"] {
            let parsed = TransitionStatus::parse(status).unwrap();
            assert_eq!(
                parsed.is_terminal(),
                matches!(status, "killed" | "ended" | "error")
            );
            let intent = LifecycleMutation::Transition {
                status: parsed.as_str().into(),
                had_live_handle: true,
                already_ending: false,
                live_phase: Some("active".into()),
                resume: None,
                resumed_from: None,
                timestamp: "now".into(),
                startup_failure: None,
            };
            assert!(intent.valid());
            assert_eq!(
                serde_json::to_string(&intent).unwrap(),
                format!(
                    r#"{{"Transition":{{"status":"{status}","had_live_handle":true,"already_ending":false,"live_phase":"active","resume":null,"resumed_from":null,"timestamp":"now"}}}}"#
                )
            );
        }
        for status in ["killed", "ended", "error"] {
            let intent = LifecycleMutation::Finalize {
                snapshot: ObservedStatusSnapshotMetadata {
                    attention_origin: None,
                    value: Some("blocked".into()),
                    source: "peon".into(),
                    confidence: Some(0.8),
                    observed_at: Some("then".into()),
                },
                fallback_status: TerminalStatus::parse(status).unwrap().as_str().into(),
                timestamp: "now".into(),
            };
            assert!(intent.valid());
            assert_eq!(
                serde_json::to_string(&intent).unwrap(),
                format!(
                    r#"{{"Finalize":{{"snapshot":{{"value":"blocked","source":"peon","confidence":0.8,"observedAt":"then"}},"fallback_status":"{status}","timestamp":"now"}}}}"#
                )
            );
        }
    }
}
