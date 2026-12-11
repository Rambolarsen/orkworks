//! Actual worker entrypoint and cross-language pipe qualification. Synthetic data only.
use std::{
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

const WORKER: &str = "--peon-capture-export-v1";

fn refused_worker(extra: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_orkworksd"))
        .arg(WORKER)
        .args(extra)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("worker did not fail closed before daemon startup");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

fn assert_refused(result: Output) {
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert!(result.stderr.is_empty());
}

#[test]
fn helper_mode_with_extra_arguments_refuses_before_daemon_startup() {
    assert_refused(refused_worker(&["unexpected"]));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn unsupported_platform_helper_mode_refuses_before_daemon_startup() {
    assert_refused(refused_worker(&[]));
}

#[cfg(target_os = "macos")]
#[test]
fn worker_without_private_input_refuses_before_daemon_startup() {
    assert_refused(refused_worker(&[]));
}

#[cfg(target_os = "macos")]
#[test]
fn real_node_main_client_and_native_worker_complete_private_pipe_protocol() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("node")
        .current_dir(repo)
        .args([
            "--experimental-strip-types",
            "apps/desktop/tests/fixtures/privateCaptureExportNative.ts",
            env!("CARGO_BIN_EXE_orkworksd"),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "native pipe fixture failed: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
}
