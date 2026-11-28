//! Owned Codex Settings actions. Admission is the existing validated cutoff;
//! no application guard escapes it into the filesystem operation.
use super::*;
use crate::harness::definition::IntegrationBinding;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Inspect,
    Mutate(IntegrationMutation),
    Cleanup,
}
impl Action {
    pub(super) fn mutates(self) -> bool {
        !matches!(self, Self::Inspect)
    }
}
pub(super) fn apply(
    harness: &ResolvedHarness,
    ctx: &IntegrationContext<'_>,
    action: Action,
) -> Result<IntegrationStatus, IntegrationError> {
    match action {
        Action::Inspect => harness.integration_status(ctx),
        Action::Mutate(mutation) => apply_mutation(harness, ctx, mutation),
        Action::Cleanup => {
            let status = harness.integration_status(ctx)?;
            if ctx.enabled || status.registration == IntegrationRegistration::Absent {
                Ok(status)
            } else if status.registration == IntegrationRegistration::Error
                || status.ownership == IntegrationOwnership::Ambiguous
            {
                Ok(cleanup_needed_status(status))
            } else {
                harness.integration_uninstall(ctx)
            }
        }
    }
}

pub(super) enum Execution {
    Completed(Result<IntegrationStatus, IntegrationError>),
    Codex(OwnedAction),
}
impl Execution {
    pub(super) async fn finish(
        self,
    ) -> Result<Result<IntegrationStatus, IntegrationError>, IntegrationApplicationError> {
        match self {
            Self::Completed(result) => Ok(result),
            Self::Codex(action) => tokio::task::spawn_blocking(move || action.run())
                .await
                .map_err(|_| {
                    IntegrationApplicationError::Infrastructure(
                        "integration action did not return a definitive result".into(),
                    )
                }),
        }
    }
}
/// Detect replacement even when a workspace is reopened at the same path.
pub(super) struct Origin {
    path: PathBuf,
    root: PathBuf,
    lease: Option<Arc<crate::workspace_runtime::WorkspaceLease>>,
    observations: Arc<crate::metadata::hook_observation::Store>,
}
impl Origin {
    pub(super) fn capture(ws: &WorkspaceState) -> Self {
        Self {
            path: ws.path.clone(),
            root: ws.metadata.root_path(),
            lease: ws.lease.clone(),
            observations: ws.metadata.hook_observation_owner(),
        }
    }
    pub(super) fn matches(&self, ws: &WorkspaceState) -> bool {
        self.path == ws.path
            && self.root == ws.metadata.root_path()
            && Arc::ptr_eq(&self.observations, &ws.metadata.hook_observation_owner())
            && match (&self.lease, &ws.lease) {
                (Some(before), Some(now)) => Arc::ptr_eq(before, now),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(super) fn is_codex(harness: &ResolvedHarness) -> bool {
    matches!(
        harness.definition.integration,
        Some(IntegrationBinding::Codex)
    )
}
pub(super) struct OwnedAction {
    harness: ResolvedHarness,
    workspace: PathBuf,
    metadata: crate::metadata::IntegrationMetadata,
    orkworks_root: PathBuf,
    enabled: bool,
    detected: Option<crate::harness::integration::DetectedTool>,
    assets: ReporterAssetResolver,
    action: Action,
    _lease: Arc<crate::workspace_runtime::WorkspaceLease>,
    _claim: crate::metadata::hook_observation::IntegrationClaim,
    // Rust drops struct fields in declaration order (top-to-bottom), so
    // `token` MUST stay the last field to ensure `_lease` and `_claim` drop
    // before `token` if `OwnedAction` is ever dropped without running.
    token: crate::taskmaster::configuration_capture_owner::MutationToken,
}
impl OwnedAction {
    pub(super) fn capture(
        harness: &ResolvedHarness,
        workspace: &WorkspaceState,
        ctx: &IntegrationContext<'_>,
        action: Action,
        token: &mut Option<crate::taskmaster::configuration_capture_owner::MutationToken>,
    ) -> Result<Self, IntegrationError> {
        let lease = workspace
            .lease
            .clone()
            .ok_or(IntegrationError::RevisionChanged)?;
        let metadata = ctx
            .workspace_metadata
            .clone()
            .ok_or(IntegrationError::NoWorkspace)?;
        let claim = metadata
            .claim_codex_integration()
            .ok_or(IntegrationError::RevisionChanged)?;
        // Take ownership of `token` ONLY after all fallible/lock-acquiring steps
        // above succeed, so any early error or panic leaves `token` in the outer
        // Level-0 frame to drop after `_projection` and `workspace_guard`.
        let token = token
            .take()
            .expect("mutating Codex integration holds capture token");
        Ok(Self {
            harness: harness.clone(),
            workspace: ctx.workspace.to_owned(),
            metadata,
            orkworks_root: ctx.orkworks_root.to_owned(),
            enabled: ctx.enabled,
            detected: ctx.detected_tool.cloned(),
            assets: ctx.reporter_assets.clone(),
            action,
            _lease: lease,
            _claim: claim,
            token,
        })
    }
    fn run(self) -> Result<IntegrationStatus, IntegrationError> {
        let Self {
            harness,
            workspace,
            metadata,
            orkworks_root,
            enabled,
            detected,
            assets,
            action,
            _lease,
            _claim,
            token,
        } = self;
        // Release `_claim` and `_lease` at the end of this inner scope (and on
        // unwind if `apply` panics) before resolving or dropping `token`.
        let result = {
            let _lease = _lease;
            let _claim = _claim;
            let ctx = IntegrationContext {
                workspace: &workspace,
                workspace_metadata: Some(metadata),
                orkworks_root: &orkworks_root,
                enabled,
                detected_tool: detected.as_ref(),
                reporter_assets: &assets,
            };
            apply(&harness, &ctx, action)
        };
        match &result {
            Ok(_) => token.commit_clean(),
            Err(_) => token.mark_uncertain(
                crate::taskmaster::configuration_capture_owner::UncertaintyReason::IntegrationPartialFailure,
            ),
        }
        result
    }
}

#[cfg(test)]
mod drop_order_tests {
    use super::*;
    use crate::taskmaster::configuration_capture_owner::{
        CaptureUnavailable, MutationKind, UncertaintyReason,
    };

    #[test]
    fn owned_action_drops_claim_and_lease_before_capture_token_and_latches_uncertain() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let (root, metadata_owner) = {
            let mut ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_mut().unwrap();
            let root = ws.metadata.root_path();
            ws.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&root).unwrap(),
            ));
            (root, ws.metadata.integration_metadata())
        };
        let harness = state
            .harness_catalog
            .read()
            .unwrap()
            .get("codex")
            .unwrap()
            .clone();
        let mut token = Some(
            state
                .capture_owner
                .begin_mutation(MutationKind::IntegrationMutation),
        );
        let assets = reporter_assets().unwrap();
        let orkworks_root = dir.path().join(".orkworks-root");
        let owned = {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let ctx = IntegrationContext {
                workspace: &ws.path,
                workspace_metadata: Some(ws.metadata.integration_metadata()),
                orkworks_root: &orkworks_root,
                enabled: true,
                detected_tool: None,
                reporter_assets: &assets,
            };
            OwnedAction::capture(
                &harness,
                ws,
                &ctx,
                Action::Mutate(IntegrationMutation::Install),
                &mut token,
            )
            .expect("capture owned action")
        };
        assert!(token.is_none());
        // While OwnedAction is alive, capture owner sees WriterInFlight and Codex claim is busy.
        assert_eq!(state.capture_owner.in_flight_writers(), 1);
        assert_eq!(
            state.capture_owner.snapshot_if_available(),
            Err(CaptureUnavailable::WriterInFlight)
        );
        assert!(metadata_owner.claim_codex_integration().is_none());

        // Drop without running: struct fields drop top-to-bottom (`_lease`, `_claim`, then `token`),
        // releasing the integration claim and latching DroppedBeforeCompletion.
        drop(owned);
        assert_eq!(state.capture_owner.in_flight_writers(), 0);
        assert_eq!(
            state.capture_owner.uncertainty_reason(),
            Some(UncertaintyReason::DroppedBeforeCompletion)
        );
        assert!(metadata_owner.claim_codex_integration().is_some());
        let _ = root;
    }
}
