//! Stage 3 Codex typed-join capture producer, race, fault, flock-hygiene,
//! and native macOS arm64 end-to-end qualification tests (#2327).

#[cfg(unix)]
use std::collections::HashMap;
use std::collections::HashSet;
#[cfg(unix)]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::atomic::AtomicU16;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(unix)]
use std::sync::RwLock as StdRwLock;
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use super::*;
#[cfg(unix)]
use crate::harness::definition::{BuiltinDocument, EMBEDDED_BUILTINS};
#[cfg(unix)]
use crate::harness::store::HarnessStore;
#[cfg(unix)]
use crate::metadata::{
    CodexHookObservation, MetadataStore, StrictMetadataReadError, WorkspaceMemory,
};
#[cfg(unix)]
use crate::runtime::codex_launch::{render_isolated_arguments, IsolationAdvertisement};
#[cfg(unix)]
use crate::session_application::SessionApplication;
use crate::taskmaster::codex_capture_leaves::LeafPlatform;
#[cfg(unix)]
use crate::taskmaster::codex_capture_leaves::{
    compute_leaf_commitments, encode_canonical_base64, CatalogLeafV1, IntegrationLeafV1,
    LeafActiveSelection, LeafAdapter, LeafCommand, LeafInventoryItem, LeafPresence,
    LeafResourceRecord, LeafResourceRole, LeafResourceState, LeafRuntimePolicy,
    ADAPTER_POLICY_VERSION_V1, CATALOG_KIND, CATALOG_SCHEMA_VERSION, EMBEDDED_BUILTINS_MAX_BYTES,
    INTEGRATION_KIND, INTEGRATION_SCHEMA_VERSION, RESOLVER_POLICY_STOCK_V1,
    RESOURCE_DECODED_MAX_BYTES, USER_DOCUMENT_STATE_ABSENT,
};
#[cfg(unix)]
use crate::taskmaster::configuration_capture_owner::{
    CaptureUnavailable, ConfigurationCaptureOwner, MutationKind, StartupEnvironmentIdentity,
    UncertaintyReason, MAX_PUBLISHED_CAPTURES,
};
#[cfg(unix)]
use crate::workspace_runtime::WorkspaceLease;
#[cfg(unix)]
use crate::{AppState, PeonState, RetentionConfig, WorkspaceState};

#[cfg(unix)]
const SECRET_USER_HOOK_TOKEN: &str = "SECRET-USER-HOOK-NEVER-LEAK-STAGE3";
#[cfg(unix)]
const VALID_OBSERVED_AT: &str = "2026-11-29T10:00:00.123456Z";
#[cfg(unix)]
const TEST_BUILD_IDENTITY: [u8; 32] = [0x3Cu8; 32];

fn canonical_posix_fragment_bytes() -> Vec<u8> {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../harness/integrations/codex_fragment_vectors.json"
    ))
    .expect("parse codex_fragment_vectors.json");
    vectors["posix"]["canonical"]
        .as_str()
        .expect("posix canonical fragment")
        .as_bytes()
        .to_vec()
}

#[cfg(unix)]
fn carrier_with_secret_user_hooks() -> String {
    let mut doc: serde_json::Value = serde_json::from_slice(&canonical_posix_fragment_bytes())
        .expect("parse canonical fragment");
    doc["hooks"]["Stop"]
        .as_array_mut()
        .expect("Stop hooks array")
        .insert(
            0,
            serde_json::json!({
                "hooks": [{
                    "type": "command",
                    "command": format!("echo {SECRET_USER_HOOK_TOKEN}")
                }]
            }),
        );
    doc["userOnlySetting"] = serde_json::json!(SECRET_USER_HOOK_TOKEN);
    serde_json::to_string_pretty(&doc).expect("serialize carrier")
}

