//! Process-local admission and original assignment binding. Report authority
//! and the report cutoff are separate and remain unavailable.
use super::{
    AdmittedCreatedSession, AppState, CreateWorkspaceContext, SessionInfo, WorkspaceIdentity,
    WorkspaceLease, WorkspaceState,
};
use crate::runtime::session_runtime::{RuntimeIdentity, SessionRuntime};
pub(super) use crate::taskmaster::hierarchy_storage::connection::research::ResearchReservation;
use crate::taskmaster::hierarchy_storage::connection::research::{
    ResearchPreparation, VerifiedAssignment,
};
use std::sync::{Arc, Weak};

// The allocation owner supplies the reservation. Admission never provisions
// another worktree, transfers a predecessor, or stages files under this ID.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) async fn admit_research(
    state: Arc<AppState>,
    req: super::CreateSessionCommand,
    detect_git: impl Fn(&std::path::Path) -> crate::git::GitContext + Send + Sync + 'static,
    reservation: ResearchReservation,
) -> Result<AdmittedCreatedSession, super::SessionError> {
    if req.worktree_mode == Some(super::WorktreeMode::New)
        || req.continuation_lineage.is_some()
        || !req.initial_images.is_empty()
    {
        return Err(super::SessionError::Conflict);
    }
    let workspace = super::snapshot_create_workspace(&state, None).await?;
    super::admit_in_workspace(state, req, detect_git, workspace, Some(reservation)).await
}

pub(super) struct OriginalSession {
    reservation: Option<ResearchReservation>,
    adoption: Weak<WorkspaceIdentity>,
    lease: Weak<WorkspaceLease>,
    id: String,
    created_at: String,
    cwd: String,
    runtime: RuntimeIdentity,
}

impl OriginalSession {
    // Only the creation path can supply this snapshot. Do not reconstruct it
    // from a later lookup by session ID, including after a resume.
    pub(super) fn capture(
        initial: &CreateWorkspaceContext,
        workspace: &WorkspaceState,
        info: &SessionInfo,
        runtime: &SessionRuntime,
        reservation: Option<ResearchReservation>,
    ) -> Option<Self> {
        let original = Self {
            reservation,
            adoption: initial.adoption.clone()?,
            lease: Arc::downgrade(initial.lease.as_ref()?),
            id: info.id.clone(),
            created_at: info.created_at.clone(),
            cwd: info.cwd.clone(),
            runtime: runtime.identity(),
        };
        original.matches_workspace(workspace).then_some(original)
    }

    fn matches_workspace(&self, workspace: &WorkspaceState) -> bool {
        workspace
            .adopted_identity
            .as_ref()
            .is_some_and(|current| self.adoption.ptr_eq(&Arc::downgrade(current)))
            && workspace
                .lease
                .as_ref()
                .is_some_and(|current| self.lease.ptr_eq(&Arc::downgrade(current)))
    }

    fn matches_session(&self, info: &SessionInfo) -> bool {
        info.id == self.id && info.created_at == self.created_at && info.cwd == self.cwd
    }

    /// Point-in-time identity check only. Contention or poison denies the
    /// snapshot. Neither guard escapes into storage or waiter operations.
    pub(super) fn is_current(&self, state: &AppState) -> bool {
        let Ok(workspace) = state.workspace.try_lock() else {
            return false;
        };
        if !workspace
            .as_ref()
            .is_some_and(|ws| self.matches_workspace(ws))
        {
            return false;
        }
        let Ok(sessions) = state.sessions.try_lock() else {
            return false;
        };
        sessions.get(&self.id).is_some_and(|handle| {
            self.matches_session(&handle.info)
                && !handle.resume_in_progress
                && !matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
                && !handle.runtime.commands_closed()
                && handle.runtime.matches_identity(&self.runtime)
        })
    }
}

// No caller can supply a generation. Consume the admission once, and keep the
// complete verified member paired with it. This is not a report capability.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct BoundLaunch {
    original: OriginalSession,
    assignment: VerifiedAssignment,
    generation: String,
}

impl BoundLaunch {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn current(&self, state: &AppState) -> Option<(&VerifiedAssignment, &str)> {
        self.original
            .is_current(state)
            .then_some((&self.assignment, self.generation.as_str()))
    }
}

