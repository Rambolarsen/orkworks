//! Process-local admission and original assignment binding. Report authority
//! and the report cutoff are separate and remain unavailable.
use super::{
    AdmittedCreatedSession, AppState, CreateWorkspaceContext, SessionInfo, WorkspaceIdentity,
    WorkspaceLease, WorkspaceState,
};
use crate::runtime::session_runtime::{RuntimeIdentity, SessionRuntime};
use crate::taskmaster::hierarchy_storage::connection::research::{
    ResearchPreparation, VerifiedAssignment,
};
use std::sync::{Arc, Weak};

pub(super) struct OriginalSession {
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
    ) -> Option<Self> {
        let original = Self {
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
        let original = self.original.take()?;
        if !original.matches_session(&self.info)
            || self.startup.id != original.id
            || self.startup.command.cwd != original.cwd
        {
            return None;
        }
        let assignment = proof?.verify(
            &original.adoption,
            &original.lease,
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
    use super::super::{admit_new_session, tests::git_creation_request};
    use super::{AdmittedCreatedSession, ResearchPreparation};
    use crate::taskmaster::hierarchy_storage::connection::research::test_preparation;
    use crate::{
        git,
        test_support::test_app_state_with_workspace,
        workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
        AppState,
    };
    use std::sync::Arc;

    fn preparation(admitted: &AdmittedCreatedSession, directory: &str) -> ResearchPreparation {
        let original = admitted.original.as_ref().unwrap();
        test_preparation(
            &original.id,
            &original.created_at,
            directory,
            original.adoption.clone(),
            original.lease.clone(),
        )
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
    async fn changing_the_launch_directory_invalidates_the_original_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let mut admitted =
            admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                .await
                .unwrap();
        let proof = preparation(&admitted, &admitted.info.cwd);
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
        let mut admitted =
            admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                .await
                .unwrap();
        assert!(admitted.original.as_ref().unwrap().is_current(&state));
        assert_eq!(admitted.info.cwd, admitted.startup.command.cwd);
        let elsewhere = other.path().to_str().unwrap();
        assert_ne!(admitted.info.cwd, elsewhere);
        let proof = preparation(&admitted, elsewhere);
        let corrected = preparation(&admitted, &admitted.info.cwd);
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
            let mut admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
            let proof = preparation(&admitted, &admitted.info.cwd);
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
            let mut admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
            let original = admitted.original.as_ref().unwrap();
            let foreign = test_preparation(
                &original.id,
                &original.created_at,
                &admitted.info.cwd,
                std::sync::Weak::new(),
                original.lease.clone(),
            );
            assert!(foreign
                .verify(
                    &original.adoption,
                    &original.lease,
                    &original.id,
                    &original.created_at,
                    &original.cwd,
                )
                .is_none());
            let proof = preparation(&admitted, &admitted.info.cwd);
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
            let mut admitted =
                admit_new_session(state.clone(), git_creation_request(&state), git::detect)
                    .await
                    .unwrap();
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
                preparation(&admitted, &admitted.info.cwd)
            });
            assert!(admitted.bind_research(proof).is_none());
        }
    }
}