fn sample_observed_five() -> ObservedFiveResources {
    ObservedFiveResources {
        codex_hook_fragment: canonical_posix_fragment_bytes(),
        installed_metadata_helper: include_bytes!("../../scripts/session-metadata.py").to_vec(),
        installed_reporter: include_bytes!("../../scripts/report-harness-event.sh").to_vec(),
        source_metadata_helper: include_bytes!("../../scripts/session-metadata.py").to_vec(),
        source_reporter: include_bytes!("../../scripts/report-harness-event.sh").to_vec(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MockHandle(u64);

struct MockObserverState {
    next_id: u64,
    live_handles: HashSet<u64>,
    bind_error: Option<CaptureError>,
    bind_ttl_override: Option<Duration>,
    revalidate_outcome: ObserverRevalidateOutcome,
    on_revalidate_entered: Option<Arc<Barrier>>,
    on_revalidate_continue: Option<Arc<Barrier>>,
    on_revalidate_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

struct MockObserver {
    bind_calls: AtomicUsize,
    revalidate_calls: AtomicUsize,
    release_calls: AtomicUsize,
    state: Mutex<MockObserverState>,
}

impl MockObserver {
    fn new() -> Self {
        Self {
            bind_calls: AtomicUsize::new(0),
            revalidate_calls: AtomicUsize::new(0),
            release_calls: AtomicUsize::new(0),
            state: Mutex::new(MockObserverState {
                next_id: 1,
                live_handles: HashSet::new(),
                bind_error: None,
                bind_ttl_override: None,
                revalidate_outcome: ObserverRevalidateOutcome::Fresh,
                on_revalidate_entered: None,
                on_revalidate_continue: None,
                on_revalidate_hook: None,
            }),
        }
    }

    #[cfg(unix)]
    fn live_handle_count(&self) -> usize {
        self.state.lock().unwrap().live_handles.len()
    }

    #[cfg(unix)]
    fn set_bind_error(&self, err: Option<CaptureError>) {
        self.state.lock().unwrap().bind_error = err;
    }

    #[cfg(unix)]
    fn set_revalidate_outcome(&self, outcome: ObserverRevalidateOutcome) {
        self.state.lock().unwrap().revalidate_outcome = outcome;
    }

    #[cfg(unix)]
    fn set_revalidate_barriers(&self, entered: Option<Arc<Barrier>>, cont: Option<Arc<Barrier>>) {
        let mut s = self.state.lock().unwrap();
        s.on_revalidate_entered = entered;
        s.on_revalidate_continue = cont;
    }

    #[cfg(unix)]
    fn set_revalidate_hook(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.state.lock().unwrap().on_revalidate_hook = hook;
    }
}

impl CaptureObserver for MockObserver {
    type Handle = MockHandle;

    fn bind_and_observe_five(
        &self,
        _workspace: &Path,
        _home: &Path,
        _packaged: &Path,
        ttl: Duration,
        _op_deadline: Duration,
    ) -> Result<(Self::Handle, Instant, ObservedFiveResources), CaptureError> {
        self.bind_calls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        if let Some(err) = s.bind_error {
            return Err(err);
        }
        let id = s.next_id;
        s.next_id += 1;
        s.live_handles.insert(id);
        let effective_ttl = s.bind_ttl_override.unwrap_or(ttl);
        Ok((
            MockHandle(id),
            Instant::now() + effective_ttl,
            sample_observed_five(),
        ))
    }

    fn revalidate(
        &self,
        handle: &Self::Handle,
        _op_deadline: Duration,
    ) -> ObserverRevalidateOutcome {
        self.revalidate_calls.fetch_add(1, Ordering::SeqCst);
        let (entered, cont, hook) = {
            let s = self.state.lock().unwrap();
            assert!(
                s.live_handles.contains(&handle.0),
                "revalidate called on unknown/released handle {}",
                handle.0
            );
            (
                s.on_revalidate_entered.clone(),
                s.on_revalidate_continue.clone(),
                s.on_revalidate_hook.clone(),
            )
        };
        if let Some(b) = entered {
            b.wait();
        }
        if let Some(h) = hook {
            h();
        }
        if let Some(b) = cont {
            b.wait();
        }
        let mut s = self.state.lock().unwrap();
        let outcome = s.revalidate_outcome;
        if matches!(outcome, ObserverRevalidateOutcome::DrainedOrQuarantined(_)) {
            s.live_handles.remove(&handle.0);
        }
        outcome
    }

    fn release(&self, handle: Self::Handle, _op_deadline: Duration) {
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        assert!(
            s.live_handles.remove(&handle.0),
            "double-release or unknown handle {}",
            handle.0
        );
    }
}

#[cfg(unix)]
struct Stage3Fixture {
    _temp: tempfile::TempDir,
    workspace: PathBuf,
    home: PathBuf,
    packaged: PackagedAssetRoot,
    metadata_root: PathBuf,
    executable_path: String,
    probe_marker: PathBuf,
    state: Arc<AppState>,
    live_env: LiveCaptureEnvironment,
    native_owner: EvidenceOwnerToken,
    executable_owner: EvidenceOwnerToken,
    context_owner: EvidenceOwnerToken,
}

#[cfg(unix)]
impl Stage3Fixture {
    fn new(build_identity: [u8; 32]) -> Self {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("create tempdir");
        let canonical_base = std::fs::canonicalize(temp.path()).expect("canonicalize tempdir");
        let workspace = canonical_base.join("workspace");
        let home = canonical_base.join("home");
        let packaged_dir = canonical_base.join("packaged-scripts");
        let metadata_root = canonical_base.join("metadata-ws-a");
        let bin_dir = canonical_base.join("bin");

        std::fs::create_dir_all(workspace.join(".codex")).unwrap();
        std::fs::create_dir_all(home.join(".orkworks/hook-scripts")).unwrap();
        std::fs::create_dir_all(&packaged_dir).unwrap();
        std::fs::create_dir_all(&metadata_root).unwrap();
        std::fs::create_dir_all(&bin_dir).unwrap();

        std::fs::write(
            workspace.join(".codex/hooks.json"),
            carrier_with_secret_user_hooks(),
        )
        .unwrap();
        std::fs::write(
            home.join(".orkworks/hook-scripts/session-metadata.py"),
            include_bytes!("../../scripts/session-metadata.py"),
        )
        .unwrap();
        std::fs::write(
            home.join(".orkworks/hook-scripts/report-harness-event.sh"),
            include_bytes!("../../scripts/report-harness-event.sh"),
        )
        .unwrap();
        std::fs::write(
            packaged_dir.join("session-metadata.py"),
            include_bytes!("../../scripts/session-metadata.py"),
        )
        .unwrap();
        std::fs::write(
            packaged_dir.join("report-harness-event.sh"),
            include_bytes!("../../scripts/report-harness-event.sh"),
        )
        .unwrap();

        // Zero-probe sentinel executable: creates marker if EVER executed.
        let probe_marker = canonical_base.join("PROBED_MARKER");
        let exe_path = bin_dir.join("codex");
        let script = format!(
            "#!/bin/sh\necho PROBED > \"{}\"\nexit 0\n",
            probe_marker.display()
        );
        std::fs::write(&exe_path, script).unwrap();
        std::fs::set_permissions(&exe_path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let executable_path = exe_path.to_str().unwrap().to_string();

        let packaged =
            PackagedAssetRoot::from_canonical(packaged_dir.clone(), LeafPlatform::MacosArm64)
                .expect("packaged asset root");

        let startup_env = StartupEnvironmentIdentity {
            home_dir: Some(home.clone()),
            scripts_source_dir: Some(packaged_dir.clone()),
            build_identity,
        };
        let live_env = LiveCaptureEnvironment {
            startup_env: startup_env.clone(),
            env_home: Some(home.clone()),
            codex_home_override: None,
        };

        let builtins = Arc::new(BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap());
        let harness_store = Arc::new(HarnessStore::new(
            home.join(".orkworks/harnesses.json"),
            builtins,
        ));
        let (loaded, startup_error) = harness_store.load_for_startup();
        assert!(startup_error.is_none());
        let harness_catalog = Arc::new(StdRwLock::new(loaded.registry));

        let capture_owner = ConfigurationCaptureOwner::new_startup(startup_env, false);
        let adopt_tok = capture_owner.begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        adopt_tok.commit_workspace_adopted();

        let lease = Arc::new(WorkspaceLease::acquire(&metadata_root).expect("acquire lease"));
        let metadata = MetadataStore::new(&metadata_root);
        // Deliberately unsorted ["codex", "claude-code"] to prove UTF-8 byte sorting.
        metadata.write_workspace_memory(&WorkspaceMemory {
            last_active_session_id: None,
            last_active_at: None,
            active_harness_ids: vec!["codex".into(), "claude-code".into()],
            active_harness_revision: 7,
        });
        metadata
            .hook_observation_owner()
            .write(&CodexHookObservation {
                fingerprint: expected_standard_posix_codex_fingerprint(),
                observed_at: VALID_OBSERVED_AT.into(),
            })
            .expect("write codex hook observation");

        let state = Arc::new(AppState {
            sessions: Mutex::new(HashMap::new()),
            projection_lock: Mutex::new(()),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(Some(WorkspaceState {
                evaluation_revocation: None,
                path: workspace.clone(),
                metadata,
                workflow_observations:
                    crate::workflow_observations::WorkflowObservationStore::open(
                        metadata_root.clone(),
                    )
                    .unwrap(),
                recommendation_store: crate::taskmaster::store::RecommendationStore::open(
                    metadata_root.clone(),
                )
                .unwrap(),
                lease: Some(lease),
            })),
            peon: PeonState {
                last_output: StdRwLock::new(HashMap::new()),
                last_inference: StdRwLock::new(HashMap::new()),
                in_flight: StdRwLock::new(HashSet::new()),
                label_hint: StdRwLock::new(HashMap::new()),
                label_pending: StdRwLock::new(HashSet::new()),
                label_epochs: StdRwLock::new(HashMap::new()),
                input_buf: StdRwLock::new(HashMap::new()),
                reported_cwd: StdRwLock::new(HashMap::new()),
                diagnostics: StdRwLock::new(HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: harness_catalog.clone(),
            harness_store,
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            capture_owner,
            retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
            bound_port: AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new_with_catalog(harness_catalog),
        });

        Self {
            _temp: temp,
            workspace,
            home,
            packaged,
            metadata_root,
            executable_path,
            probe_marker,
            state,
            live_env,
            native_owner: EvidenceOwnerToken::new(),
            executable_owner: EvidenceOwnerToken::new(),
            context_owner: EvidenceOwnerToken::new(),
        }
    }

    fn workspace_utf8(&self) -> String {
        self.workspace.to_str().unwrap().to_string()
    }

    fn stock_commands(&self, model_id: &str) -> (LeafCommand, LeafCommand) {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let stock = resolve_document(&builtins, &HarnessUserDocument::default()).unwrap();
        let codex = stock.get("codex").unwrap();
        let template = codex.build_launch(&self.workspace_utf8(), Some(model_id));
        let base = LeafCommand {
            program: self.executable_path.clone(),
            argv: template.args.clone(),
            cwd: self.workspace_utf8(),
        };
        let final_cmd = LeafCommand {
            program: self.executable_path.clone(),
            argv: render_isolated_arguments(&template.args, IsolationAdvertisement::Advertised),
            cwd: self.workspace_utf8(),
        };
        (base, final_cmd)
    }

    fn native_evidence(&self, model_id: &str) -> PrequalifiedNativeIsolationEvidence {
        let owner = &self.state.capture_owner;
        let env = &self.live_env.startup_env;
        let mut snap = owner.snapshot_if_available().unwrap();
        let pair = NativeCustodyPair {
            evidence: self.native_owner.clone(),
            executable: self.executable_owner.clone(),
        };
        // Stage 3 policy fixtures supply synthetic token registration. The
        // native qualification fixture must replace this with real custody.
        if owner.verify_native_registration(&snap, env, &pair).is_err() {
            let reservation = owner.reserve_native_attempt(&snap, env).unwrap();
            if let Some(withdrawn) = reservation.withdrawn {
                assert!(owner.confirm_native_replacement(&reservation.attempt, &withdrawn));
            }
            owner
                .register_native_attempt(&reservation.attempt, env, &pair)
                .unwrap();
            snap = reservation.attempt.snapshot;
        }
        let (base, final_cmd) = self.stock_commands(model_id);
        PrequalifiedNativeIsolationEvidence {
            evidence_owner: self.native_owner.clone(),
            executable_custody: self.executable_owner.clone(),
            capture_owner_id: snap.owner_id,
            capture_epoch: snap.epoch,
            workspace_generation: snap.workspace_generation,
            build_identity: self.live_env.startup_env.build_identity,
            platform: LeafPlatform::MacosArm64,
            tool_id: "codex".into(),
            model_id: model_id.into(),
            verified_tool_version: (0, 114, 0),
            capability_evidence_id: "cap-ev-001".into(),
            capability_evidence_revision: 1,
            canonical_executable: self.executable_path.clone(),
            canonical_workspace_root: self.workspace_utf8(),
            isolation_advertisement: IsolationAdvertisement::Advertised,
            verified_base_command: base,
            verified_final_command: final_cmd,
        }
    }

    fn context_evidence(&self) -> PrequalifiedSessionStartContextEvidence {
        let snap = self.state.capture_owner.snapshot_if_available().unwrap();
        PrequalifiedSessionStartContextEvidence {
            evidence_owner: self.context_owner.clone(),
            capture_owner_id: snap.owner_id,
            capture_epoch: snap.epoch,
            workspace_generation: snap.workspace_generation,
            build_identity: self.live_env.startup_env.build_identity,
            policy: SessionStartContextPolicy::QualifiedExactOneTurnV1,
        }
    }

    fn assert_never_probed(&self) {
        assert!(
            !self.probe_marker.exists(),
            "capture or status MUST NEVER execute the Codex binary"
        );
    }
}

#[cfg(unix)]
fn mkfifo(path: &Path) {
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    // SAFETY: valid NUL-terminated path and standard POSIX mode bits.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

#[test]
fn non_macos_profiles_and_non_codex_tools_are_rejected_pre_io() {
    let temp = tempfile::tempdir().unwrap();
    let state = crate::test_support::test_app_state_with_workspace(temp.path());
    let observer = MockObserver::new();
    let live_env = LiveCaptureEnvironment {
        startup_env: state.capture_owner.startup_env().clone(),
        env_home: None,
        codex_home_override: None,
    };
    let packaged = PackagedAssetRoot {
        canonical_path: PathBuf::from("/opt/orkworks/scripts"),
        utf8_path: "/opt/orkworks/scripts".into(),
    };

    for (platform, tool_id) in [
        (LeafPlatform::LinuxX64, "codex"),
        (LeafPlatform::WindowsX64, "codex"),
        (LeafPlatform::MacosArm64, "claude-code"),
    ] {
        let req = CodexCaptureRequest {
            platform,
            requested_tool_id: tool_id,
            model_id: "gpt-5.4",
            home_root: Path::new("/Users/tester"),
            packaged_root: &packaged,
            live_env: &live_env,
            native_isolation: None,
            session_start_context: None,
        };
        assert_eq!(
            capture_codex_configuration(&state, &req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::UnsupportedProfile)
        );
    }
    assert_eq!(observer.bind_calls.load(Ordering::SeqCst), 0);
}

#[cfg(unix)]
#[test]
fn positive_capture_sorts_active_selection_matches_commitments_never_probes_and_leaks_no_secrets() {
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = MockObserver::new();
    let native_ev = fx.native_evidence("gpt-5.4");
    let context_ev = fx.context_evidence();
    let req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&native_ev),
        session_start_context: Some(&context_ev),
    };

    let published = capture_codex_configuration(&fx.state, &req, &observer)
        .expect("positive Stage 3 capture must succeed");
    fx.assert_never_probed();
    assert_eq!(observer.bind_calls.load(Ordering::SeqCst), 1);
    assert_eq!(observer.live_handle_count(), 1);
    assert_eq!(fx.state.capture_owner.published_capture_count(), 1);

    // Verify deterministic workspaceId & canonical sorted activeSelection ["claude-code", "codex"].
    let expected_ws_id = derive_workspace_id(&fx.workspace_utf8());
    assert_eq!(published.workspace_id(), expected_ws_id);
    assert_eq!(published.workspace_id().len(), 64);

    // Recompute canonical commitments independently and verify exact digest parity.
    let (base_cmd, final_cmd) = fx.stock_commands("gpt-5.4");
    let snap = published.snapshot();
    let catalog_leaf = CatalogLeafV1 {
        schema_version: CATALOG_SCHEMA_VERSION,
        kind: CATALOG_KIND.into(),
        owner_instance_id: snap.owner_id.to_string(),
        owner_revision: snap.epoch.to_string(),
        sidecar_build_id: hex::encode(TEST_BUILD_IDENTITY),
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex".into(),
        model_id: "gpt-5.4".into(),
        builtin_document_base64: encode_canonical_base64(
            EMBEDDED_BUILTINS.as_bytes(),
            EMBEDDED_BUILTINS_MAX_BYTES,
        )
        .unwrap(),
        user_document_state: USER_DOCUMENT_STATE_ABSENT.into(),
        resolver_policy: RESOLVER_POLICY_STOCK_V1.into(),
        resolved_command: base_cmd,
    };
    let obs = sample_observed_five();
    let cat_bytes = super::super::codex_capture_leaves::encode_catalog_leaf(&catalog_leaf).unwrap();
    let cat_digest = super::super::codex_capture_leaves::digest_catalog_bytes(&cat_bytes);
    let home_utf8 = fx.home.to_str().unwrap();
    let pkg_utf8 = fx.packaged.as_utf8();
    let integration_leaf = IntegrationLeafV1 {
        schema_version: INTEGRATION_SCHEMA_VERSION,
        kind: INTEGRATION_KIND.into(),
        owner_instance_id: snap.owner_id.to_string(),
        owner_revision: snap.epoch.to_string(),
        workspace_id: expected_ws_id,
        workspace_generation: snap.workspace_generation.to_string(),
        catalog_digest: cat_digest,
        selected_tool_id: "codex".into(),
        adapter: LeafAdapter {
            binding: "codex".into(),
            representative_tool_id: Some("codex".into()),
            policy_version: ADAPTER_POLICY_VERSION_V1.into(),
        },
        active_selection: LeafActiveSelection {
            revision: "7".into(),
            tool_ids: vec!["claude-code".into(), "codex".into()],
        },
        inventory: vec![
            LeafInventoryItem {
                id: "codex-hook-fragment".into(),
                role: LeafResourceRole::NativeOwnedFragment,
                presence: LeafPresence::Required,
            },
            LeafInventoryItem {
                id: "installed-metadata-helper".into(),
                role: LeafResourceRole::InstalledAsset,
                presence: LeafPresence::Required,
            },
            LeafInventoryItem {
                id: "installed-reporter".into(),
                role: LeafResourceRole::InstalledAsset,
                presence: LeafPresence::Required,
            },
            LeafInventoryItem {
                id: "source-metadata-helper".into(),
                role: LeafResourceRole::SourceAsset,
                presence: LeafPresence::Required,
            },
            LeafInventoryItem {
                id: "source-reporter".into(),
                role: LeafResourceRole::SourceAsset,
                presence: LeafPresence::Required,
            },
        ],
        resources: vec![
            LeafResourceRecord {
                id: "codex-hook-fragment".into(),
                role: LeafResourceRole::NativeOwnedFragment,
                path: format!("{}/.codex/hooks.json", fx.workspace_utf8()),
                state: LeafResourceState::Regular,
                bytes_base64: Some(
                    encode_canonical_base64(&obs.codex_hook_fragment, RESOURCE_DECODED_MAX_BYTES)
                        .unwrap(),
                ),
            },
            LeafResourceRecord {
                id: "installed-metadata-helper".into(),
                role: LeafResourceRole::InstalledAsset,
                path: format!("{home_utf8}/.orkworks/hook-scripts/session-metadata.py"),
                state: LeafResourceState::Regular,
                bytes_base64: Some(
                    encode_canonical_base64(
                        &obs.installed_metadata_helper,
                        RESOURCE_DECODED_MAX_BYTES,
                    )
                    .unwrap(),
                ),
            },
            LeafResourceRecord {
                id: "installed-reporter".into(),
                role: LeafResourceRole::InstalledAsset,
                path: format!("{home_utf8}/.orkworks/hook-scripts/report-harness-event.sh"),
                state: LeafResourceState::Regular,
                bytes_base64: Some(
                    encode_canonical_base64(&obs.installed_reporter, RESOURCE_DECODED_MAX_BYTES)
                        .unwrap(),
                ),
            },
            LeafResourceRecord {
                id: "source-metadata-helper".into(),
                role: LeafResourceRole::SourceAsset,
                path: format!("{pkg_utf8}/session-metadata.py"),
                state: LeafResourceState::Regular,
                bytes_base64: Some(
                    encode_canonical_base64(
                        &obs.source_metadata_helper,
                        RESOURCE_DECODED_MAX_BYTES,
                    )
                    .unwrap(),
                ),
            },
            LeafResourceRecord {
                id: "source-reporter".into(),
                role: LeafResourceRole::SourceAsset,
                path: format!("{pkg_utf8}/report-harness-event.sh"),
                state: LeafResourceState::Regular,
                bytes_base64: Some(
                    encode_canonical_base64(&obs.source_reporter, RESOURCE_DECODED_MAX_BYTES)
                        .unwrap(),
                ),
            },
        ],
        runtime_policy: LeafRuntimePolicy::fixed_v1(),
        final_command: final_cmd.clone(),
    };
    let expected_commitments = compute_leaf_commitments(&catalog_leaf, &integration_leaf).unwrap();
    assert_eq!(
        published.catalog_digest(),
        expected_commitments.catalog_digest
    );
    assert_eq!(
        published.integration_digest(),
        expected_commitments.integration_digest
    );
    assert_eq!(published.final_command(), &final_cmd);

    // Non-retention & non-leakage invariant on Debug output.
    let debug_text = format!("{published:?}");
    assert!(!debug_text.contains(SECRET_USER_HOOK_TOKEN));
    assert!(!debug_text.contains("userOnlySetting"));
    assert!(!debug_text.contains("builtinDocumentBase64"));
    assert!(!debug_text.contains("codex-hook-observation"));
    assert!(!debug_text.contains(VALID_OBSERVED_AT));

    // Fresh status_revalidate returns exact unchanged expires_at without extending it.
    let initial_expiry = published.expires_at();
    std::thread::sleep(Duration::from_millis(10));
    let status = published.status_revalidate(
        &fx.state,
        &fx.live_env,
        &fx.native_owner,
        &fx.executable_owner,
        &fx.context_owner,
        &observer,
    );
    assert_eq!(
        status,
        CaptureStatus::Valid {
            expires_at: initial_expiry
        }
    );
    fx.assert_never_probed();

    published.invalidate_and_release(&fx.state.capture_owner, &observer);
    assert_eq!(observer.live_handle_count(), 0);
    assert_eq!(fx.state.capture_owner.published_capture_count(), 0);
}

#[cfg(unix)]
#[test]
fn pre_capture_denials_cover_metadata_hooks_env_catalog_owner_and_evidence_gates() {
    use std::os::unix::fs::symlink;

    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = MockObserver::new();
    let valid_native = fx.native_evidence("gpt-5.4");
    let valid_context = fx.context_evidence();

    // 1. Developer checkout `CARGO_MANIFEST_DIR/scripts`, symlink to it, trailing slash, and `..` are rejected.
    let dev_scripts =
        std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts")).unwrap();
    assert_eq!(
        PackagedAssetRoot::from_canonical(dev_scripts.clone(), LeafPlatform::MacosArm64)
            .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::NonPackagedAssetRoot)
    );
    let dev_symlink = fx._temp.path().join("dev-scripts-link");
    symlink(&dev_scripts, &dev_symlink).unwrap();
    assert_eq!(
        PackagedAssetRoot::from_canonical(dev_symlink, LeafPlatform::MacosArm64).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::NonPackagedAssetRoot)
    );
    assert_eq!(
        PackagedAssetRoot::from_canonical(
            PathBuf::from(format!("{}/", fx.packaged.as_utf8())),
            LeafPlatform::MacosArm64,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::InvalidPath)
    );
    assert_eq!(
        PackagedAssetRoot::from_canonical(
            PathBuf::from(format!("{}/../packaged-scripts", fx.packaged.as_utf8())),
            LeafPlatform::MacosArm64,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::InvalidPath)
    );

    // 2. Environment drift: CODEX_HOME override, HOME mismatch, HOME absent, packaged dir drift.
    let mut env_codex_home = fx.live_env.clone();
    env_codex_home.codex_home_override = Some(OsString::from("/tmp/other-codex"));
    let req_codex_home = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &env_codex_home,
        native_isolation: Some(&valid_native),
        session_start_context: Some(&valid_context),
    };
    assert_eq!(
        capture_codex_configuration(&fx.state, &req_codex_home, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::CodexHomeOverrideRejected)
    );

    let mut env_home_drift = fx.live_env.clone();
    env_home_drift.env_home = Some(PathBuf::from("/tmp/different-home"));
    let req_home_drift = CodexCaptureRequest {
        live_env: &env_home_drift,
        ..req_codex_home
    };
    assert_eq!(
        capture_codex_configuration(&fx.state, &req_home_drift, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::EnvironmentDrift)
    );

    let mut env_home_none = fx.live_env.clone();
    env_home_none.env_home = None;
    let req_home_none = CodexCaptureRequest {
        live_env: &env_home_none,
        ..req_codex_home
    };
    assert_eq!(
        capture_codex_configuration(&fx.state, &req_home_none, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::EnvironmentDrift)
    );

    // 3. Invalid model_id (empty / control char).
    let req_bad_model = CodexCaptureRequest {
        model_id: "gpt-5.4\n",
        live_env: &fx.live_env,
        ..req_codex_home
    };
    assert_eq!(
        capture_codex_configuration(&fx.state, &req_bad_model, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::InvalidModelId)
    );

    // 4. Evidence missing / NotAdvertised / version < 0.114.0 / wrong model / wrong command / context missing.
    let base_req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&valid_native),
        session_start_context: Some(&valid_context),
    };
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                native_isolation: None,
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::MissingNativeIsolationEvidence)
    );
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                session_start_context: None,
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::MissingSessionStartContextEvidence)
    );

    let mut unregistered = valid_native.clone();
    unregistered.executable_custody = EvidenceOwnerToken::new();
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                native_isolation: Some(&unregistered),
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::NativeIsolationEvidenceMismatch)
    );

    let mut not_adv = valid_native.clone();
    not_adv.isolation_advertisement = IsolationAdvertisement::NotAdvertised;
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                native_isolation: Some(&not_adv),
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::IsolationNotAdvertised)
    );

    let mut old_ver = valid_native.clone();
    old_ver.verified_tool_version = (0, 113, 9);
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                native_isolation: Some(&old_ver),
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::NativeIsolationEvidenceMismatch)
    );

    let mut wrong_cmd = valid_native.clone();
    wrong_cmd.verified_final_command.argv.push("--extra".into());
    assert_eq!(
        capture_codex_configuration(
            &fx.state,
            &CodexCaptureRequest {
                native_isolation: Some(&wrong_cmd),
                ..base_req
            },
            &observer,
        )
        .unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::NativeIsolationEvidenceMismatch)
    );

    // 5. Strict workspace.json denials: missing, corrupt, symlink, FIFO (nonblocking!), unknown ID, codex inactive.
    let ws_json = fx.metadata_root.join("workspace.json");
    let orig_ws_bytes = std::fs::read(&ws_json).unwrap();

    // Missing
    std::fs::remove_file(&ws_json).unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(
            StrictMetadataReadError::NotFound
        ))
    );

    // Corrupt JSON
    std::fs::write(&ws_json, "{ not valid json").unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(
            StrictMetadataReadError::InvalidJson
        ))
    );

    // Symlink
    let decoy = fx.metadata_root.join("decoy.json");
    std::fs::write(&decoy, &orig_ws_bytes).unwrap();
    std::fs::remove_file(&ws_json).unwrap();
    symlink(&decoy, &ws_json).unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(
            StrictMetadataReadError::NonRegularOrSymlink
        ))
    );

    // FIFO (must NOT block because O_NONBLOCK + fstat(S_IFREG) rejects immediately!)
    std::fs::remove_file(&ws_json).unwrap();
    mkfifo(&ws_json);
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(
            StrictMetadataReadError::NonRegularOrSymlink
        ))
    );

    // Unknown active ID, duplicate ID, codex inactive
    std::fs::remove_file(&ws_json).unwrap();
    for bad_ids in [
        vec!["codex".to_string(), "custom-unknown".to_string()],
        vec!["codex".to_string(), "codex".to_string()],
        vec!["claude-code".to_string()],
    ] {
        let mem = WorkspaceMemory {
            last_active_session_id: None,
            last_active_at: None,
            active_harness_ids: bad_ids,
            active_harness_revision: 7,
        };
        std::fs::write(&ws_json, serde_json::to_vec(&mem).unwrap()).unwrap();
        assert_eq!(
            capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::ActiveSelectionInvalid)
        );
    }

    // Restore valid workspace.json
    std::fs::write(&ws_json, &orig_ws_bytes).unwrap();

    // 6. Strict codex-hook-observation.json denials: missing, corrupt, uppercase hex, bad observedAt,
    //    fingerprint mismatch, symlink, FIFO, and active integration claim.
    let hook_json = fx.metadata_root.join("codex-hook-observation.json");
    let orig_hook_bytes = std::fs::read(&hook_json).unwrap();

    std::fs::remove_file(&hook_json).unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::NotFound
        ))
    );

    std::fs::write(&hook_json, "corrupt").unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::InvalidJson
        ))
    );

    // Uppercase hex fingerprint rejected
    let upper_fp = expected_standard_posix_codex_fingerprint().to_uppercase();
    std::fs::write(
        &hook_json,
        serde_json::json!({
            "fingerprint": upper_fp,
            "observedAt": VALID_OBSERVED_AT
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::InvalidSemantics
        ))
    );

    // Non-6-digit RFC3339 observedAt rejected (matches workspace_runtime::parse_hook_observed_at)
    std::fs::write(
        &hook_json,
        serde_json::json!({
            "fingerprint": expected_standard_posix_codex_fingerprint(),
            "observedAt": "2026-11-29T10:00:00Z"
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::InvalidSemantics
        ))
    );

    // Wrong (but syntactically valid) fingerprint rejected
    std::fs::write(
        &hook_json,
        serde_json::json!({
            "fingerprint": "0".repeat(64),
            "observedAt": VALID_OBSERVED_AT
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationFingerprintMismatch)
    );

    // Symlink & FIFO on codex-hook-observation.json
    std::fs::remove_file(&hook_json).unwrap();
    symlink(&decoy, &hook_json).unwrap();
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::NonRegularOrSymlink
        ))
    );
    std::fs::remove_file(&hook_json).unwrap();
    mkfifo(&hook_json);
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::HookObservationUnavailable(
            StrictMetadataReadError::NonRegularOrSymlink
        ))
    );
    std::fs::remove_file(&hook_json).unwrap();
    std::fs::write(&hook_json, &orig_hook_bytes).unwrap();

    // Active integration claim denies immediately via hook_stamp.matches_current() == false.
    {
        let hook_owner = fx
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .hook_observation_owner();
        let _claim = hook_owner.try_integration().expect("claim integration");
        assert_eq!(
            capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
            CaptureError::Changed
        );
    }

    // 7. Non-stock override on an UNRELATED harness (claude-code) rejects capture.
    {
        let mut user_doc = crate::harness::definition::HarnessUserDocument::default();
        user_doc.overrides.insert(
            "claude-code".into(),
            crate::harness::definition::HarnessPatch {
                name: Some("Custom Claude Name".into()),
                ..Default::default()
            },
        );
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        let non_stock = resolve_document(&builtins, &user_doc).unwrap();
        let original = {
            let mut guard = fx.state.harness_catalog.write().unwrap();
            std::mem::replace(&mut *guard, Arc::new(non_stock))
        };
        assert_eq!(
            capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::NonStockCatalog)
        );
        *fx.state.harness_catalog.write().unwrap() = original;
    }

    // 8. Missing ws.lease, workspace_generation == 0, epoch == u64::MAX, WriterInFlight, Uncertain.
    {
        let saved_lease = fx
            .state
            .workspace
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .lease
            .take();
        assert_eq!(
            capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::WorkspaceLeaseMissing)
        );
        fx.state.workspace.lock().unwrap().as_mut().unwrap().lease = saved_lease;
    }

    let saved_gen = fx.state.capture_owner.workspace_generation();
    fx.state.capture_owner.set_workspace_generation_for_test(0);
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::WorkspaceNotAdopted)
    );
    fx.state
        .capture_owner
        .set_workspace_generation_for_test(saved_gen);

    let saved_epoch = fx.state.capture_owner.current_epoch();
    fx.state.capture_owner.set_epoch_for_test(u64::MAX);
    assert_eq!(
        capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::EpochBoundaryInvalid)
    );
    fx.state.capture_owner.set_epoch_for_test(saved_epoch);

    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::HarnessStore);
        assert_eq!(
            capture_codex_configuration(&fx.state, &base_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::OwnerUnavailable(
                CaptureUnavailable::WriterInFlight
            ))
        );
        tok.abort_before_effect();
    }

    // 9. Capacity limit: MAX_PUBLISHED_CAPTURES = 4 live captures allowed; 5th fails closed and releases lease.
    let fresh_native = fx.native_evidence("gpt-5.4");
    let fresh_context = fx.context_evidence();
    let fresh_req = CodexCaptureRequest {
        native_isolation: Some(&fresh_native),
        session_start_context: Some(&fresh_context),
        ..base_req
    };
    let mut held = Vec::new();
    for _ in 0..MAX_PUBLISHED_CAPTURES {
        held.push(capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap());
    }
    assert_eq!(observer.live_handle_count(), MAX_PUBLISHED_CAPTURES);
    assert_eq!(
        capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::OwnerUnavailable(
            CaptureUnavailable::PublicationCapacityExceeded
        ))
    );
    assert_eq!(observer.live_handle_count(), MAX_PUBLISHED_CAPTURES);
    for cap in held {
        cap.invalidate_and_release(&fx.state.capture_owner, &observer);
    }
    assert_eq!(observer.live_handle_count(), 0);
    assert_eq!(fx.state.capture_owner.published_capture_count(), 0);

    // 10. Observer denial & concurrent change map cleanly without leaking handles.
    observer.set_bind_error(Some(CaptureError::Changed));
    assert_eq!(
        capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap_err(),
        CaptureError::Changed
    );
    observer.set_bind_error(Some(CaptureError::Unavailable(
        UnavailableReason::ObserverDenied,
    )));
    assert_eq!(
        capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap_err(),
        CaptureError::Unavailable(UnavailableReason::ObserverDenied)
    );
    observer.set_bind_error(None);

    // 11. In-progress `edit_workspace_memory` denies with StrictMetadataReadError::Busy without blocking.
    {
        let meta = fx
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .reopen_with_shared_workspace_memory();
        let _edit = meta.edit_workspace_memory().unwrap();
        assert_eq!(
            capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::WorkspaceMemoryUnavailable(
                StrictMetadataReadError::Busy
            ))
        );
    }

    // 12. HarnessStore::path() mismatch & replacement owner reject capture.
    {
        let other_home = fx._temp.path().join("other-home");
        std::fs::create_dir_all(&other_home).unwrap();
        let mut other_env = fx.live_env.clone();
        other_env.env_home = Some(other_home.clone());
        other_env.startup_env.home_dir = Some(other_home.clone());
        let req_store_mismatch = CodexCaptureRequest {
            home_root: &other_home,
            live_env: &other_env,
            ..fresh_req
        };
        assert_eq!(
            capture_codex_configuration(&fx.state, &req_store_mismatch, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::HarnessStorePathMismatch)
        );
    }
    {
        // A replacement `ConfigurationCaptureOwner` gets a distinct `owner_id`:
        // 1. Before workspace adoption it denies with `WorkspaceNotAdopted`.
        // 2. After adoption, evidence bound to the old owner fails with `NativeIsolationEvidenceMismatch`.
        // 3. A published capture from the old owner fails `status_revalidate` with `OwnerChanged`.
        let old_cap = capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap();
        let replacement_owner =
            ConfigurationCaptureOwner::new_replacement(fx.live_env.startup_env.clone());
        let rep_state = AppState {
            sessions: Mutex::new(HashMap::new()),
            projection_lock: Mutex::new(()),
            prompt_transition_lock: Mutex::new(()),
            updates: Default::default(),
            session_directory_state: Default::default(),
            git_context_cache: Default::default(),
            session_pids: Mutex::new(HashMap::new()),
            workspace: Mutex::new(None),
            peon: PeonState {
                last_output: StdRwLock::new(HashMap::new()),
                last_inference: StdRwLock::new(HashMap::new()),
                in_flight: StdRwLock::new(HashSet::new()),
                label_hint: StdRwLock::new(HashMap::new()),
                label_pending: StdRwLock::new(HashSet::new()),
                label_epochs: StdRwLock::new(HashMap::new()),
                input_buf: StdRwLock::new(HashMap::new()),
                reported_cwd: StdRwLock::new(HashMap::new()),
                diagnostics: StdRwLock::new(HashMap::new()),
                config: crate::peon::PeonConfig::from_env(),
            },
            harness_catalog: fx.state.harness_catalog.clone(),
            harness_store: fx.state.harness_store.clone(),
            integration_probe_cache: crate::harness::probe_cache::VersionProbeCache::new(),
            capture_owner: replacement_owner.clone(),
            retention_config: tokio::sync::RwLock::new(RetentionConfig::default()),
            bound_port: AtomicU16::new(0),
            providers: crate::providers::ProviderManager::new_with_catalog(
                fx.state.harness_catalog.clone(),
            ),
        };
        assert_eq!(
            capture_codex_configuration(&rep_state, &fresh_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::WorkspaceNotAdopted)
        );
        replacement_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace)
            .commit_workspace_adopted();
        assert_eq!(
            capture_codex_configuration(&rep_state, &fresh_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::NativeIsolationEvidenceMismatch)
        );
        assert_eq!(
            rep_state.capture_owner.verify_published(
                old_cap.preview_id(),
                &old_cap.snapshot(),
                &fx.live_env.startup_env
            ),
            Err(CaptureUnavailable::OwnerReplaced)
        );
        old_cap.invalidate_and_release(&fx.state.capture_owner, &observer);
        assert_eq!(observer.live_handle_count(), 0);
    }

    // 13. Uncertain owner rejects capture.
    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::HarnessStore);
        tok.mark_uncertain(UncertaintyReason::HarnessStoreWriteFailure);
        assert_eq!(
            capture_codex_configuration(&fx.state, &fresh_req, &observer).unwrap_err(),
            CaptureError::Unavailable(UnavailableReason::OwnerUnavailable(
                CaptureUnavailable::Uncertain(UncertaintyReason::HarnessStoreWriteFailure)
            ))
        );
    }

    // Zero executable probes across EVERY denial above!
    fx.assert_never_probed();
}