impl AdmittedCreatedSession {
    // The production store cannot yet supply this proof. Never source it from
    // ordinary metadata or synthesize it on resume.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn bind_research(
        &mut self,
        proof: Option<ResearchPreparation>,
    ) -> Option<BoundLaunch> {
        // Take the one original admission even on refusal. A later worktree
        // report cannot change the command that is about to start.
        let mut original = self.original.take()?;
        let reservation = original.reservation.take()?;
        if !original.matches_session(&self.info)
            || self.startup.id != original.id
            || self.startup.command.cwd != original.cwd
        {
            return None;
        }
        let assignment = proof?.verify(
            &reservation,
            &original.id,
            &original.created_at,
            &original.cwd,
        )?;
        // Canonical hashing and OS entropy both precede the final owner check.
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).ok()?;
        let generation = hex::encode(bytes);
        if !original.is_current(&self.startup.state) {
            return None;
        }
        Some(BoundLaunch {
            original,
            assignment,
            generation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::sql_attention::tests::{Fixture as SqlFixture, CREATED};
    use super::super::{admit_new_session, tests::git_creation_request, SessionError};
    use super::{admit_research, AdmittedCreatedSession, ResearchPreparation};
    use crate::taskmaster::hierarchy_storage::connection::research::{
        test_reservation, TestReservation,
    };
    use crate::{
        git,
        test_support::test_app_state_with_workspace,
        workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
        AppState,
    };
    use std::sync::Arc;

    fn reserve(state: &AppState, id: uuid::Uuid, directory: Option<&str>) -> TestReservation {
        let workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_ref().unwrap();
        test_reservation(
            id,
            directory.unwrap_or_else(|| ws.path.to_str().unwrap()),
            Arc::downgrade(ws.adopted_identity.as_ref().unwrap()),
            Arc::downgrade(ws.lease.as_ref().unwrap()),
        )
    }

    async fn admit(
        state: &Arc<AppState>,
        reserved: &TestReservation,
    ) -> Result<AdmittedCreatedSession, SessionError> {
        admit_research(
            state.clone(),
            git_creation_request(state),
            git::detect,
            reserved.issue(),
        )
        .await
    }

    async fn prepared(state: &Arc<AppState>) -> (AdmittedCreatedSession, ResearchPreparation) {
        let reserved = reserve(state, uuid::Uuid::new_v4(), None);
        let admitted = admit(state, &reserved).await.unwrap();
        let proof = reserved.attach(&admitted.info.created_at);
        (admitted, proof)
    }

    fn adopted(root: &std::path::Path) -> Arc<AppState> {
        let state = test_app_state_with_workspace(root);
        let adoption = Arc::new(WorkspaceIdentity::resolve(root).unwrap());
        let lease = Arc::new(WorkspaceLease::acquire(&root.join(".orkworks-test")).unwrap());
        {
            let mut workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.adopted_identity = Some(adoption);
            ws.lease = Some(lease);
        }
        state
    }

    #[tokio::test]
    async fn original_requires_exact_session_creation_and_launch() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let admitted = admit_new_session(state.clone(), git_creation_request(&state), git::detect)
            .await
            .unwrap();
        let original = admitted.original.unwrap();
        assert!(original.is_current(&state));
        {
            let _busy = state.sessions.lock().unwrap();
            assert!(!original.is_current(&state));
        }
        let id = &admitted.info.id;
        let change = |edit: fn(&mut crate::SessionHandle)| {
            edit(state.sessions.lock().unwrap().get_mut(id).unwrap());
            assert!(!original.is_current(&state));
        };
        change(|h| h.info.created_at.push('x'));
        change(|h| {
            h.info.created_at.pop();
            h.resume_in_progress = true;
        });
        change(|h| {
            h.resume_in_progress = false;
            h.runtime.runtime_instance_id.push('x');
        });
        change(|h| {
            h.runtime = crate::runtime::session_runtime::SessionRuntime::detached_test();
        });
        state.sessions.lock().unwrap().remove(id);
        assert!(!original.is_current(&state));
    }

    #[tokio::test]
    async fn missing_authority_preserves_ordinary_admission() {
        for missing_lease in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let state = adopted(dir.path());
            {
                let mut workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_mut().unwrap();
                if missing_lease {
                    ws.lease = None;
                } else {
                    ws.adopted_identity = None;
                }
            }
            let admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
            assert!(admitted.original.is_none());
            assert!(state
                .sessions
                .lock()
                .unwrap()
                .contains_key(&admitted.info.id));
        }
    }

    #[tokio::test]
    async fn same_path_readoption_and_reacquired_lease_invalidate_original() {
        for replace_lease in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let state = adopted(dir.path());
            let admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
            let original = admitted.original.unwrap();
            if replace_lease {
                state.workspace.lock().unwrap().as_mut().unwrap().lease = None;
                let lease = WorkspaceLease::acquire(&dir.path().join(".orkworks-test")).unwrap();
                state.workspace.lock().unwrap().as_mut().unwrap().lease = Some(Arc::new(lease));
            } else {
                let new = WorkspaceIdentity::resolve(dir.path()).unwrap();
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .adopted_identity = Some(Arc::new(new));
            }
            assert!(!original.is_current(&state));
        }
    }
    #[tokio::test]
    async fn replacement_during_scan_cannot_supply_original_adoption() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let owner = state.clone();
        let admitted =
            admit_new_session(state.clone(), git_creation_request(&state), move |path| {
                let replacement = Arc::new(WorkspaceIdentity::resolve(path).unwrap());
                owner
                    .workspace
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .adopted_identity = Some(replacement);
                git::detect(path)
            })
            .await
            .unwrap();
        assert!(admitted.original.is_none());
    }

    #[tokio::test]
    async fn restart_at_same_path_cannot_restore_original() {
        let dir = tempfile::tempdir().unwrap();
        let original = {
            let state = adopted(dir.path());
            let admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
            admitted.original.unwrap()
        };
        let restarted = adopted(dir.path());
        assert!(!original.is_current(&restarted));
    }

    #[tokio::test]
    async fn research_admission_uses_the_child_id_frozen_before_creation() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let child = uuid::Uuid::new_v4();
        let reservation = reserve(&state, child, None);
        let reserved = child.to_string();
        let mut admitted = admit(&state, &reservation).await.unwrap();
        assert_eq!(admitted.info.id, reserved);
        assert_eq!(admitted.startup.id, reserved);
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&reserved)
            .unwrap();
        assert_eq!(saved.id, reserved);
        assert_eq!(saved.created_at, admitted.info.created_at);
        let proof = reservation.attach(&admitted.info.created_at);
        let launch = admitted.bind_research(Some(proof)).unwrap();
        assert!(launch.current(&state).is_some());
    }

    #[tokio::test]
    async fn reserved_child_requires_the_same_adoption_before_and_after_scan() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let id = uuid::Uuid::new_v4();
        let reservation = reserve(&state, id, None);
        let owner = state.clone();
        let result = admit_research(
            state.clone(),
            git_creation_request(&state),
            move |path| {
                let replacement = WorkspaceIdentity::resolve(path).unwrap();
                owner
                    .workspace
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .adopted_identity = Some(Arc::new(replacement));
                git::detect(path)
            },
            reservation.issue(),
        )
        .await;
        assert!(matches!(result, Err(SessionError::Conflict)));
        // The original reservation also fails at entry under the replacement.
        let retry = admit_research(
            state.clone(),
            git_creation_request(&state),
            |_| panic!("stale reservation reached the scan"),
            reservation.issue(),
        )
        .await;
        assert!(matches!(retry, Err(SessionError::Conflict)));
        assert!(state.sessions.lock().unwrap().is_empty());
        assert!(!state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .session_file_exists(&id.to_string())
            .unwrap());
    }

    #[tokio::test]
    async fn a_different_reserved_child_cannot_bind_or_retry() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let other = reserve(&state, uuid::Uuid::new_v4(), None);
        let (mut admitted, correct) = prepared(&state).await;
        let wrong = other.attach(&admitted.info.created_at);
        assert!(admitted.bind_research(Some(wrong)).is_none());
        assert!(admitted.bind_research(Some(correct)).is_none());
    }

    #[tokio::test]
    async fn reused_child_cannot_replace_a_live_session_even_without_a_record() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let reservation = reserve(&state, uuid::Uuid::new_v4(), None);
        let first = admit(&state, &reservation).await.unwrap();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .delete_session(&first.info.id)
            .unwrap();
        assert!(matches!(
            admit(&state, &reservation).await,
            Err(SessionError::Conflict)
        ));
        assert!(first.original.unwrap().is_current(&state));
        assert_eq!(state.sessions.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn reused_child_cannot_replace_a_saved_session_without_a_live_handle() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let reservation = reserve(&state, uuid::Uuid::new_v4(), None);
        let first = admit(&state, &reservation).await.unwrap();
        state
            .sessions
            .lock()
            .unwrap()
            .remove(&first.info.id)
            .unwrap();
        assert!(matches!(
            admit(&state, &reservation).await,
            Err(SessionError::Conflict)
        ));
        assert!(state.sessions.lock().unwrap().is_empty());
        let saved = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .read_session(&first.info.id)
            .unwrap();
        assert_eq!(saved.created_at, first.info.created_at);
    }

    #[tokio::test]
    async fn reused_child_preserves_unreadable_and_quarantined_records() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let reader = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .session_reader();
        for quarantine in [false, true] {
            let id = uuid::Uuid::new_v4();
            let reservation = reserve(&state, id, None);
            let path = reader.record_path(&id.to_string()).unwrap();
            let occupied = if quarantine {
                path.with_extension("json.corrupt")
            } else {
                path.clone()
            };
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&occupied, b"broken").unwrap();
            assert!(matches!(
                admit(&state, &reservation).await,
                Err(SessionError::Conflict)
            ));
            assert!(state.sessions.lock().unwrap().is_empty());
            assert_eq!(std::fs::read(&occupied).unwrap(), b"broken");
            assert_eq!(path.exists(), !quarantine);
        }
    }

    async fn adopted_sql() -> SqlFixture {
        let fixture = SqlFixture::new("host", "codex", None).await;
        {
            let mut workspace = fixture.state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.adopted_identity = Some(Arc::new(WorkspaceIdentity::resolve(&ws.path).unwrap()));
        }
        fixture
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reused_child_cannot_replace_an_existing_sql_record() {
        let fixture = adopted_sql().await;
        let state = &fixture.state;
        let child = uuid::Uuid::new_v4();
        let reservation = reserve(state, child, None);
        let id = child.to_string();
        // A busy lane alone does not prove the ID has been used.
        let busy = fixture.store.session_lane(&id).unwrap().lock_owned().await;
        assert!(matches!(
            admit(state, &reservation).await,
            Err(SessionError::Internal(_))
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(&id));
        assert!(fixture.store.get(id.clone()).await.unwrap().is_none());
        drop(busy);
        let first = admit(state, &reservation).await.unwrap();
        assert_eq!(first.info.id, id);
        let saved = fixture.store.get(id.clone()).await.unwrap().unwrap();
        // A concurrent winner can still own the SQL lane when the losing
        // scan reaches registration. It must not invite a storage retry.
        let busy = fixture.store.session_lane(&id).unwrap().lock_owned().await;
        let competing = admit(state, &reservation).await;
        drop(busy);
        assert!(matches!(competing, Err(SessionError::Conflict)));
        assert!(first.original.unwrap().is_current(state));
        state.sessions.lock().unwrap().remove(&id).unwrap();
        // A reader can hold the saved record with no live handle.
        let held = super::super::SavedRecord::hold(state, &id)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            admit(state, &reservation).await,
            Err(SessionError::Conflict)
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(&id));
        assert_eq!(fixture.store.get(id.clone()).await.unwrap().unwrap(), saved);
        drop(held);
        assert!(matches!(
            admit(state, &reservation).await,
            Err(SessionError::Conflict)
        ));
        assert!(!state.sessions.lock().unwrap().contains_key(&id));
        assert_eq!(fixture.store.get(id).await.unwrap().unwrap(), saved);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pending_sql_deletion_keeps_the_child_id_occupied() {
        let fixture = adopted_sql().await;
        let store = &fixture.store;
        let child = uuid::Uuid::new_v4();
        let id = child.to_string();
        let reservation = reserve(&fixture.state, child, None);
        let closed = crate::test_support::test_session_metadata(
            &id,
            "closed",
            fixture.record().await.workspace,
            "ended",
            CREATED,
            CREATED,
        );
        store
            .create(serde_json::to_value(closed).unwrap())
            .await
            .unwrap();
        store
            .begin_delete(id.clone(), CREATED.into(), "1".into(), "0".into())
            .await
            .unwrap();
        assert!(store.exists(vec![id.clone()]).await.unwrap().is_empty());
        let deletion = || store.deletion_record(id.clone(), CREATED.into());
        let before = serde_json::to_value(deletion().await.unwrap().unwrap()).unwrap();
        for held in [false, true] {
            let _lane = if held {
                Some(store.session_lane(&id).unwrap().lock_owned().await)
            } else {
                None
            };
            assert!(
                matches!(
                    admit(&fixture.state, &reservation).await,
                    Err(SessionError::Conflict)
                ),
                "held = {held}"
            );
            assert!(!fixture.state.sessions.lock().unwrap().contains_key(&id));
            assert_eq!(
                serde_json::to_value(deletion().await.unwrap().unwrap()).unwrap(),
                before
            );
        }
    }

    #[tokio::test]
    async fn reserved_child_reports_a_storage_failure_when_the_directory_is_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let reservation = reserve(&state, uuid::Uuid::new_v4(), None);
        let records = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .sessions_dir();
        std::fs::create_dir_all(records.parent().unwrap()).unwrap();
        std::fs::write(&records, b"blocked").unwrap();
        assert!(matches!(
            admit(&state, &reservation).await,
            Err(SessionError::Internal(_))
        ));
        assert!(state.sessions.lock().unwrap().is_empty());
        assert_eq!(std::fs::read(records).unwrap(), b"blocked");
    }

    #[tokio::test]
    async fn ordinary_admission_cannot_be_promoted_by_a_later_reservation() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let mut admitted =
            admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                .await
                .unwrap();
        let forged = reserve(&state, admitted.info.id.parse().unwrap(), None);
        let proof = forged.attach(&admitted.info.created_at);
        assert!(admitted.bind_research(Some(proof)).is_none());
    }

    #[tokio::test]
    async fn changing_the_launch_directory_invalidates_the_original_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let (mut admitted, proof) = prepared(&state).await;
        let launch = admitted.bind_research(Some(proof)).unwrap();
        assert!(launch.current(&state).is_some());
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&admitted.info.id)
            .unwrap()
            .info
            .cwd
            .push_str("/.");
        assert!(launch.current(&state).is_none());
    }

    #[tokio::test]
    async fn preparation_for_another_directory_cannot_bind_the_admitted_launch() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let elsewhere = other.path().to_str().unwrap();
        let child = uuid::Uuid::new_v4();
        let reservation = reserve(&state, child, Some(elsewhere));
        let mut admitted = admit(&state, &reservation).await.unwrap();
        assert!(admitted.original.as_ref().unwrap().is_current(&state));
        assert_eq!(admitted.info.cwd, admitted.startup.command.cwd);
        assert_ne!(admitted.info.cwd, elsewhere);
        let proof = reservation.attach(&admitted.info.created_at);
        let corrected = reserve(&state, child, None).attach(&admitted.info.created_at);
        // Moving the reported task worktree cannot repair a wrong launch.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&admitted.info.id).unwrap();
            handle.info.worktree_binding = Some(crate::session_location::WorktreeBinding {
                root: elsewhere.into(),
                common_dir: other.path().join(".git").to_str().unwrap().into(),
            });
        }
        assert!(admitted.bind_research(Some(proof)).is_none());
        assert!(admitted.bind_research(Some(corrected)).is_none());
        assert!(state
            .sessions
            .lock()
            .unwrap()
            .contains_key(&admitted.info.id));
    }

    #[tokio::test]
    async fn the_command_and_admission_must_both_match_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let changes: &[fn(&mut AdmittedCreatedSession)] = &[
            |a| a.startup.command.cwd.push_str("/."),
            |a| a.info.cwd.push_str("/."),
            |a| a.startup.id.push('x'),
        ];
        for change in changes {
            let (mut admitted, proof) = prepared(&state).await;
            change(&mut admitted);
            assert!(admitted.bind_research(Some(proof)).is_none());
            assert!(admitted.original.is_none());
        }
    }

    #[tokio::test]
    async fn launch_generation_is_fresh_and_fenced_by_the_original_owner() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let mut previous = None;
        for _ in 0..2 {
            let (mut admitted, proof) = prepared(&state).await;
            let original = admitted.original.as_ref().unwrap();
            let foreign = test_reservation(
                original.id.parse().unwrap(),
                &admitted.info.cwd,
                std::sync::Weak::new(),
                original.lease.clone(),
            )
            .attach(&original.created_at);
            assert!(foreign
                .verify(
                    original.reservation.as_ref().unwrap(),
                    &original.id,
                    &original.created_at,
                    &original.cwd,
                )
                .is_none());
            let launch = admitted.bind_research(Some(proof)).unwrap();
            assert!(admitted.original.is_none());
            let (_, generation) = launch.current(&state).unwrap();
            assert_eq!(generation.len(), 64);
            assert!(generation
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
            assert_ne!(previous.as_deref(), Some(generation));
            previous = Some(generation.to_owned());
            let mut sessions = state.sessions.lock().unwrap();
            sessions
                .get_mut(&admitted.info.id)
                .unwrap()
                .resume_in_progress = true;
            drop(sessions);
            assert!(launch.current(&state).is_none());
        }
    }

    #[tokio::test]
    async fn missing_proof_or_stale_runtime_cannot_issue_a_generation() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        for stale in [false, true] {
            let (mut admitted, proof) = prepared(&state).await;
            let proof = stale.then(|| {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(&admitted.info.id)
                    .unwrap()
                    .runtime
                    .runtime_instance_id
                    .push('x');
                proof
            });
            assert!(admitted.bind_research(proof).is_none());
        }
    }
}
