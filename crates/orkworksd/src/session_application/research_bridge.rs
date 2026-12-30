//! Process-local admission and original assignment binding. The private
//! report model can check an attached waiter. It grants no report authority.
mod delivery;
pub(crate) mod start;
use super::{
    AdmittedCreatedSession, AppState, CreateSessionCommand, CreateWorkspaceContext,
    ResolvedSessionLaunch, SessionError, SessionInfo, WorkspaceIdentity, WorkspaceLease,
    WorkspaceState,
};
use crate::harness::registry::ResolvedHarnessRegistry;
use crate::runtime::session_runtime::{RuntimeIdentity, SessionRuntime};
pub(super) use crate::taskmaster::hierarchy_storage::connection::research::ResearchReservation;
use crate::taskmaster::hierarchy_storage::connection::research::{
    ResearchDirectory, ResearchPreparation, ReviewedHarness, VerifiedAssignment,
};
use delivery::Delivery;
use std::sync::{Arc, Weak};

// The allocation owner supplies the reservation. Admission never provisions
// another worktree, transfers a predecessor, or stages files under this ID.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) async fn admit_research(
    state: Arc<AppState>,
    req: CreateSessionCommand,
    detect_git: impl Fn(&std::path::Path) -> crate::git::GitContext + Send + Sync + 'static,
    reservation: ResearchReservation,
) -> Result<AdmittedCreatedSession, SessionError> {
    let workspace = super::snapshot_create_workspace(&state, None).await?;
    super::admit_in_workspace(state, req, detect_git, workspace, Some(reservation)).await
}

// Check the request before ordinary resolution can choose a default, invoke
// model discovery, or start provisioning anything on the child's behalf.
pub(super) fn check_request(
    reservation: &ResearchReservation,
    req: &CreateSessionCommand,
    state: &AppState,
) -> Result<Arc<ResolvedHarnessRegistry>, SessionError> {
    let approved = reservation
        .approved_command()
        .ok_or(SessionError::Conflict)?;
    let registry = state
        .harness_catalog
        .try_read()
        .map_err(|_| SessionError::Conflict)?
        .clone();
    if req.harness_id.as_deref() != Some("codex")
        || req.model.as_deref() != Some(approved.model)
        || req.initial_prompt.as_deref() != Some(approved.prompt)
        || req.reasoning_effort.is_some()
        || req.worktree_mode.is_some()
        || req.expected_workspace_path.is_some()
        || req.base_ref.is_some()
        || req.terminal_color.is_some()
        || req.continuation_lineage.is_some()
        || !req.initial_images.is_empty()
        || !approved.harness.matches_definition(&registry)
    {
        return Err(SessionError::Conflict);
    }
    Ok(registry)
}

// Never read an executable on the async worker or under a catalog, session
// or workspace guard. Reacquire current state after the file check.
async fn check_executable(harness: ReviewedHarness) -> Option<ReviewedHarness> {
    tokio::task::spawn_blocking(move || {
        harness.verify_executable()?;
        Some(harness)
    })
    .await
    .ok()?
}

pub(super) async fn check_prepared(
    reservation: &ResearchReservation,
    state: &AppState,
    launch: &ResolvedSessionLaunch,
    initial: Option<&str>,
    runtime_prompt: Option<&str>,
) -> Result<ReviewedHarness, SessionError> {
    let approved = reservation
        .approved_command()
        .ok_or(SessionError::Conflict)?;
    if !approved.matches_startup(
        launch.session_harness_id.as_deref(),
        launch.model.as_deref(),
        initial,
        runtime_prompt,
        &launch.command,
    ) {
        return Err(SessionError::Conflict);
    }
    let harness = check_executable(approved.harness)
        .await
        .ok_or(SessionError::Conflict)?;
    let catalog = state
        .harness_catalog
        .try_read()
        .map_err(|_| SessionError::Conflict)?
        .clone();
    if !harness.matches_definition(&catalog) || !reservation.directory_is_current() {
        return Err(SessionError::Conflict);
    }
    Ok(harness)
}