#[cfg(unix)]
#[test]
fn injected_races_during_slow_reads_and_before_atomic_publish_deny_and_release_lease() {
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = MockObserver::new();
    let app = SessionApplication::new(fx.state.clone());

    let run_raced_capture = |hook_location: &str, race: &dyn Fn()| {
        let native_ev = fx.native_evidence("gpt-5.4");
        let context_ev = fx.context_evidence();
        let req = CodexCaptureRequest {
            platform: LeafPlatform::MacosArm64,
            requested_tool_id: "codex",
            model_id: "gpt-5.4",
            home_root: &fx.home,
            packaged_root: &fx.packaged,
            live_env: &fx.live_env,
            native_isolation: Some(&native_ev),
            session_start_context: Some(&context_ev),
        };
        let hooks = if hook_location == "after_observer_bind" {
            CaptureRaceHooks {
                after_observer_bind: Some(race),
                before_atomic_publish: None,
            }
        } else {
            CaptureRaceHooks {
                after_observer_bind: None,
                before_atomic_publish: Some(race),
            }
        };
        let err = capture_codex_configuration_with_hooks(&fx.state, &req, &observer, hooks)
            .expect_err("raced capture must fail closed");
        assert_eq!(err, CaptureError::Changed);
        assert_eq!(
            observer.live_handle_count(),
            0,
            "lease handle must be released on raced denial"
        );
        assert_eq!(fx.state.capture_owner.published_capture_count(), 0);
    };

    // Race 1: Active selection A -> B -> A during slow read (identical final value!).
    run_raced_capture("after_observer_bind", &|| {
        let r1 = app
            .set_active_harnesses_at(vec!["codex".into()], 7)
            .unwrap()
            .active_harness_revision;
        app.set_active_harnesses_at(vec!["codex".into(), "claude-code".into()], r1)
            .unwrap();
    });

    // Race 2: Hook observation update during slow read.
    run_raced_capture("after_observer_bind", &|| {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::HookObservation);
        let hook_owner = fx
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .hook_observation_owner();
        hook_owner
            .write(&CodexHookObservation {
                fingerprint: expected_standard_posix_codex_fingerprint(),
                observed_at: VALID_OBSERVED_AT.into(),
            })
            .unwrap();
        tok.commit_clean();
    });

    // Race 3: Probe-cache generation bump during slow read.
    run_raced_capture("after_observer_bind", &|| {
        fx.state.bump_harness_probe_generation();
    });

    // Race 4: Workspace adoption bump during slow read.
    run_raced_capture("after_observer_bind", &|| {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        tok.commit_workspace_adopted();
    });

    // Race 5: Controlled writer enters right BEFORE atomic `publish_if_current` (WriterInFlight).
    let held_token = Mutex::new(None);
    run_raced_capture("before_atomic_publish", &|| {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::HarnessStore);
        *held_token.lock().unwrap() = Some(tok);
    });
    held_token.lock().unwrap().take().unwrap().commit_clean();

    // Race 6: Completed epoch bump right BEFORE atomic `publish_if_current`.
    run_raced_capture("before_atomic_publish", &|| {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::HarnessStore);
        tok.commit_clean();
    });

    fx.assert_never_probed();
}

