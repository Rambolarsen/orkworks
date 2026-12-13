//! Process-local evidence only. A future assignment owner must separately bind a
//! fresh hierarchy launch generation and enforce the report cutoff.
use super::{
    AppState, CreateWorkspaceContext, SessionInfo, WorkspaceIdentity, WorkspaceLease,
    WorkspaceState,
};
use crate::runtime::session_runtime::{RuntimeIdentity, SessionRuntime};
use std::sync::{Arc, Weak};

pub(super) struct OriginalSession {
    adoption: Weak<WorkspaceIdentity>,
    lease: Weak<WorkspaceLease>,
    id: String,
    created_at: String,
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

    /// Point-in-time identity check only. Contention or poison denies the
    /// snapshot. Neither guard escapes into storage or waiter operations.
    #[cfg_attr(not(test), allow(dead_code))] // Awaiting the durable assignment owner.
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
            handle.info.id == self.id
                && handle.info.created_at == self.created_at
                && !handle.resume_in_progress
                && !matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
                && !handle.runtime.commands_closed()
                && handle.runtime.matches_identity(&self.runtime)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{admit_new_session, tests::git_creation_request};
    use crate::{
        git,
        test_support::test_app_state_with_workspace,
        workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
        AppState,
    };
    use std::sync::Arc;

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
}