pub(super) async fn select_child(
    workspace: &CreateWorkspaceContext,
    reservation: ResearchReservation,
) -> Result<(String, String, ResearchReservation), super::SessionError> {
    use super::SessionError;
    let id = reservation
        .child_id(
            workspace.adoption.as_ref().ok_or(SessionError::Conflict)?,
            &Arc::downgrade(workspace.lease.as_ref().ok_or(SessionError::Conflict)?),
        )
        .ok_or(SessionError::Conflict)?;
    // A Git location check can reject a foreign or nested checkout. Only
    // the original allocation supplies the launch directory and authority.
    let parent = workspace.cwd.clone();
    tokio::task::spawn_blocking(move || {
        let cwd = reservation.launch_directory()?;
        let binding = crate::session_location::WorktreeBinding::resolve(&parent, &cwd).ok()?;
        (binding.root == cwd).then_some((id, cwd, reservation))
    })
    .await
    .map_err(|_| SessionError::Internal("Research directory check failed"))?
    .ok_or(SessionError::Conflict)
}

pub(super) struct OriginalSession {
    reservation: Option<ResearchReservation>,
    research_model: Option<String>,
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
            research_model: match &reservation {
                Some(_) => Some(info.model_id.clone()?),
                None => None,
            },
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
        info.id == self.id
            && info.created_at == self.created_at
            && info.cwd == self.cwd
            && self.research_model.as_ref().is_none_or(|model| {
                info.harness_id.as_deref() == Some("codex")
                    && info.harness == info.harness_id
                    && info.model_id.as_ref() == Some(model)
                    && info.model == info.model_id
                    && info.model_provider_id.is_none()
            })
    }

    /// A missing snapshot (contention or poison) denies this check. Only
    /// an observed mismatch establishes that the original has been lost.
    #[cfg(test)]
    fn is_current(&self, state: &AppState) -> Option<bool> {
        self.matches_at(state, None)
    }

    fn matches_at(&self, state: &AppState, spawned: Option<bool>) -> Option<bool> {
        self.inspect_at(state, spawned, |runtime| runtime.is_some())
    }

    // Only short in-memory checks under the original workspace and session
    // guards. Never wait for either lock, run a peer callback or perform I/O.
    fn inspect_at<T>(
        &self,
        state: &AppState,
        spawned: Option<bool>,
        inspect: impl FnOnce(Option<&SessionRuntime>) -> T,
    ) -> Option<T> {
        let workspace = state.workspace.try_lock().ok()?;
        if !workspace
            .as_ref()
            .is_some_and(|ws| self.matches_workspace(ws))
        {
            return Some(inspect(None));
        }
        let sessions = state.sessions.try_lock().ok()?;
        let current = sessions.get(&self.id).filter(|handle| {
            self.matches_session(&handle.info)
                && !handle.resume_in_progress
                && !matches!(handle.info.lifecycle_phase.as_str(), "ending" | "ended")
                && !handle.runtime.commands_closed()
                && handle.runtime.matches_identity(&self.runtime)
                && spawned.is_none_or(|expected| handle.runtime.startup_spawned() == expected)
        });
        Some(inspect(current.map(|handle| &handle.runtime)))
    }
}

// No caller can supply a generation. Consume the admission once, and keep the
// complete verified member paired with it. This is not a report capability.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct BoundLaunch {
    original: OriginalSession,
    checks: Option<(ResearchDirectory, ReviewedHarness)>,
    assignment: VerifiedAssignment,
    generation: String,
}

impl BoundLaunch {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) async fn current(
        &mut self,
        state: &AppState,
    ) -> Option<(&VerifiedAssignment, &str)> {
        self.revalidate(state, None).await?;
        Some((&self.assignment, self.generation.as_str()))
    }

    async fn revalidate(&mut self, state: &AppState, spawned: Option<bool>) -> Option<()> {
        // Cancellation or an observed file change retires the launch.
        // Restore the checks before trying locks so contention is transient.
        let (directory, harness) = self.checks.take()?;
        let harness = check_executable(harness).await?;
        if !directory.is_current() {
            return None;
        }
        self.checks = Some((directory, harness));
        let (_, harness) = self.checks.as_ref()?;
        // Hash only after releasing the catalog lock.
        let catalog = state.harness_catalog.try_read().ok()?.clone();
        if !harness.matches_definition(&catalog) || !self.original.matches_at(state, spawned)? {
            self.checks = None;
            return None;
        }
        Some(())
    }
}