#[cfg(unix)]
#[test]
fn status_revalidate_concurrency_explicit_invalidation_latch_post_ipc_race_still_bound_and_expiry()
{
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = Arc::new(MockObserver::new());

    let capture_fresh = || {
        let native_ev = fx.native_evidence("gpt-5.4");
        let context_ev = fx.context_evidence();
        let req = CodexCaptureRequest {
            platform: LeafPlatform::MacosArm64,
            requested_tool_id: "codex",
            model_id: "gpt-5.4",
            home_root: &fx.home,
            packaged_root: &fx.packaged,
            live_env: &fx.live_env,
            native_isolation: Some(&native_ev),
            session_start_context: Some(&context_ev),
        };
        Arc::new(capture_codex_configuration(&fx.state, &req, observer.as_ref()).unwrap())
    };

    // 1. Concurrent status_revalidate returns Busy; concurrent invalidate_and_release latches
    //    `Validating { invalidated: true }` so returning validator releases lease instead of restoring Bound.
    let cap1 = capture_fresh();
    let entered = Arc::new(Barrier::new(2));
    let cont = Arc::new(Barrier::new(2));
    observer.set_revalidate_barriers(Some(entered.clone()), Some(cont.clone()));

    let t_cap = cap1.clone();
    let t_state = fx.state.clone();
    let t_env = fx.live_env.clone();
    let t_no = fx.native_owner.clone();
    let t_eo = fx.executable_owner.clone();
    let t_co = fx.context_owner.clone();
    let t_obs = observer.clone();
    let handle = std::thread::spawn(move || {
        t_cap.status_revalidate(&t_state, &t_env, &t_no, &t_eo, &t_co, t_obs.as_ref())
    });

    entered.wait();
    // While paused inside Validating: concurrent status_revalidate returns Busy immediately.
    assert_eq!(
        cap1.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Busy
    );
    // Concurrent explicit invalidation latches invalidated = true without dropping handle early.
    cap1.invalidate_and_release(&fx.state.capture_owner, observer.as_ref());
    assert_eq!(fx.state.capture_owner.published_capture_count(), 0);
    cont.wait();

    assert_eq!(
        handle.join().unwrap(),
        CaptureStatus::Invalidated(StatusInvalidationReason::ExplicitlyInvalidated)
    );
    assert_eq!(observer.live_handle_count(), 0);
    assert_eq!(
        cap1.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PreviouslyInvalidated)
    );
    observer.set_revalidate_barriers(None, None);

    // 2. Controlled mutation DURING slow observer.revalidate is caught by post-IPC verify_published
    //    and releases the still-Bound handle.
    let cap2 = capture_fresh();
    let hook_state = fx.state.clone();
    observer.set_revalidate_hook(Some(Arc::new(move || {
        let tok = hook_state
            .capture_owner
            .begin_mutation(MutationKind::HarnessStore);
        tok.commit_clean();
    })));
    assert_eq!(
        cap2.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::OwnerChanged)
    );
    assert_eq!(observer.live_handle_count(), 0);
    observer.set_revalidate_hook(None);

    // 3. StillBoundFailure (e.g. GlobalDescriptorCapExceeded) releases handle exactly once and latches Invalidated.
    let cap3 = capture_fresh();
    let releases_before = observer.release_calls.load(Ordering::SeqCst);
    observer.set_revalidate_outcome(ObserverRevalidateOutcome::StillBoundFailure(
        StatusInvalidationReason::ObserverUnavailable,
    ));
    assert_eq!(
        cap3.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::ObserverUnavailable)
    );
    assert_eq!(
        observer.release_calls.load(Ordering::SeqCst),
        releases_before + 1
    );
    assert_eq!(observer.live_handle_count(), 0);

    // 4. DrainedOrQuarantined does NOT double-release and stays permanently invalidated across A -> B -> A.
    observer.set_revalidate_outcome(ObserverRevalidateOutcome::Fresh);
    let cap4 = capture_fresh();
    let releases_before_drain = observer.release_calls.load(Ordering::SeqCst);
    observer.set_revalidate_outcome(ObserverRevalidateOutcome::DrainedOrQuarantined(
        StatusInvalidationReason::PhysicalResourcesChanged,
    ));
    assert_eq!(
        cap4.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PhysicalResourcesChanged)
    );
    assert_eq!(
        observer.release_calls.load(Ordering::SeqCst),
        releases_before_drain
    );
    assert_eq!(observer.live_handle_count(), 0);
    // Restoring Fresh does NOT resurrect cap4.
    observer.set_revalidate_outcome(ObserverRevalidateOutcome::Fresh);
    assert_eq!(
        cap4.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PreviouslyInvalidated)
    );

    // 5. External workspace.json edit invalidates and never resurrects after restoring bytes (A -> B -> A).
    let cap5 = capture_fresh();
    let ws_json = fx.metadata_root.join("workspace.json");
    let orig_ws = std::fs::read(&ws_json).unwrap();
    std::fs::write(&ws_json, "corrupt").unwrap();
    assert_eq!(
        cap5.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::WorkspaceMemoryChanged)
    );
    std::fs::write(&ws_json, &orig_ws).unwrap();
    assert_eq!(
        cap5.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PreviouslyInvalidated)
    );
    assert_eq!(observer.live_handle_count(), 0);

    // 6. Evidence owner mismatch invalidates and releases handle.
    let cap6 = capture_fresh();
    let foreign_owner = EvidenceOwnerToken::new();
    assert_eq!(
        cap6.status_revalidate(
            &fx.state,
            &fx.live_env,
            &foreign_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::EvidenceOwnerChanged)
    );
    assert_eq!(observer.live_handle_count(), 0);

    // 7. Expiry past expires_at invalidates permanently and releases handle.
    let cap7 = capture_fresh();
    let expired_now = cap7.expires_at() + Duration::from_secs(1);
    assert_eq!(
        cap7.status_revalidate_at(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            observer.as_ref(),
            expired_now,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::Expired)
    );
    assert_eq!(observer.live_handle_count(), 0);
    fx.assert_never_probed();
}

