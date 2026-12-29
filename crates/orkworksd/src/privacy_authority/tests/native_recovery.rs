//! Exercise the actual desktop settings owner and fixed authority client
//! against the real authenticated sidecar router, in disposable profiles.
use super::*;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

async fn desktop_stage(directory: &Path, port: u16, stage: &str, mode: &str) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/tests/fixtures/peonSettingsRecovery.ts");
    let mut command = tokio::process::Command::new("node");
    command
        .arg("--experimental-strip-types")
        .arg(script)
        .arg(stage)
        .arg(mode)
        .arg(directory)
        .arg(port.to_string())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        // The fixture is fixed loopback only; do not route synthetic authority
        // through an inherited Node proxy configuration.
        .env_remove("NODE_USE_ENV_PROXY")
        .env_remove("NODE_OPTIONS")
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(30), command.output())
        .await
        .expect("native recovery fixture timed out")
        .expect("Node from .nvmrc is required for the real desktop recovery fixture");
    assert!(
        output.status.success(),
        "native recovery fixture {stage}/{mode} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        format!("native-peon-recovery:{stage}:{mode}").as_bytes()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_desktop_recovery_revokes_before_native_settings_publication() {
    let (temp, store, peon, manual) = fixture();
    let mut sacrificial = binding("native-recovery-sacrificial", Purpose::Peon);
    sacrificial.model = "synthetic-sacrifice".into();
    let first = store.approve(None, peon.clone()).unwrap();
    let second = store.approve(first.revision, manual.clone()).unwrap();
    let initial = store.approve(second.revision, sacrificial.clone()).unwrap();
    let peon_revision = store.capture(&peon).unwrap().unwrap();
    let manual_revision = store.capture(&manual).unwrap().unwrap();

    let directory = temp.path().join("desktop-recovery-fixture");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join(".synthetic-recovery-fixture"),
        "native-peon-recovery-fixture-v1",
    )
    .unwrap();
    let store = Arc::new(store);
    let mut state = crate::test_support::test_app_state_with_workspace(temp.path());
    Arc::get_mut(&mut state)
        .unwrap()
        .providers
        .set_privacy_authority_for_tests(store.clone());
    // Test-only response-release fence: observe both native filesystems
    // independently before the desktop can see a successful revoke response.
    // This is stronger than inferring the write order from child exit.
    let witness_mode = Arc::new(AtomicU8::new(0));
    let witnesses = Arc::new(AtomicUsize::new(0));
    let router = crate::build_router_with_access(
        state,
        crate::http::api_auth::ApiAccess::enforced("synthetic-renderer-token".into()),
    )
    .layer(axum::middleware::from_fn({
        let mode = witness_mode.clone();
        let count = witnesses.clone();
        let root = temp.path().to_path_buf();
        let primary = directory.join("settings.json");
        let manual = manual.clone();
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let mode = mode.load(Ordering::Acquire);
            let count = count.clone();
            let root = root.clone();
            let primary = primary.clone();
            let manual = manual.clone();
            async move {
                let witness = mode != 0
                    && request.method() == axum::http::Method::POST
                    && request.uri().path() == "/settings/privacy/authority";
                let response = next.run(request).await;
                if witness && response.status().is_success() {
                    tokio::task::spawn_blocking(move || {
                        let independent = Store::new(root);
                        let snapshot = independent.inspect().unwrap();
                        assert!(snapshot
                            .grants
                            .iter()
                            .all(|grant| grant.binding.purpose != Purpose::Peon));
                        assert_eq!(independent.capture(&manual), Ok(Some(manual_revision)));
                        match mode {
                            1 => assert_eq!(std::fs::read(&primary).unwrap(), b"malformed-primary"),
                            2 => assert_eq!(
                                std::fs::read(&primary).unwrap_err().kind(),
                                std::io::ErrorKind::NotFound
                            ),
                            _ => unreachable!("unexpected native recovery witness mode"),
                        }
                    })
                    .await
                    .expect("independent pre-publication native witness failed");
                    count.fetch_add(1, Ordering::Release);
                }
                response
            }
        }
    }));
    let token =
        crate::test_support::open_plan_token::set("privacy-native-recovery-test-token").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let _token = token;
        axum::serve(listener, router).await.unwrap();
    });

    // Read every committed result through an independent native store owner,
    // not the HTTP response or cached process-local grant.
    let independent = Store::new(temp.path().to_path_buf());
    desktop_stage(&directory, port, "prepare", "invalid").await;
    assert_eq!(independent.inspect().unwrap(), initial);
    desktop_stage(&directory, port, "stale", "invalid").await;
    assert!(store.locally_denied());
    assert_eq!(store.capture(&peon), Err(Error::Unavailable));
    assert_eq!(independent.capture(&peon), Ok(Some(peon_revision)));
    assert_eq!(independent.capture(&manual), Ok(Some(manual_revision)));
    assert_eq!(independent.capture(&sacrificial), Ok(None));

    // A fresh desktop process retries the same intent. Its injected preference
    // publication failure must not undo the actual committed sidecar denial.
    witness_mode.store(1, Ordering::Release);
    desktop_stage(&directory, port, "persist-failure", "invalid").await;
    assert_eq!(witnesses.load(Ordering::Acquire), 1);
    assert!(!store.locally_denied());
    assert_eq!(independent.capture(&peon), Ok(None));
    assert_eq!(independent.capture(&manual), Ok(Some(manual_revision)));
    let denied = independent.inspect().unwrap();
    desktop_stage(&directory, port, "commit", "invalid").await;
    assert_eq!(witnesses.load(Ordering::Acquire), 2);
    let replaced = independent.inspect().unwrap();
    assert_ne!(replaced.revision, denied.revision);
    assert_eq!(independent.capture(&peon), Ok(None));
    assert_eq!(independent.capture(&manual), Ok(Some(manual_revision)));
    desktop_stage(&directory, port, "ordinary", "invalid").await;
    assert_eq!(independent.inspect().unwrap(), replaced);

    // Also qualify the native new-file publication path with a missing primary.
    // This is a test-only grant for the second disposable scenario.
    witness_mode.store(0, Ordering::Release);
    let approved = store.approve(replaced.revision, peon.clone()).unwrap();
    let fresh_peon = independent.capture(&peon).unwrap().unwrap();
    assert_ne!(fresh_peon, peon_revision);
    // Ordinary startup must preserve a genuinely current synthetic Peon grant,
    // not merely leave an already-empty purpose alone.
    desktop_stage(&directory, port, "ordinary", "invalid").await;
    assert_eq!(independent.inspect().unwrap(), approved);
    assert_eq!(independent.capture(&peon), Ok(Some(fresh_peon)));

    desktop_stage(&directory, port, "prepare", "missing").await;
    assert_eq!(independent.capture(&peon), Ok(Some(fresh_peon)));
    witness_mode.store(2, Ordering::Release);
    desktop_stage(&directory, port, "commit", "missing").await;
    assert_eq!(witnesses.load(Ordering::Acquire), 3);
    let created = independent.inspect().unwrap();
    assert_eq!(independent.capture(&peon), Ok(None));
    assert_eq!(independent.capture(&manual), Ok(Some(manual_revision)));
    desktop_stage(&directory, port, "ordinary", "missing").await;
    assert_eq!(independent.inspect().unwrap(), created);

    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}