impl AdmittedCreatedSession {
    // The production store cannot yet supply this proof. Never source it from
    // ordinary metadata or synthesize it on resume.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) async fn bind_research(
        &mut self,
        proof: Option<ResearchPreparation>,
        delivery: Delivery,
    ) -> Option<BoundLaunch> {
        // Take the one original admission even on refusal. A later worktree
        // report cannot change the command that is about to start.
        let mut original = self.original.take()?;
        let reservation = original.reservation.take()?;
        let approved = reservation.approved_command()?;
        if !original.matches_session(&self.info)
            || self.startup.id != original.id
            || self.startup.run_generation != original.runtime.run_generation
            || self.startup.command.cwd != original.cwd
            || !approved.matches_startup(
                self.startup.harness_id.as_deref(),
                self.info.model_id.as_deref(),
                self.initial_prompt.as_deref(),
                self.startup.runtime_initial_prompt.as_deref(),
                &self.startup.command,
            )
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
        let harness = approved.harness;
        let startup = approved.startup;
        let mut launch = BoundLaunch {
            original,
            checks: Some((reservation.into_directory(), harness)),
            assignment,
            generation,
        };
        // Check ownership on both sides of the handoff. No state lock
        // crosses the wait, and the launch stays private until it succeeds.
        launch.revalidate(&self.startup.state, Some(false)).await?;
        delivery.confirm(&launch.original, startup).await?;
        launch.revalidate(&self.startup.state, Some(false)).await?;
        Some(launch)
    }
}

#[cfg(test)]
mod tests {
    mod delivery;
    mod executable;

    use super::super::sql_attention::tests::{Fixture as SqlFixture, CREATED};
    use super::super::{admit_new_session, tests::git_creation_request, SessionError};
    use super::{admit_research, AdmittedCreatedSession, ResearchPreparation};
    use crate::taskmaster::hierarchy_storage::connection::research::{
        install_program, test_catalog, test_program, test_reservation, TestReservation,
    };
    use crate::{
        git,
        session_location::canonical_git_path,
        test_support::test_app_state_with_workspace,
        workspace_runtime::{WorkspaceIdentity, WorkspaceLease},
        AppState,
    };
    use std::{path::Path, sync::Arc};