#[cfg(unix)]
#[test]
fn workspace_switch_a_b_a_succeeds_while_published_capture_remains_alive() {
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = MockObserver::new();
    let native_ev = fx.native_evidence("gpt-5.4");
    let context_ev = fx.context_evidence();
    let req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&native_ev),
        session_start_context: Some(&context_ev),
    };

    // Publish capture for workspace A and keep it alive in scope throughout A -> B -> A!
    let published_a = capture_codex_configuration(&fx.state, &req, &observer).unwrap();

    // Switch A -> B (dropping WorkspaceState A's Arc<WorkspaceLease>).
    let metadata_root_b = fx._temp.path().join("metadata-ws-b");
    std::fs::create_dir_all(&metadata_root_b).unwrap();
    let lease_b = Arc::new(WorkspaceLease::acquire(&metadata_root_b).expect("acquire lease B"));
    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        let mut ws_guard = fx.state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(lease_b);
        tok.commit_workspace_adopted();
    }

    // Switch B -> A: acquiring `.sidecar.lock` on metadata_root_a MUST succeed without WouldBlock
    // even though `published_a` is STILL LIVE (proving Weak<WorkspaceLease> never pins flock!).
    let reacquired_lease_a = WorkspaceLease::acquire(&fx.metadata_root)
        .expect("reacquiring workspace A lock must succeed while published_a is still alive");
    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        let mut ws_guard = fx.state.workspace.lock().unwrap();
        let ws = ws_guard.as_mut().unwrap();
        ws.lease = Some(Arc::new(reacquired_lease_a));
        tok.commit_workspace_adopted();
    }

    // `published_a` MUST now fail closed on status_revalidate and release its observer handle.
    assert_eq!(
        published_a.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::WorkspaceChanged)
    );
    assert_eq!(observer.live_handle_count(), 0);
    fx.assert_never_probed();
}

