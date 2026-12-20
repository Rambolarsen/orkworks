//! Desktop-authorized manual live session attention overrides (#473).
use super::{iso_now, SessionApplication, SessionError, SessionTransactionError, WriteScope};
use crate::{
    metadata,
    runtime::observed_status::{mirror_committed_attention, AttentionMirrorOptions},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AttentionOverrideAction {
    Set,
    Automatic,
    DismissPeon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ManualAttention {
    Working,
    Idle,
    NeedsYou,
    Blocked,
    Failed,
}

impl ManualAttention {
    pub(crate) const fn canonical_attention(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "needs_you",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }

    pub(crate) const fn observed_status(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "waiting_for_input",
            Self::Blocked => "blocked",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionAttentionOverride {
    pub(crate) attention: Option<String>,
    pub(crate) automatic: bool,
}

impl SessionApplication {
    pub(crate) fn session_attention_override(
        &self,
        id: &str,
        expected_workspace: &str,
        action: AttentionOverrideAction,
        attention: Option<ManualAttention>,
        attention_updated_at: Option<&str>,
    ) -> Result<SessionAttentionOverride, SessionError> {
        if id.is_empty()
            || id.len() > 256
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(SessionError::BadRequest("Invalid session ID."));
        }
        let target = match (action, attention, attention_updated_at) {
            (AttentionOverrideAction::Set, Some(choice), None) => Some(choice),
            (AttentionOverrideAction::Automatic, None, None) => None,
            (AttentionOverrideAction::DismissPeon, None, Some(stamp))
                if stamp.len() <= 64 && chrono::DateTime::parse_from_rfc3339(stamp).is_ok() =>
            {
                None
            }
            _ => {
                return Err(SessionError::BadRequest(
                    "Choose a valid live session status override.",
                ))
            }
        };

        let result = {
            let _projection = self
                .state
                .lock_projection_fence(crate::input_fence_metrics::FenceHolder::SessionAction);
            let _transition = self.state.prompt_transition_lock.lock().unwrap();
            let ws_guard = self.state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().ok_or(SessionError::Conflict)?;
            if ws
                .path
                .canonicalize()
                .map_err(|_| SessionError::Conflict)?
                .to_string_lossy()
                != expected_workspace
            {
                return Err(SessionError::Conflict);
            }

            let mut sessions = self.state.sessions.lock().unwrap();
            let Some(handle) = sessions.get_mut(id) else {
                if ws.metadata.read_session(id).is_some() {
                    return Err(SessionError::ConflictWithMessage(
                        "Manual status override is only available for live sessions.",
                    ));
                }
                return Err(SessionError::NotFound);
            };
            if handle.info.lifecycle != "alive" || handle.info.lifecycle_phase != "active" {
                return Err(SessionError::ConflictWithMessage(
                    "Manual status override is only available for live sessions.",
                ));
            }

            // The timestamp belongs to the displayed alert. A later prompt may
            // already own either the runtime or the persisted record.
            let dismiss = action == AttentionOverrideAction::DismissPeon;
            let matches_wait = |source: Option<&str>,
                                stamp: Option<&str>,
                                attention: Option<&str>,
                                status: Option<&str>| {
                source == Some("peon")
                    && stamp == attention_updated_at
                    && attention == Some("needs_you")
                    && status == Some("waiting_for_input")
            };
            let info = &handle.info;
            if dismiss
                && (!matches_wait(
                    info.provenance.attention_source.as_deref(),
                    info.provenance.attention_updated_at.as_deref(),
                    info.attention.as_deref(),
                    info.observed_status.as_deref(),
                ) || info.attention_reason.is_some()
                    || info.at_usage_limit == Some(true)
                    || handle.runtime.active_prompt_kind.is_some()
                    || handle
                        .runtime
                        .native_approval
                        .as_ref()
                        .is_some_and(|tracker| {
                            tracker.protects_permission_wait(&handle.runtime.attention_owner, info)
                        }))
            {
                return Err(SessionError::Conflict);
            }

            let mut not_live = false;
            let mut unchanged_attention: Option<String> = None;
            let saved = ws
                .metadata
                .mutate_session_optional(id, WriteScope::ATTENTION, |meta| {
                    if meta.lifecycle != "alive" || meta.lifecycle_phase != "active" {
                        not_live = true;
                        return Ok(false);
                    }
                    match target {
                        Some(choice) => {
                            meta.observed_status = Some(choice.observed_status().into());
                            meta.attention = Some(choice.canonical_attention().into());
                            meta.needs_user_input = None;
                            meta.detected_question = None;
                            meta.suggested_options = None;
                            meta.provenance.attention_source = Some("user".into());
                            meta.provenance.attention_origin = Some("user".into());
                            meta.provenance.attention_confidence = Some(1.0);
                            Ok(true)
                        }
                        None => {
                            if dismiss {
                                if !matches_wait(
                                    meta.provenance.attention_source.as_deref(),
                                    meta.provenance.attention_updated_at.as_deref(),
                                    meta.attention.as_deref(),
                                    meta.observed_status.as_deref(),
                                ) {
                                    return Ok(false);
                                }
                            } else if meta.attention_source() != "user" {
                                unchanged_attention = meta.attention.clone();
                                return Ok(false);
                            }
                            meta.observed_status = None;
                            meta.attention = None;
                            meta.needs_user_input = None;
                            meta.detected_question = None;
                            meta.suggested_options = None;
                            meta.provenance.attention_source = Some("unknown".into());
                            meta.provenance.attention_origin = Some("process".into());
                            meta.provenance.attention_confidence = None;
                            Ok(true)
                        }
                    }
                })
                .map_err(|error| match error {
                    SessionTransactionError::Io(error)
                        if error.kind() == std::io::ErrorKind::NotFound =>
                    {
                        SessionError::NotFound
                    }
                    _ => SessionError::Internal("Could not save session status override."),
                })?;

            if not_live {
                return Err(SessionError::ConflictWithMessage(
                    "Manual status override is only available for live sessions.",
                ));
            }

            let response = match saved {
                Some(committed) => {
                    mirror_committed_attention(
                        handle,
                        &committed.metadata,
                        if dismiss {
                            AttentionMirrorOptions::prompt_commit(None)
                        } else {
                            AttentionMirrorOptions::user_override()
                        },
                    );
                    let event_type = if dismiss {
                        "session.peon_alert_dismissed"
                    } else if target.is_some() {
                        "session.attention_override"
                    } else {
                        "session.attention_automatic"
                    };
                    ws.metadata.append_event(
                        id,
                        &metadata::Event {
                            event_type: event_type.into(),
                            timestamp: iso_now(),
                            status: committed.metadata.status.clone(),
                            observed_status: committed.metadata.observed_status.clone(),
                            confidence: committed.metadata.provenance.attention_confidence,
                            summary: None,
                            source: Some("user".into()),
                            recommendation_id: None,
                        },
                    );
                    let automatic = committed.metadata.attention_source() != "user";
                    SessionAttentionOverride {
                        attention: committed.metadata.attention,
                        automatic,
                    }
                }
                None if dismiss => return Err(SessionError::Conflict),
                None => SessionAttentionOverride {
                    attention: unchanged_attention,
                    automatic: true,
                },
            };
            drop(sessions);
            drop(ws_guard);
            response
        };

        self.state.updates.sessions_changed();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_types::AttentionReason;

    fn live_fixture(
        id: &str,
    ) -> (
        tempfile::TempDir,
        std::sync::Arc<crate::AppState>,
        String,
        SessionApplication,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let workspace = dir.path().canonicalize().unwrap().display().to_string();

        let (runtime, _rx) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut info = crate::test_support::test_session_info(
            id,
            "Build auth",
            dir.path().display().to_string(),
            "running",
            "2026-11-29T09:00:00Z",
        );
        info.lifecycle = "alive".into();
        info.lifecycle_phase = "active".into();
        info.observed_status = Some("waiting_for_input".into());
        info.attention = Some("needs_you".into());
        info.attention_reason = Some(AttentionReason::Approval);
        info.summary = Some("Existing summary".into());
        info.provenance.attention_source = Some("peon".into());
        info.provenance.attention_origin = Some("peon".into());
        info.provenance.attention_confidence = Some(0.8);
        info.metadata_source = Some("peon".into());
        info.metadata_confidence = Some(0.8);

        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info,
                runtime,
                kill_tx: tokio::sync::watch::channel(false).0,
                active_work_hook: false,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );

        let mut meta = crate::test_support::test_session_metadata(
            id,
            "Build auth",
            dir.path().display().to_string(),
            "running",
            "2026-11-29T09:00:00Z",
            "2026-11-29T09:05:00Z",
        );
        meta.lifecycle = "alive".into();
        meta.lifecycle_phase = "active".into();
        meta.final_observed_status_snapshot = None;
        meta.observed_status = Some("waiting_for_input".into());
        meta.attention = Some("needs_you".into());
        meta.needs_user_input = Some(true);
        meta.detected_question = Some("Approve?".into());
        meta.suggested_options = Some(vec!["Yes".into()]);
        meta.summary = Some("Existing summary".into());
        meta.work_phase = "implementation".into();
        meta.metadata_source = "peon".into();
        meta.metadata_confidence = 0.8;
        meta.provenance.attention_source = Some("peon".into());
        meta.provenance.attention_origin = Some("peon".into());
        meta.provenance.attention_confidence = Some(0.8);

        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);

        let app = SessionApplication::new(state.clone());
        (dir, state, workspace, app)
    }

    #[test]
    fn user_attention_override_persists_protects_against_lower_sources_and_restores_automatic() {
        let (_dir, state, workspace, app) = live_fixture("override-live");

        // 1. Set manual override to Working.
        let set = app
            .session_attention_override(
                "override-live",
                &workspace,
                AttentionOverrideAction::Set,
                Some(ManualAttention::Working),
                None,
            )
            .unwrap();
        assert_eq!(
            set,
            SessionAttentionOverride {
                attention: Some("working".into()),
                automatic: false,
            }
        );

        {
            let ws = state.workspace.lock().unwrap();
            let stored = ws
                .as_ref()
                .unwrap()
                .metadata
                .read_session("override-live")
                .unwrap();
            assert_eq!(stored.attention.as_deref(), Some("working"));
            assert_eq!(stored.observed_status.as_deref(), Some("working"));
            assert_eq!(stored.attention_source(), "user");
            assert_eq!(stored.attention_origin(), "user");
            assert_eq!(stored.provenance.attention_confidence, Some(1.0));
            assert_eq!(stored.needs_user_input, None);
            assert_eq!(stored.detected_question, None);
            assert_eq!(stored.suggested_options, None);
            // Preserves unrelated descriptive metadata & activity time.
            assert_eq!(stored.summary.as_deref(), Some("Existing summary"));
            assert_eq!(stored.work_phase, "implementation");
            assert_eq!(stored.last_activity, "2026-11-29T09:05:00Z");
        }
        {
            let sessions = state.sessions.lock().unwrap();
            let handle = &sessions["override-live"];
            assert_eq!(handle.info.attention.as_deref(), Some("working"));
            assert_eq!(handle.info.attention_reason, None);
            assert_eq!(handle.info.attention_source(), Some("user"));
            assert!(handle.pending_work_signal.is_none());
        }

        // 2. Lower-priority Peon and agent attention signals cannot silently overwrite user override.
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            let peon_res = store.merge_agent_attention_signal_with_plan(
                "override-live",
                "waiting_for_input",
                None,
                &metadata::PlanPathUpdate::Unchanged,
                "2026-11-29T09:10:00Z",
                "peon",
                0.95,
                false,
            );
            assert_eq!(peon_res, metadata::AttentionMergeResult::Ignored);
            let agent_res = store.merge_agent_attention_signal_with_plan(
                "override-live",
                "blocked",
                None,
                &metadata::PlanPathUpdate::Unchanged,
                "2026-11-29T09:11:00Z",
                "agent",
                1.0,
                false,
            );
            assert_eq!(agent_res, metadata::AttentionMergeResult::Ignored);
            let stored = store.read_session("override-live").unwrap();
            assert_eq!(stored.attention.as_deref(), Some("working"));
            assert_eq!(stored.attention_source(), "user");
        }

        // 3. Another user override cleanly replaces the previous user override.
        let blocked = app
            .session_attention_override(
                "override-live",
                &workspace,
                AttentionOverrideAction::Set,
                Some(ManualAttention::Blocked),
                None,
            )
            .unwrap();
        assert_eq!(
            blocked,
            SessionAttentionOverride {
                attention: Some("blocked".into()),
                automatic: false,
            }
        );

        // 4. Restoring automatic observation clears user ownership and lets Peon/agent resume.
        let restored = app
            .session_attention_override(
                "override-live",
                &workspace,
                AttentionOverrideAction::Automatic,
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            restored,
            SessionAttentionOverride {
                attention: None,
                automatic: true,
            }
        );
        {
            let ws = state.workspace.lock().unwrap();
            let store = &ws.as_ref().unwrap().metadata;
            let stored = store.read_session("override-live").unwrap();
            assert_eq!(stored.attention, None);
            assert_eq!(stored.observed_status, None);
            assert_eq!(stored.attention_source(), "unknown");

            let peon_res = store.merge_agent_attention_signal_with_plan(
                "override-live",
                "idle",
                None,
                &metadata::PlanPathUpdate::Unchanged,
                "2026-11-29T09:12:00Z",
                "peon",
                0.9,
                false,
            );
            assert_eq!(peon_res, metadata::AttentionMergeResult::Accepted);
            let updated = store.read_session("override-live").unwrap();
            assert_eq!(updated.attention.as_deref(), Some("idle"));
            assert_eq!(updated.attention_source(), "peon");
        }

        // 5. Idempotent automatic call on an already-automatic session preserves current automatic attention.
        let idempotent = app
            .session_attention_override(
                "override-live",
                &workspace,
                AttentionOverrideAction::Automatic,
                None,
                None,
            )
            .unwrap();
        assert_eq!(
            idempotent,
            SessionAttentionOverride {
                attention: Some("idle".into()),
                automatic: true,
            }
        );
    }

    #[test]
    fn override_rejects_non_live_sessions_wrong_workspace_and_invalid_arguments() {
        let (dir, state, workspace, app) = live_fixture("override-guards");

        // Wrong workspace -> Conflict.
        assert!(matches!(
            app.session_attention_override(
                "override-guards",
                "/wrong-workspace",
                AttentionOverrideAction::Set,
                Some(ManualAttention::Idle),
                None,
            ),
            Err(SessionError::Conflict)
        ));

        // Missing attention on Set / extra attention on Automatic -> BadRequest.
        assert!(matches!(
            app.session_attention_override(
                "override-guards",
                &workspace,
                AttentionOverrideAction::Set,
                None,
                None,
            ),
            Err(SessionError::BadRequest(_))
        ));
        assert!(matches!(
            app.session_attention_override(
                "override-guards",
                &workspace,
                AttentionOverrideAction::Automatic,
                Some(ManualAttention::Idle),
                None,
            ),
            Err(SessionError::BadRequest(_))
        ));

        // Missing session -> NotFound.
        assert!(matches!(
            app.session_attention_override(
                "does-not-exist",
                &workspace,
                AttentionOverrideAction::Set,
                Some(ManualAttention::Idle),
                None,
            ),
            Err(SessionError::NotFound)
        ));

        // Dead/remembered session (no live handle) -> ConflictWithMessage.
        let mut dead_meta = crate::test_support::test_session_metadata(
            "dead-session",
            "Ended",
            dir.path().display().to_string(),
            "ended",
            "2026-11-29T08:00:00Z",
            "2026-11-29T08:30:00Z",
        );
        dead_meta.lifecycle = "dead".into();
        dead_meta.lifecycle_phase = "ended".into();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&dead_meta);
        assert!(matches!(
            app.session_attention_override(
                "dead-session",
                &workspace,
                AttentionOverrideAction::Set,
                Some(ManualAttention::Working),
                None,
            ),
            Err(SessionError::ConflictWithMessage(_))
        ));

        // Ending live handle -> ConflictWithMessage.
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut("override-guards")
            .unwrap()
            .info
            .lifecycle = "stopping".into();
        assert!(matches!(
            app.session_attention_override(
                "override-guards",
                &workspace,
                AttentionOverrideAction::Set,
                Some(ManualAttention::Working),
                None,
            ),
            Err(SessionError::ConflictWithMessage(_))
        ));
    }

    #[test]
    fn ending_and_reconciling_clear_manual_attention_ownership_while_preserving_snapshots() {
        let (_dir, state, workspace, app) = live_fixture("override-lifecycle");

        app.session_attention_override(
            "override-lifecycle",
            &workspace,
            AttentionOverrideAction::Set,
            Some(ManualAttention::Blocked),
            None,
        )
        .unwrap();

        // Terminal lifecycle transition preserves the user override in the ending
        // snapshot while releasing live manual ownership so a later resumed run
        // does not stay pinned to "user".
        let mut ending_meta = {
            let ws_guard = state.workspace.lock().unwrap();
            ws_guard
                .as_ref()
                .unwrap()
                .metadata
                .read_session("override-lifecycle")
                .unwrap()
        };
        let orphaned_meta = ending_meta.clone();
        assert_eq!(ending_meta.attention_source(), "user");

        let transition = metadata::lifecycle_mutations::LifecycleMutation::Transition {
            status: "ended".into(),
            had_live_handle: true,
            already_ending: false,
            live_phase: Some("active".into()),
            resume: None,
            resumed_from: None,
            timestamp: "2026-11-29T09:10:00Z".into(),
        };
        assert_eq!(
            transition.apply(&mut ending_meta),
            Some(WriteScope::ATTENTION)
        );
        let ending_snapshot = ending_meta
            .ending_observed_status_snapshot
            .clone()
            .expect("ending snapshot captured");
        assert_eq!(ending_snapshot.value.as_deref(), Some("blocked"));
        assert_eq!(ending_snapshot.source, "user");
        assert_eq!(ending_snapshot.attention_origin.as_deref(), Some("user"));
        assert_eq!(ending_meta.attention_source(), "unknown");

        // Finalize also clears manual ownership even if an older record still had
        // user provenance, while retaining the historical final snapshot.
        ending_meta.provenance.attention_source = Some("user".into());
        let finalize = metadata::lifecycle_mutations::LifecycleMutation::Finalize {
            snapshot: ending_snapshot.clone(),
            fallback_status: "ended".into(),
            timestamp: "2026-11-29T09:10:01Z".into(),
        };
        assert_eq!(
            finalize.apply(&mut ending_meta),
            Some(WriteScope::ATTENTION)
        );
        assert_eq!(
            ending_meta
                .final_observed_status_snapshot
                .as_ref()
                .and_then(|s| s.value.as_deref()),
            Some("blocked")
        );
        assert_eq!(
            ending_meta
                .final_observed_status_snapshot
                .as_ref()
                .map(|s| s.source.as_str()),
            Some("user")
        );
        assert_eq!(ending_meta.attention_source(), "unknown");
        assert!(metadata::source_priority::can_overwrite(
            "agent", "unknown", None
        ));
        assert!(metadata::source_priority::can_overwrite(
            "peon", "unknown", None
        ));
        assert!(metadata::source_priority::can_overwrite(
            "process", "unknown", None
        ));

        // Orphaned session reconciliation likewise preserves the historical final
        // snapshot and clears manual ownership.
        let reconciled =
            metadata::reconcile_orphaned_session(orphaned_meta, "2026-11-29T09:11:00Z");
        assert_eq!(
            reconciled
                .final_observed_status_snapshot
                .as_ref()
                .and_then(|s| s.value.as_deref()),
            Some("blocked")
        );
        assert_eq!(
            reconciled
                .final_observed_status_snapshot
                .as_ref()
                .map(|s| s.source.as_str()),
            Some("user")
        );
        assert_eq!(reconciled.attention_source(), "unknown");
    }
}