    fn linked_child(parent: &Path, child: &Path) {
        let repo = git2::Repository::init(parent).unwrap();
        repo.set_head("refs/heads/main").unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        let tree = repo
            .find_tree(repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
            .unwrap();
        repo.worktree("research-child", child, None).unwrap();
    }

    fn replace_child(child: &Path) {
        let moved = child.with_file_name("original");
        std::fs::rename(child, &moved).unwrap();
        std::fs::create_dir(child).unwrap();
        // Even the same root path, Git registration and branch cannot
        // establish that this is the directory the allocator handed over.
        std::fs::copy(moved.join(".git"), child.join(".git")).unwrap();
    }

    fn reserve(state: &AppState, id: uuid::Uuid, directory: Option<&str>) -> TestReservation {
        let (parent, adoption, lease) = {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            (
                ws.path.clone(),
                Arc::downgrade(ws.adopted_identity.as_ref().unwrap()),
                Arc::downgrade(ws.lease.as_ref().unwrap()),
            )
        };
        let child = canonical_git_path(&parent).unwrap().join("child");
        if directory.is_none() && !child.exists() {
            linked_child(&parent, &child);
        }
        test_reservation(
            id,
            directory.unwrap_or_else(|| child.to_str().unwrap()),
            &test_program(&parent),
            adoption,
            lease,
        )
    }

    fn approved_request() -> super::super::CreateSessionCommand {
        super::super::CreateSessionCommand {
            harness_id: Some("codex".into()),
            model: Some("fixture-model".into()),
            initial_prompt: Some("Answer only the approved retained-file questions.".into()),
            ..Default::default()
        }
    }

    fn change_codex(state: &AppState) {
        let program = test_program(&state.workspace.lock().unwrap().as_ref().unwrap().path);
        state
            .harness_store
            .mutate(&state.harness_catalog, |document| {
                // Keep the executable and explicit --model arguments identical.
                // A changed definition alone must invalidate the reviewed snapshot.
                let patch = document.overrides.entry("codex".into()).or_default();
                patch.launch = Some(crate::harness::definition::LaunchPatch {
                    command: Some(program),
                    ..Default::default()
                });
                patch.default_model = Some(Some("different-default".into()));
                Ok(())
            })
            .unwrap();
    }

    async fn admit(
        state: &Arc<AppState>,
        reserved: &TestReservation,
    ) -> Result<AdmittedCreatedSession, SessionError> {
        admit_research(
            state.clone(),
            approved_request(),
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

    pub(super) async fn delivered() -> (
        tempfile::TempDir,
        Arc<AppState>,
        AdmittedCreatedSession,
        super::BoundLaunch,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let (mut admitted, proof) = prepared(&state).await;
        let launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        (dir, state, admitted, launch)
    }

    fn adopted(root: &std::path::Path) -> Arc<AppState> {
        let state = test_app_state_with_workspace(root);
        *state.harness_catalog.write().unwrap() = test_catalog(&install_program(root));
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
        assert_eq!(original.is_current(&state), Some(true));
        {
            let _busy = state.sessions.lock().unwrap();
            assert_eq!(original.is_current(&state), None);
        }
        let id = &admitted.info.id;
        let change = |edit: fn(&mut crate::SessionHandle)| {
            edit(state.sessions.lock().unwrap().get_mut(id).unwrap());
            assert_eq!(original.is_current(&state), Some(false));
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
        assert_eq!(original.is_current(&state), Some(false));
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
            assert_eq!(original.is_current(&state), Some(false));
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
        assert_eq!(original.is_current(&restarted), Some(false));
    }

    #[tokio::test]
    async fn research_rejects_unapproved_inputs_before_scan_or_persistence() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let changes: &[fn(&mut super::super::CreateSessionCommand)] = &[
            |r| r.initial_prompt.as_mut().unwrap().push(' '),
            |r| r.initial_prompt = None,
            |r| r.harness_id = Some("opencode".into()),
            |r| r.harness_id = Some("unknown".into()),
            |r| r.harness_id = None,
            |r| r.model = Some("different-model".into()),
            |r| r.model = None,
            |r| r.reasoning_effort = Some("high".into()),
            |r| r.worktree_mode = Some(super::super::WorktreeMode::New),
            |r| r.base_ref = Some("main".into()),
            |r| r.expected_workspace_path = Some("another-root".into()),
        ];
        for (index, change) in changes.iter().enumerate() {
            let id = uuid::Uuid::new_v4();
            let reserved = reserve(&state, id, None);
            let mut request = approved_request();
            change(&mut request);
            let result = admit_research(
                state.clone(),
                request,
                |_| panic!("a rejected request reached the Git scan"),
                reserved.issue(),
            )
            .await;
            assert!(
                matches!(result, Err(SessionError::Conflict)),
                "case {index}"
            );
            assert!(!state.sessions.lock().unwrap().contains_key(&id.to_string()));
            let workspace = state.workspace.lock().unwrap();
            assert!(workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&id.to_string())
                .is_none());
        }
    }

    #[tokio::test]
    async fn research_requires_the_same_definition_before_and_after_the_scan() {
        for before in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let state = adopted(dir.path());
            let id = uuid::Uuid::new_v4();
            let reserved = reserve(&state, id, None);
            if before {
                change_codex(&state);
            }
            let owner = state.clone();
            let result = admit_research(
                state.clone(),
                approved_request(),
                move |path| {
                    assert!(!before, "changed definition reached the scan");
                    change_codex(&owner);
                    git::detect(path)
                },
                reserved.issue(),
            )
            .await;
            assert!(matches!(result, Err(SessionError::Conflict)));
            assert!(state.sessions.lock().unwrap().is_empty());
            let workspace = state.workspace.lock().unwrap();
            assert!(workspace
                .as_ref()
                .unwrap()
                .metadata
                .read_session(&id.to_string())
                .is_none());
        }
    }

    #[tokio::test]
    async fn a_changed_research_launch_cannot_bind_even_after_repair() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let id = uuid::Uuid::new_v4();
        let reserved = reserve(&state, id, None);
        let mut admitted = admit(&state, &reserved).await.unwrap();
        let created = &admitted.info.created_at;
        let proof = reserved.attach(created);
        let repaired = reserve(&state, id, None).attach(created);
        let actual = admitted.startup.runtime_initial_prompt.take();
        assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
        admitted.startup.runtime_initial_prompt = actual;
        assert!(admitted.bind_with_peer(Some(repaired)).await.is_none());
    }