#[cfg(unix)]
#[test]
fn workspace_switch_a_b_a_succeeds_during_in_flight_status_revalidate_ipc() {
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = Arc::new(MockObserver::new());
    let native_ev = fx.native_evidence("gpt-5.4");
    let context_ev = fx.context_evidence();
    let req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&native_ev),
        session_start_context: Some(&context_ev),
    };

    let cap = Arc::new(capture_codex_configuration(&fx.state, &req, observer.as_ref()).unwrap());
    let entered = Arc::new(Barrier::new(2));
    let cont = Arc::new(Barrier::new(2));
    observer.set_revalidate_barriers(Some(entered.clone()), Some(cont.clone()));

    let t_cap = cap.clone();
    let t_state = fx.state.clone();
    let t_env = fx.live_env.clone();
    let t_no = fx.native_owner.clone();
    let t_eo = fx.executable_owner.clone();
    let t_co = fx.context_owner.clone();
    let t_obs = observer.clone();
    let revalidate_thread = std::thread::spawn(move || {
        t_cap.status_revalidate(&t_state, &t_env, &t_no, &t_eo, &t_co, t_obs.as_ref())
    });

    // Wait until status_revalidate is inside observer.revalidate (slow worker IPC).
    entered.wait();

    // Perform full A -> B -> A workspace switch INCLUDING reacquiring `.sidecar.lock` on A
    // WHILE status_revalidate is paused in worker IPC! Must NOT hit WouldBlock.
    let metadata_root_b = fx._temp.path().join("metadata-ws-ipc-b");
    std::fs::create_dir_all(&metadata_root_b).unwrap();
    let lease_b = Arc::new(WorkspaceLease::acquire(&metadata_root_b).expect("acquire lease B"));
    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        fx.state.workspace.lock().unwrap().as_mut().unwrap().lease = Some(lease_b);
        tok.commit_workspace_adopted();
    }
    let reacquired_lease_a = WorkspaceLease::acquire(&fx.metadata_root)
        .expect("reacquiring workspace A lock must succeed during in-flight status_revalidate IPC");
    {
        let tok = fx
            .state
            .capture_owner
            .begin_mutation(MutationKind::WorkspaceOpenOrReplace);
        fx.state.workspace.lock().unwrap().as_mut().unwrap().lease =
            Some(Arc::new(reacquired_lease_a));
        tok.commit_workspace_adopted();
    }

    cont.wait();
    assert_eq!(
        revalidate_thread.join().unwrap(),
        CaptureStatus::Invalidated(StatusInvalidationReason::WorkspaceChanged)
    );
    assert_eq!(observer.live_handle_count(), 0);
    assert_eq!(fx.state.capture_owner.published_capture_count(), 0);
    fx.assert_never_probed();
}