    #[tokio::test]
    async fn a_changed_catalog_or_live_model_refuses_research_binding() {
        for catalog in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let state = adopted(dir.path());
            let (mut admitted, proof) = prepared(&state).await;
            if catalog {
                change_codex(&state);
            } else {
                state
                    .sessions
                    .lock()
                    .unwrap()
                    .get_mut(&admitted.info.id)
                    .unwrap()
                    .info
                    .model_id = None;
            }
            assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
            assert!(admitted.original.is_none());
        }
    }

    enum Busy {
        Catalog,
        Sessions,
    }

    async fn assert_temporarily_busy(
        state: &Arc<AppState>,
        launch: &mut super::BoundLaunch,
        busy: Busy,
    ) {
        // A separate owner holds the lock while the async check runs.
        let owner = state.clone();
        let (held, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let pause = || {
                held.send(()).unwrap();
                // If a regression takes a blocking lock, release it so the
                // test fails instead of waiting for its own completion.
                let _ = wait.recv_timeout(std::time::Duration::from_secs(15));
            };
            match busy {
                Busy::Catalog => {
                    let _guard = owner.harness_catalog.write().unwrap();
                    pause();
                }
                Busy::Sessions => {
                    let _guard = owner.sessions.lock().unwrap();
                    pause();
                }
            }
        });
        ready.await.unwrap();
        let denied = launch.current(state).await.is_none();
        release.send(()).unwrap();
        thread.join().unwrap();
        assert!(denied);
        assert!(
            launch.current(state).await.is_some(),
            "contention retired the launch"
        );
    }

    #[tokio::test]
    async fn bound_research_rechecks_the_reviewed_definition_without_rebinding() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let (mut admitted, proof) = prepared(&state).await;
        let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        assert!(launch.current(&state).await.is_some());
        assert_temporarily_busy(&state, &mut launch, Busy::Catalog).await;
        change_codex(&state);
        assert!(launch.current(&state).await.is_none());
        *state.harness_catalog.write().unwrap() = test_catalog(&test_program(dir.path()));
        assert!(
            launch.current(&state).await.is_none(),
            "restored a lost binding"
        );
    }

    #[tokio::test]
    async fn restoring_the_pinned_model_cannot_revive_a_lost_generation() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let (mut admitted, proof) = prepared(&state).await;
        let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        let set_model = |id: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let info = &mut sessions.get_mut(&admitted.info.id).unwrap().info;
            info.model_id = Some(id.into());
            info.model = info.model_id.clone();
        };
        set_model("different-model");
        assert!(launch.current(&state).await.is_none());
        set_model("fixture-model");
        assert!(
            launch.current(&state).await.is_none(),
            "revived a stale generation"
        );
    }

    #[tokio::test]
    async fn research_startup_uses_the_linked_child_under_the_parent_lease() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical_git_path(tmp.path()).unwrap();
        let parent = root.join("parent");
        let child = root.join("approved child å");
        linked_child(&parent, &child);
        let state = adopted(&parent);
        let lease = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .lease
            .clone()
            .unwrap();
        let id = uuid::Uuid::new_v4();
        let cwd = child.to_str().unwrap();
        let reservation = reserve(&state, id, Some(cwd));
        // Exercise Codex command preparation only. No discovery or spawn.
        let request = approved_request();
        let mut admitted = admit_research(state.clone(), request, git::detect, reservation.issue())
            .await
            .unwrap();
        assert_eq!(admitted.info.harness_id.as_deref(), Some("codex"));
        assert_eq!(admitted.startup.harness_id.as_deref(), Some("codex"));
        assert_eq!(admitted.startup.command.args, ["--model", "fixture-model"]);
        assert_eq!(admitted.startup.command.program, test_program(&parent));
        assert_eq!(
            admitted.startup.runtime_initial_prompt,
            approved_request().initial_prompt
        );
        assert_eq!(admitted.info.model_id.as_deref(), Some("fixture-model"));
        assert_eq!(admitted.info.cwd, cwd);
        assert_eq!(admitted.startup.command.cwd, cwd);
        assert_eq!(admitted.info.branch.as_deref(), Some("research-child"));
        assert_eq!(admitted.info.is_worktree, Some(true));
        assert!(admitted.startup.startup_managed_rollback.is_none());
        {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            assert_eq!(ws.path, parent);
            assert!(Arc::ptr_eq(ws.lease.as_ref().unwrap(), &lease));
            let saved = ws.metadata.read_session(&id.to_string()).unwrap();
            assert_eq!(saved.workspace, parent.to_str().unwrap());
            assert_eq!(saved.harness, "codex");
            assert_eq!(saved.model, "fixture-model");
            assert_eq!(saved.cwd, cwd);
            assert_eq!(saved.branch, admitted.info.branch);
            let sessions = state.sessions.lock().unwrap();
            let live = &sessions[&id.to_string()];
            assert_eq!(live.info.cwd, cwd);
            assert!(live.runtime.matches_workspace_lease(&lease));
        }
        let proof = reservation.attach(&admitted.info.created_at);
        let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        assert!(launch.current(&state).await.is_some());
        assert_temporarily_busy(&state, &mut launch, Busy::Sessions).await;
        replace_child(&child);
        assert!(launch.current(&state).await.is_none());
        std::fs::rename(&child, root.join("replacement")).unwrap();
        std::fs::rename(root.join("original"), &child).unwrap();
        assert!(
            launch.current(&state).await.is_none(),
            "restored a lost launch"
        );
        assert!(state.sessions.lock().unwrap().contains_key(&id.to_string()));
    }

    #[tokio::test]
    async fn research_admission_refuses_the_parent_and_foreign_or_unlinked_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical_git_path(tmp.path()).unwrap();
        let parent = root.join("parent");
        let approved = root.join("approved");
        linked_child(&parent, &approved);
        let foreign = root.join("foreign");
        linked_child(&root.join("other-parent"), &foreign);
        let nested = approved.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let state = adopted(&parent);
        for path in [&parent, &foreign, &nested] {
            let id = uuid::Uuid::new_v4();
            let reservation = reserve(&state, id, path.to_str());
            assert!(
                matches!(
                    admit(&state, &reservation).await,
                    Err(SessionError::Conflict)
                ),
                "{path:?}"
            );
            assert!(state.sessions.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn directory_replacement_before_or_during_scan_refuses_admission() {
        for before in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let root = canonical_git_path(tmp.path()).unwrap();
            let parent = root.join("parent");
            let child = root.join("child");
            linked_child(&parent, &child);
            let state = adopted(&parent);
            let id = uuid::Uuid::new_v4();
            let reservation = reserve(&state, id, child.to_str());
            if before {
                replace_child(&child);
            }
            let target = child.clone();
            let result = admit_research(
                state.clone(),
                approved_request(),
                move |path| {
                    assert!(!before, "replaced directory reached Git inspection");
                    let context = git::detect(path);
                    replace_child(&target);
                    context
                },
                reservation.issue(),
            )
            .await;
            assert!(
                matches!(result, Err(SessionError::Conflict)),
                "before = {before}"
            );
            assert!(state.sessions.lock().unwrap().is_empty());
            let workspace = state.workspace.lock().unwrap();
            assert!(!workspace
                .as_ref()
                .unwrap()
                .metadata
                .session_file_exists(&id.to_string())
                .unwrap());
            assert!(child.join(".git").is_file());
            assert!(root.join("original/.git").is_file());
        }
    }

    #[tokio::test]
    async fn research_rejects_a_substitution_restored_before_the_scan_returns() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical_git_path(tmp.path()).unwrap();
        let parent = root.join("parent");
        let child = root.join("child");
        linked_child(&parent, &child);
        let state = adopted(&parent);
        let id = uuid::Uuid::new_v4();
        let reservation = reserve(&state, id, child.to_str());
        let result = admit_research(
            state.clone(),
            approved_request(),
            |path| {
                replace_child(path);
                std::fs::write(path.join("untracked"), "replacement").unwrap();
                let scan = git::detect(path);
                assert!(scan.dirty && scan.is_worktree);
                assert_eq!(scan.branch.as_deref(), Some("research-child"));
                std::fs::rename(path, path.with_file_name("replacement")).unwrap();
                std::fs::rename(path.with_file_name("original"), path).unwrap();
                scan
            },
            reservation.issue(),
        )
        .await;
        assert!(matches!(result, Err(SessionError::Conflict)));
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
        assert!(child.join(".git").is_file());
        assert!(!child.join("untracked").exists());
    }

    #[tokio::test]
    async fn research_refuses_a_missing_or_mismatched_git_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let state = adopted(tmp.path());
        for change in 0..4 {
            let reservation = reserve(&state, uuid::Uuid::new_v4(), None);
            let result = admit_research(
                state.clone(),
                approved_request(),
                move |path| {
                    let mut context = git::detect(path);
                    match change {
                        0 => context.is_worktree = false,
                        1 => context.repo_root = None,
                        2 => context.branch = Some("unexpected".into()),
                        _ => context.unavailable_reason = Some("unavailable".into()),
                    }
                    context
                },
                reservation.issue(),
            )
            .await;
            assert!(
                matches!(result, Err(SessionError::Conflict)),
                "change = {change}"
            );
            assert!(state.sessions.lock().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn a_workspace_switch_cannot_redirect_the_research_scan() {
        let parent = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = adopted(parent.path());
        let replacement = adopted(other.path());
        let owner = state.clone();
        let id = uuid::Uuid::new_v4();
        let reservation = reserve(&state, id, None);
        let scans = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = scans.clone();
        let result = admit_research(
            state.clone(),
            approved_request(),
            move |path| {
                if observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                    std::mem::swap(
                        &mut *owner.workspace.lock().unwrap(),
                        &mut *replacement.workspace.lock().unwrap(),
                    );
                }
                git::detect(path)
            },
            reservation.issue(),
        )
        .await;
        assert!(matches!(result, Err(SessionError::Conflict)));
        assert_eq!(scans.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn replacing_the_allocated_directory_after_admission_consumes_the_attempt() {
        let tmp = tempfile::tempdir().unwrap();
        let root = canonical_git_path(tmp.path()).unwrap();
        let parent = root.join("parent");
        let child = root.join("child");
        linked_child(&parent, &child);
        let state = adopted(&parent);
        let reservation = reserve(&state, uuid::Uuid::new_v4(), child.to_str());
        let mut admitted = admit(&state, &reservation).await.unwrap();
        let proof = reservation.attach(&admitted.info.created_at);
        assert_eq!(
            admitted.original.as_ref().unwrap().is_current(&state),
            Some(true)
        );
        replace_child(&child);
        assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
        assert!(admitted.original.is_none());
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
        let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        assert!(launch.current(&state).await.is_some());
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
            approved_request(),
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
            approved_request(),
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
        assert!(admitted.bind_with_peer(Some(wrong)).await.is_none());
        assert!(admitted.bind_with_peer(Some(correct)).await.is_none());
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
        assert_eq!(first.original.unwrap().is_current(&state), Some(true));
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
        let program = {
            let mut workspace = fixture.state.workspace.lock().unwrap();
            let ws = workspace.as_mut().unwrap();
            ws.adopted_identity = Some(Arc::new(WorkspaceIdentity::resolve(&ws.path).unwrap()));
            install_program(&ws.path)
        };
        *fixture.state.harness_catalog.write().unwrap() = test_catalog(&program);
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
        assert_eq!(saved["workspace"], fixture.record().await.workspace);
        assert_eq!(saved["cwd"], first.startup.command.cwd);
        assert_ne!(saved["workspace"], saved["cwd"]);
        assert_eq!(saved["branch"], "research-child");
        assert_eq!(saved["harnessId"], "codex");
        assert_eq!(saved["modelId"], "fixture-model");
        // A concurrent winner can still own the SQL lane when the losing
        // scan reaches registration. It must not invite a storage retry.
        let busy = fixture.store.session_lane(&id).unwrap().lock_owned().await;
        let competing = admit(state, &reservation).await;
        drop(busy);
        assert!(matches!(competing, Err(SessionError::Conflict)));
        assert_eq!(first.original.unwrap().is_current(state), Some(true));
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
        assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
    }

    #[tokio::test]
    async fn changing_the_launch_directory_invalidates_the_original_session() {
        let dir = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let (mut admitted, proof) = prepared(&state).await;
        let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
        assert!(launch.current(&state).await.is_some());
        state
            .sessions
            .lock()
            .unwrap()
            .get_mut(&admitted.info.id)
            .unwrap()
            .info
            .cwd
            .push_str("/.");
        assert!(launch.current(&state).await.is_none());
    }

    #[tokio::test]
    async fn preparation_for_another_directory_cannot_bind_the_admitted_launch() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = adopted(dir.path());
        let elsewhere = other.path().to_str().unwrap();
        let child = uuid::Uuid::new_v4();
        let reservation = reserve(&state, child, None);
        let mut admitted = admit(&state, &reservation).await.unwrap();
        assert_eq!(
            admitted.original.as_ref().unwrap().is_current(&state),
            Some(true)
        );
        assert_eq!(admitted.info.cwd, admitted.startup.command.cwd);
        assert_ne!(admitted.info.cwd, elsewhere);
        let proof = reserve(&state, child, Some(elsewhere)).attach(&admitted.info.created_at);
        let corrected = reservation.attach(&admitted.info.created_at);
        // Moving the reported task worktree cannot repair a wrong launch.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut(&admitted.info.id).unwrap();
            handle.info.worktree_binding = Some(crate::session_location::WorktreeBinding {
                root: elsewhere.into(),
                common_dir: other.path().join(".git").to_str().unwrap().into(),
            });
        }
        assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
        assert!(admitted.bind_with_peer(Some(corrected)).await.is_none());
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
            |a| a.startup.run_generation += 1,
            |a| a.startup.command.program.push('x'),
            |a| a.startup.command.args.reverse(),
            |a| a.startup.command.args.push("--extra".into()),
            |a| a.startup.harness_id = None,
            |a| a.startup.runtime_initial_prompt = Some("different task".into()),
            |a| a.initial_prompt = None,
            |a| a.info.harness_id = None,
            |a| a.info.model_id = Some("different-model".into()),
            |a| a.info.harness = None,
            |a| a.info.model = None,
        ];
        for change in changes {
            let (mut admitted, proof) = prepared(&state).await;
            change(&mut admitted);
            assert!(admitted.bind_with_peer(Some(proof)).await.is_none());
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
                &admitted.startup.command.program,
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
            let mut launch = admitted.bind_with_peer(Some(proof)).await.unwrap();
            assert!(admitted.original.is_none());
            let (_, generation) = launch.current(&state).await.unwrap();
            assert_eq!(generation.len(), 64);
            assert!(generation
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
            assert_ne!(previous.as_deref(), Some(generation));
            previous = Some(generation.to_owned());
            state
                .sessions
                .lock()
                .unwrap()
                .get_mut(&admitted.info.id)
                .unwrap()
                .resume_in_progress = true;
            assert!(launch.current(&state).await.is_none());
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
            assert!(admitted.bind_with_peer(proof).await.is_none());
        }
    }
}