#[cfg(unix)]
#[test]
fn panic_unwind_during_capture_or_status_revalidate_releases_lease_and_unpublishes() {
    let fx = Stage3Fixture::new(TEST_BUILD_IDENTITY);
    let observer = MockObserver::new();

    // 1. Panic after observer.bind_and_observe_five during capture releases LeaseHandle via BindHandleGuard.
    let native_ev = fx.native_evidence("gpt-5.4");
    let context_ev = fx.context_evidence();
    let req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&native_ev),
        session_start_context: Some(&context_ev),
    };
    let capture_panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let panic_hook = || panic!("injected capture unwind");
        let _ = capture_codex_configuration_with_hooks(
            &fx.state,
            &req,
            &observer,
            CaptureRaceHooks {
                after_observer_bind: Some(&panic_hook),
                before_atomic_publish: None,
            },
        );
    }));
    assert!(capture_panic.is_err());
    assert_eq!(
        observer.live_handle_count(),
        0,
        "BindHandleGuard must release LeaseHandle on panic unwind"
    );
    assert_eq!(fx.state.capture_owner.published_capture_count(), 0);

    // 2. Panic inside observer.revalidate transitions Validating -> Invalidated, unpublishes, and releases LeaseHandle.
    let cap = capture_codex_configuration(&fx.state, &req, &observer).unwrap();
    assert_eq!(observer.live_handle_count(), 1);
    assert_eq!(fx.state.capture_owner.published_capture_count(), 1);

    observer.set_revalidate_hook(Some(Arc::new(|| panic!("injected revalidate unwind"))));
    let revalidate_panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = cap.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        );
    }));
    observer.set_revalidate_hook(None);
    assert!(revalidate_panic.is_err());
    assert_eq!(
        observer.live_handle_count(),
        0,
        "ValidatingPanicGuard must release LeaseHandle on panic unwind"
    );
    assert_eq!(
        fx.state.capture_owner.published_capture_count(),
        0,
        "ValidatingPanicGuard must unpublish preview_id on panic unwind"
    );
    assert_eq!(
        cap.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PreviouslyInvalidated)
    );
    fx.assert_never_probed();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn macos_arm64_real_lease_pool_end_to_end_capture_revalidate_external_edit_and_zero_leak() {
    use super::super::codex_capture_owner::{
        build_identity,
        lease::LeasePool,
        pool::{MAX_SLOTS, STARTUP_BUDGET},
    };

    // Locate the compiled `orkworksd` binary built alongside this test binary.
    let current = std::env::current_exe().expect("current_exe");
    let orkworksd_bin = current
        .parent()
        .and_then(Path::parent)
        .expect("target profile dir")
        .join("orkworksd");
    assert!(
        orkworksd_bin.is_file(),
        "expected compiled orkworksd binary at {} (run `cargo build --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd` or `cargo test --locked`)",
        orkworksd_bin.display()
    );

    let real_build_id = build_identity();
    let fx = Stage3Fixture::new(real_build_id);
    let pool = LeasePool::start_for_executable(&orkworksd_bin, real_build_id, STARTUP_BUDGET);
    assert_eq!(
        pool.accounting().idle,
        MAX_SLOTS,
        "all 4 custody slots must boot cleanly against compiled orkworksd binary"
    );
    let observer = LeasePoolObserver::new(pool);

    // 1. Real five-resource capture + fresh status_revalidate.
    let native_ev = fx.native_evidence("gpt-5.4");
    let context_ev = fx.context_evidence();
    let req = CodexCaptureRequest {
        platform: LeafPlatform::MacosArm64,
        requested_tool_id: "codex",
        model_id: "gpt-5.4",
        home_root: &fx.home,
        packaged_root: &fx.packaged,
        live_env: &fx.live_env,
        native_isolation: Some(&native_ev),
        session_start_context: Some(&context_ev),
    };
    let cap1 = capture_codex_configuration(&fx.state, &req, &observer)
        .expect("real macOS arm64 five-resource capture must succeed");
    fx.assert_never_probed();
    assert!(!format!("{cap1:?}").contains(SECRET_USER_HOOK_TOKEN));

    let expires_1 = cap1.expires_at();
    assert_eq!(
        cap1.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Valid {
            expires_at: expires_1
        }
    );

    // 2. External mutation to `.codex/hooks.json` invalidates permanently even after restoring bytes.
    let hooks_path = fx.workspace.join(".codex/hooks.json");
    let orig_hooks = std::fs::read(&hooks_path).unwrap();
    std::fs::write(&hooks_path, "{}").unwrap();
    assert_eq!(
        cap1.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PhysicalResourcesChanged)
    );
    std::fs::write(&hooks_path, &orig_hooks).unwrap();
    assert_eq!(
        cap1.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PreviouslyInvalidated)
    );

    // 3. Second capture + appearing `home/.orkworks/harnesses.json` triggers absence-witness invalidation.
    let cap2 = capture_codex_configuration(&fx.state, &req, &observer)
        .expect("second capture after restoring hooks.json must succeed");
    let harnesses_path = fx.home.join(".orkworks/harnesses.json");
    std::fs::write(&harnesses_path, "{\"overrides\":{}}").unwrap();
    assert_eq!(
        cap2.status_revalidate(
            &fx.state,
            &fx.live_env,
            &fx.native_owner,
            &fx.executable_owner,
            &fx.context_owner,
            &observer,
        ),
        CaptureStatus::Invalidated(StatusInvalidationReason::PhysicalResourcesChanged)
    );
    std::fs::remove_file(&harnesses_path).unwrap();

    // 4. Verify zero leaked FDs/slots and clean worker shutdown.
    let mut pool = observer.pool().lock().unwrap();
    let acct = pool.accounting();
    assert_eq!(acct.bound, 0);
    assert_eq!(acct.cleanup_unconfirmed, 0);
    assert_eq!(acct.resource_fds, 0);
    assert_eq!(acct.idle, MAX_SLOTS);
    let report = pool.shutdown(Duration::from_secs(2));
    assert_eq!(report.cleanup_unconfirmed, 0);
    fx.assert_never_probed();
}
