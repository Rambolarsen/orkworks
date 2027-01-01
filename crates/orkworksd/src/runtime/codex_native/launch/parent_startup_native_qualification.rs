//! Ignored macOS arm64 native qualification. Exact one-use packet required.
//! This module is absent from production and does not run in the default suite.
use super::{
    parent_startup_transport::{
        InitializeStep, OwnedParentStartupTransport, Scope, StartupStep, INITIALIZE_TIMEOUT,
        STARTUP_TIMEOUT,
    },
    process_group_exists, NativeError, OwnedProcess,
};
use crate::taskmaster::{codex_parent_startup_native_fixture, CodexParentStartup};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const BINARY_SHA: &str = "c1b28ffe0db1902e6b4e0c8c7df8c028cd0f4509e248ed13e0008bd3923df6f2";
const ARCHIVE_SHA: &str = "b86f5558ea21fbbbbd17bab6144484ef22988cc9cefb3e58e2d438b463ad949e";
const PACKET_ENV: &str = "ORKWORKS_PARENT_STARTUP_PACKET_DIR";
type Result<T> = std::result::Result<T, &'static str>;

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn file_hash(path: &Path, max: u64) -> Result<String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "packet-file")?;
    if !meta.file_type().is_file() || meta.len() > max {
        return Err("packet-file");
    }
    let mut file = File::open(path).map_err(|_| "packet-file")?;
    let mut digest = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut count = 0u64;
    loop {
        let size = file.read(&mut buf).map_err(|_| "packet-file")?;
        if size == 0 {
            break;
        }
        count += size as u64;
        if count > max {
            return Err("packet-file");
        }
        digest.update(&buf[..size]);
    }
    if count != meta.len() {
        return Err("packet-file");
    }
    Ok(hex::encode(digest.finalize()))
}
fn fixed_bytes(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(value).expect("fixed packet JSON");
    bytes.push(b'\n');
    bytes
}
fn bounded_read(path: &Path) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path).map_err(|_| "packet-file")?;
    if !meta.file_type().is_file() || meta.len() > 65536 {
        return Err("packet-file");
    }
    let mut data = Vec::new();
    File::open(path)
        .map_err(|_| "packet-file")?
        .take(65537)
        .read_to_end(&mut data)
        .map_err(|_| "packet-file")?;
    if data.len() > 65536 {
        return Err("packet-file");
    }
    Ok(data)
}
fn create_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| "packet-create-new")?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| "packet-write")?;
    // Persist the create-new directory entry as well as the file. For the
    // spent marker, failure must stop before even binding the sentinel.
    let parent = path.parent().ok_or("packet-directory")?;
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| "packet-directory-sync")
}
fn packet_dir() -> Result<PathBuf> {
    private_dir(PACKET_ENV, "ork610-codex173-pin.")
}
fn private_dir(env: &str, prefix: &str) -> Result<PathBuf> {
    let dir = PathBuf::from(std::env::var(env).map_err(|_| "packet-missing")?);
    let meta = fs::symlink_metadata(&dir).map_err(|_| "packet-directory")?;
    if !meta.file_type().is_dir()
        || meta.permissions().mode() & 0o077 != 0
        || fs::canonicalize(&dir).map_err(|_| "packet-directory")? != dir
        || dir.parent() != Some(Path::new("/private/tmp"))
        || !dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(prefix))
    {
        return Err("packet-directory");
    }
    Ok(dir)
}
fn expected_packet(dir: &Path, scope: Scope) -> Result<Vec<u8>> {
    let runner = std::env::current_exe().map_err(|_| "runner-identity")?;
    if runner != dir.join("qualification-runner") {
        return Err("runner-identity");
    }
    if file_hash(&dir.join("codex-aarch64-apple-darwin.tar.gz"), 120_000_000)? != ARCHIVE_SHA
        || file_hash(&dir.join("codex.bin"), 300_000_000)? != BINARY_SHA
    {
        return Err("artifact-drift");
    }
    Ok(fixed_bytes(&json!({
        "schemaVersion": 1, "directory": dir.to_str().ok_or("packet-directory")?,
        "candidate": "codex-0.173.0-macos-arm64-parent-startup-only",
        "archiveSha256": ARCHIVE_SHA, "binarySha256": BINARY_SHA,
        "runnerSha256": file_hash(&runner, 512*1024*1024)?,
        "sourceSha256s": {
            "qualification": sha(include_bytes!("parent_startup_native_qualification.rs")),
            "transport": sha(include_bytes!("parent_startup_transport.rs")),
            "owner": sha(include_bytes!("../launch.rs")),
            "fixture": sha(include_bytes!("../../../taskmaster/root_bootstrap_tests.rs")),
            "startup": sha(include_bytes!("../../../taskmaster/root_bootstrap/codex_startup.rs")),
            "preview": sha(include_bytes!("../../../taskmaster/root_bootstrap/codex_preview.rs")),
            "vectors": sha(include_bytes!("../../../../../../docs/validation/root-bootstrap-vectors.json"))
        },
        "scope": {"modelLabel": scope.model(), "provider": "ork610-local", "privateSyntheticRoot": true,
            "noProductionData": true, "noHostedModel": true, "noFallback": true},
        "limits": {"nativeInvocations":1,"initialize":1,"threadStart":1,"turns":0,"childLaunches":0,
            "providerConnections":0,"retries":0,"frameBytes":1048576,"initializeSeconds":INITIALIZE_TIMEOUT.as_secs(),
            "startupSeconds":STARTUP_TIMEOUT.as_secs(),"cleanupCheckSeconds":2,"rawMetadataBytes":33554432,"rawEntries":512}
    })))
}
fn approval_bytes(packet: &[u8]) -> Vec<u8> {
    fixed_bytes(&json!({"decision":"approve-one-parent-startup","packetSha256":sha(packet)}))
}
fn consume(dir: &Path) -> Result<()> {
    consume_checked(dir, &expected_packet(dir, Scope::Startup)?)
}
fn consume_checked(dir: &Path, expected: &[u8]) -> Result<()> {
    consume_decision(dir, expected, "approve-one-parent-startup")
}
fn consume_decision(dir: &Path, expected: &[u8], decision: &str) -> Result<()> {
    let packet = bounded_read(&dir.join("packet.json"))?;
    if packet != expected {
        return Err("packet-drift");
    }
    if bounded_read(&dir.join("approval.json"))?
        != fixed_bytes(&json!({"decision":decision,"packetSha256":sha(&packet)}))
    {
        return Err("approval-mismatch");
    }
    create_new(
        &dir.join("spent.json"),
        &fixed_bytes(&json!({"packetSha256":sha(&packet),"spent":true})),
    )
}

#[test]
fn native_parent_packet_approval_and_spent_are_exact() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = b"synthetic packet";
    let path = dir.path();
    let spent = path.join("spent.json");
    fs::write(path.join("packet.json"), bytes).unwrap();
    assert!(consume_checked(path, bytes).is_err());
    assert!(!spent.exists());
    fs::write(
        path.join("approval.json"),
        approval_bytes(b"changed packet"),
    )
    .unwrap();
    assert_eq!(consume_checked(path, bytes), Err("approval-mismatch"));
    assert!(!spent.exists());
    fs::write(path.join("approval.json"), approval_bytes(bytes)).unwrap();
    assert_eq!(
        consume_checked(path, b"changed packet"),
        Err("packet-drift")
    );
    assert!(!spent.exists());
    assert!(consume_checked(path, bytes).is_ok());
    assert!(consume_checked(path, bytes).is_err());
    assert_eq!(
        bounded_read(&spent).unwrap(),
        fixed_bytes(&json!({"packetSha256":sha(bytes),"spent":true}))
    );
}

#[test]
#[ignore = "offline packet generator; never starts a native process"]
fn generate_native_parent_startup_packet() {
    let dir = packet_dir().expect("fixed private packet directory");
    let bytes = expected_packet(&dir, Scope::Startup).expect("exact recovered artifact and runner");
    create_new(&dir.join("packet.json"), &bytes).expect("new packet only");
    println!("packet_sha256={}", sha(&bytes));
}

struct Sentinel {
    listener: tokio::net::TcpListener,
    port: u16,
}
impl Sentinel {
    async fn start() -> Result<Self> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "sentinel-bind")?;
        let port = listener.local_addr().map_err(|_| "sentinel-bind")?.port();
        Ok(Self { listener, port })
    }

    // After the owned group exits, check for any connection queued during shutdown.
    async fn pending_connection(&self) -> Result<bool> {
        match tokio::time::timeout(Duration::from_millis(100), self.listener.accept()).await {
            Ok(Ok(_)) => Ok(true),
            Ok(Err(_)) => Err("sentinel-accept"),
            Err(_) => Ok(false),
        }
    }
}

#[tokio::test]
async fn native_parent_sentinel_detects_queued_connection() {
    let sentinel = Sentinel::start().await.unwrap();
    assert!(!sentinel.pending_connection().await.unwrap());
    let _connection =
        tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, sentinel.port))
            .await
            .unwrap();
    assert!(sentinel.pending_connection().await.unwrap());
}

fn config(port: u16, scope: Scope) -> String {
    let model = scope.model();
    format!(
        r#"approval_policy = "never"
sandbox_mode = "read-only"
web_search = "disabled"
check_for_update_on_startup = false
model = "{model}"
model_provider = "ork610-local"
[analytics]
enabled = false
[otel]
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
log_user_prompt = false
log_agent_responses = false
[model_providers.ork610-local]
name = "Qualification sentinel"
base_url = "http://127.0.0.1:{port}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
supports_websockets = false
"#
    )
}

#[derive(Default)]
struct Observation {
    initialization: Option<(Duration, InitializeStep)>,
    startup: Option<(Duration, StartupStep)>,
    attempted: bool,
    spawned: bool,
    group_gone: bool,
    provider_connections: usize,
    roots_removed: bool,
    turn_requested: bool,
    provider_replied: bool,
    turn_elapsed: Option<Duration>,
}
fn check_raw_metadata(root: &Path, binary: &Path) -> Result<()> {
    let mut dirs = vec![root.to_path_buf()];
    let mut entries = 0usize;
    let mut total = 0u64;
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir).map_err(|_| "raw-metadata")? {
            let path = item.map_err(|_| "raw-metadata")?.path();
            entries += 1;
            if entries > 512 {
                return Err("raw-metadata-limit");
            }
            let metadata = fs::symlink_metadata(&path).map_err(|_| "raw-metadata")?;
            if metadata.file_type().is_dir() {
                dirs.push(path);
            } else if metadata.file_type().is_file() {
                if path == binary {
                    continue;
                }
                total = total
                    .checked_add(metadata.len())
                    .ok_or("raw-metadata-limit")?;
                if metadata.len() > 8 * 1024 * 1024 || total > 32 * 1024 * 1024 {
                    return Err("raw-metadata-limit");
                }
            } else {
                return Err("raw-metadata-kind");
            }
        }
    }
    Ok(())
}

fn native_initialize_reason(error: NativeError) -> &'static str {
    match error {
        NativeError::Disconnected => "native-initialize-disconnected",
        NativeError::Authentication => "native-initialize-authentication",
        NativeError::Shape => "native-initialize-shape",
        NativeError::UnsupportedRequest => "native-initialize-unsupported-request",
        NativeError::Limit => "native-initialize-limit",
        NativeError::Timeout => "native-initialize-timeout",
        NativeError::Stale => "native-initialize-stale",
        NativeError::Root => "native-initialize-root",
        NativeError::Unavailable => "native-initialize-unavailable",
    }
}

fn native_startup_reason(error: NativeError) -> &'static str {
    match error {
        NativeError::Disconnected => "native-startup-disconnected",
        NativeError::Authentication => "native-startup-authentication",
        NativeError::Shape => "native-startup-shape",
        NativeError::UnsupportedRequest => "native-startup-unsupported-request",
        NativeError::Limit => "native-startup-limit",
        NativeError::Timeout => "native-startup-timeout",
        NativeError::Stale => "native-startup-stale",
        NativeError::Root => "native-startup-root",
        NativeError::Unavailable => "native-startup-unavailable",
    }
}

async fn run_startup_transport<'a>(
    mut transport: OwnedParentStartupTransport<'a>,
    scope: Scope,
    codex_home: &str,
    transaction: CodexParentStartup,
    observation: &mut Observation,
) -> Result<(OwnedParentStartupTransport<'a>, String)> {
    let start = tokio::time::Instant::now();
    let result = transport
        .initialize_for_qualification(codex_home, scope)
        .await;
    observation.initialization = Some((start.elapsed(), transport.initialize_step()));
    result.map_err(native_initialize_reason)?;
    let mut step = StartupStep::Started;
    let start = tokio::time::Instant::now();
    let result = transport
        .start_retaining_pipes(transaction, &mut step)
        .await;
    observation.startup = Some((start.elapsed(), step));
    let (matched, transport) = result.map_err(native_startup_reason)?;
    if matched.classification() != "unverified-parent-startup-match-only" {
        return Err("native-classification");
    }
    Ok((transport, matched.thread_id().to_owned()))
}

fn write_receipt(dir: &Path, result: Result<()>, obs: &Observation) -> Result<&'static str> {
    let outcome = if result.is_ok() && obs.roots_removed {
        "observed-unverified-startup"
    } else {
        "stopped-unverified"
    };
    let receipt = fixed_bytes(&json!({
        "initializeElapsedMs": obs.initialization.map(|(elapsed, _)| elapsed.as_millis()),
        "lastInitializeStep": obs.initialization.map(|(_, step)| step),
        "startupElapsedMs": obs.startup.map(|(elapsed, _)| elapsed.as_millis()),
        "lastStartupStep": obs.startup.map(|(_, step)| step),
        "outcome": outcome,
        "reason": result.err(),
        "nativeAttempted": obs.attempted,
        "nativeSpawned": obs.spawned,
        "groupGone": obs.group_gone,
        "providerConnections": obs.provider_connections,
        "rawRootsRemoved": obs.roots_removed,
        "turnsRequested": 0,
        "childLaunchesRequested": 0
    }));
    create_new(&dir.join("receipt.json"), &receipt)?;
    Ok(outcome)
}

impl Scope {
    fn model(self) -> &'static str {
        match self {
            Self::Startup => "gpt-5.4-mini",
            Self::Turn => "ork610-scripted",
        }
    }
}

async fn live_once(
    scope: Scope,
    dir: &Path,
    root: &Path,
    observation: &mut Observation,
) -> Result<()> {
    let home = root.join("home");
    let codex = root.join("codex-home");
    let tmp = root.join("tmp");
    let cwd = root.join("work");
    for path in [&home, &codex, &tmp, &cwd] {
        fs::create_dir(path).map_err(|_| "private-root")?;
    }
    let binary = root.join("codex");
    fs::copy(dir.join("codex.bin"), &binary).map_err(|_| "artifact-copy")?;
    if file_hash(&binary, 300_000_000)? != BINARY_SHA {
        return Err("artifact-drift");
    }
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o500)).map_err(|_| "artifact-mode")?;
    let transaction =
        codex_parent_startup_native_fixture(2, cwd.to_str().ok_or("private-root")?, scope.model());
    let sentinel = Sentinel::start().await?;
    let settings = match scope {
        Scope::Startup => config(sentinel.port, scope),
        Scope::Turn => synthetic_turn::prepare_settings(sentinel.port, &codex)?,
    };
    fs::write(codex.join("config.toml"), settings).map_err(|_| "private-config")?;
    let mut command = Command::new(&binary);
    command
        .args(["app-server", "--stdio", "--strict-config"])
        .current_dir(&cwd)
        .env_clear()
        .env("HOME", &home)
        .env("CODEX_HOME", &codex)
        .env("TMPDIR", &tmp)
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    observation.attempted = true;
    let mut owner = OwnedProcess::spawn(command).map_err(|_| "native-spawn")?;
    observation.spawned = true;
    let pid = owner
        .child
        .as_ref()
        .and_then(|c| libc::pid_t::try_from(c.id()).ok())
        .ok_or("native-owner")?;
    let params = transaction.request_params();
    let startup = async {
        let transport =
            OwnedParentStartupTransport::take(&mut owner).map_err(|_| "native-pipes")?;
        run_startup_transport(
            transport,
            scope,
            codex.to_str().ok_or("private-root")?,
            transaction,
            observation,
        )
        .await
    };
    let startup_result = tokio::select! {
        biased;
        connection = sentinel.listener.accept() => {
            match connection {
                Ok(_) => {
                    observation.provider_connections = 1;
                    Err("provider-connection")
                }
                Err(_) => Err("sentinel-accept"),
            }
        }
        result = startup => result,
    };
    let mut tail = None;
    let result = match startup_result {
        Ok((transport, thread)) if scope == Scope::Turn => {
            let (input, mut output) = transport.into_turn_pipes();
            let start = tokio::time::Instant::now();
            let result = synthetic_turn::exchange(
                input,
                &mut output,
                &thread,
                params["developerInstructions"].as_str().unwrap_or_default(),
                &sentinel,
                observation,
            )
            .await;
            observation.turn_elapsed = Some(start.elapsed());
            tail = Some(output);
            result
        }
        other => other.map(drop),
    };
    owner.shutdown().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while process_group_exists(pid) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    observation.group_gone = !process_group_exists(pid);
    if !observation.group_gone {
        return Err("native-owner-cleanup");
    }
    if sentinel.pending_connection().await? {
        observation.provider_connections += 1;
        return Err("provider-connection");
    }
    if result.is_ok() && observation.provider_connections != usize::from(scope == Scope::Turn) {
        return Err("provider-connection");
    }
    if result.is_ok() {
        if let Some(mut output) = tail {
            use tokio::io::AsyncBufReadExt;
            if !matches!(
                tokio::time::timeout_at(deadline, output.fill_buf()).await,
                Ok(Ok([]))
            ) {
                return Err("turn-trailing");
            }
        }
    }
    check_raw_metadata(root, &binary)?;
    result
}

// In particular, a spent packet with a failed root allocation still gets a
// fixed stopped receipt. The synthetic test supplies an error, not a root.
async fn run_batch(dir: &Path, root: std::io::Result<tempfile::TempDir>) -> Result<&'static str> {
    run_scoped_batch(dir, root, Scope::Startup).await
}
async fn run_scoped_batch(
    dir: &Path,
    root: std::io::Result<tempfile::TempDir>,
    scope: Scope,
) -> Result<&'static str> {
    let mut obs = Observation::default();
    let result = match root {
        Ok(root) => {
            let result = live_once(scope, dir, root.path(), &mut obs).await;
            // Never claim cleanup when process ownership could not be settled.
            if !obs.spawned || obs.group_gone {
                obs.roots_removed = root.close().is_ok();
            } else {
                let _ = root.keep();
            }
            result
        }
        Err(_) => Err("private-root"),
    };
    match scope {
        Scope::Startup => write_receipt(dir, result, &obs),
        Scope::Turn => synthetic_turn::receipt(dir, result, &obs),
    }
}

const INIT_FAILURE_PEER: &str = r#"
import json, os, sys, time
mode = sys.argv[1]
if mode == 'unavailable':
    gate = sys.argv[2]
    while os.path.exists(gate):
        time.sleep(0.01)
    sys.exit(0)
line = sys.stdin.readline()
if not line:
    sys.exit(0)
if mode == 'disconnect':
    sys.exit(0)
if mode == 'shape':
    sys.stderr.write('SECRET_STDERR_CANARY\n')
    sys.stderr.flush()
    sys.stdout.write(json.dumps({'id': 1, 'error': {'code': -32600, 'message': 'SECRET_WIRE_FRAME_CANARY'}}) + '\n')
    sys.stdout.flush()
    sys.stdin.read()
    sys.exit(0)
if mode == 'limit':
    sys.stdout.write('x' * 1048577 + '\n')
    sys.stdout.flush()
    sys.stdin.read()
    sys.exit(0)
if mode == 'timeout':
    sys.stdin.read()
    sys.exit(0)
"#;

fn spawn_init_failure_peer(args: &[&str]) -> OwnedProcess {
    let mut command = Command::new("python3");
    command
        .args(["-I", "-B", "-c", INIT_FAILURE_PEER])
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    OwnedProcess::spawn(command).unwrap()
}

#[test]
fn native_parent_reasons_map_every_native_error_discriminant() {
    let cases = [
        (NativeError::Disconnected, "native-initialize-disconnected"),
        (
            NativeError::Authentication,
            "native-initialize-authentication",
        ),
        (NativeError::Shape, "native-initialize-shape"),
        (
            NativeError::UnsupportedRequest,
            "native-initialize-unsupported-request",
        ),
        (NativeError::Limit, "native-initialize-limit"),
        (NativeError::Timeout, "native-initialize-timeout"),
        (NativeError::Stale, "native-initialize-stale"),
        (NativeError::Root, "native-initialize-root"),
        (NativeError::Unavailable, "native-initialize-unavailable"),
    ];
    let mut seen = std::collections::HashSet::new();
    for (error, expected) in cases {
        let actual = native_initialize_reason(error);
        assert_eq!(actual, expected);
        assert_eq!(
            native_startup_reason(error),
            expected.replace("initialize", "startup")
        );
        assert_ne!(actual, "native-initialize");
        assert!(seen.insert(actual), "duplicate reason {actual}");
    }
    assert_eq!(seen.len(), cases.len());
}

#[tokio::test]
async fn scripted_parent_receipt_distinguishes_startup_failures() {
    for (mode, reason, step) in [
        ("init", None, "reply-validated"),
        (
            "init-start-timeout",
            Some("native-startup-timeout"),
            "request-sent",
        ),
        (
            "init-start-overlong",
            Some("native-startup-limit"),
            "request-sent",
        ),
        (
            "init-start-error",
            Some("native-startup-shape"),
            "error-envelope",
        ),
        (
            "init-start-status",
            Some("native-startup-shape"),
            "notification-envelope",
        ),
        (
            "init-start-config-warning",
            Some("native-startup-shape"),
            "notification-envelope",
        ),
        (
            "init-start-notification",
            Some("native-startup-shape"),
            "notification-envelope",
        ),
        (
            "init-start-array",
            Some("native-startup-shape"),
            "frame-received",
        ),
        (
            "init-start-malformed",
            Some("native-startup-shape"),
            "frame-received",
        ),
        (
            "init-start-duplicate",
            Some("native-startup-shape"),
            "frame-received",
        ),
        (
            "init-start-provider",
            Some("native-startup-shape"),
            "reply-decoded",
        ),
        (
            "init-start-preview",
            Some("native-startup-shape"),
            "provider-verified",
        ),
        (
            "init-start-wrong-id",
            Some("native-startup-shape"),
            "root-projected",
        ),
    ] {
        let mut owner = super::parent_startup_transport_tests::peer(mode);
        let transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
        let transaction = crate::taskmaster::codex_parent_startup_test_fixture(7);
        let mut obs = Observation::default();
        let result = run_startup_transport(
            transport,
            Scope::Startup,
            "/fixture/home",
            transaction,
            &mut obs,
        )
        .await
        .map(drop);
        owner.shutdown().await;
        assert_eq!(result.err(), reason, "{mode}");
        obs.roots_removed = true;
        for scope in [Scope::Startup, Scope::Turn] {
            let dir = tempfile::tempdir().unwrap();
            match scope {
                Scope::Startup => write_receipt(dir.path(), result, &obs),
                Scope::Turn => synthetic_turn::receipt(dir.path(), result, &obs),
            }
            .unwrap();
            let raw = bounded_read(&dir.path().join("receipt.json")).unwrap();
            assert!(!std::str::from_utf8(&raw).unwrap().contains("SECRET_"));
            let receipt: Value = serde_json::from_slice(&raw).unwrap();
            assert_eq!(receipt["lastInitializeStep"], "initialized-sent");
            assert!(receipt["initializeElapsedMs"].is_u64());
            assert_eq!(receipt["lastStartupStep"], step, "{mode}");
            let kind = receipt.get("startupNotificationKind");
            if scope == Scope::Turn {
                let expected = match mode {
                    "init-start-config-warning" => json!("config-warning"),
                    "init-start-status" => json!("remote-control-status"),
                    "init-start-notification" => json!("unknown"),
                    _ => Value::Null,
                };
                assert_eq!(kind, Some(&expected), "{mode}");
            } else {
                assert!(kind.is_none());
            }
            assert_eq!(receipt["reason"], json!(reason), "{mode}");
            let elapsed = receipt["startupElapsedMs"].as_u64().unwrap();
            if mode == "init-start-timeout" {
                assert!(elapsed >= 2000);
            }
        }
    }
}

#[tokio::test]
async fn native_parent_initialize_failure_records_fixed_discriminant_receipt() {
    for (mode, expected_reason) in [
        ("disconnect", "native-initialize-disconnected"),
        ("shape", "native-initialize-shape"),
        ("limit", "native-initialize-limit"),
        ("timeout", "native-initialize-timeout"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut owner = spawn_init_failure_peer(&[mode]);
        let transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
        let transaction =
            codex_parent_startup_native_fixture(2, "/fixture/work", Scope::Startup.model());
        let mut obs = Observation {
            initialization: None,
            startup: None,
            attempted: true,
            spawned: true,
            group_gone: true,
            provider_connections: 0,
            roots_removed: true,
            ..Default::default()
        };
        let result = run_startup_transport(
            transport,
            Scope::Startup,
            "/fixture/home",
            transaction,
            &mut obs,
        )
        .await
        .map(drop);
        owner.shutdown().await;
        let outcome = write_receipt(dir.path(), result, &obs).unwrap();
        assert_eq!(outcome, "stopped-unverified", "{mode}");
        let raw = bounded_read(&dir.path().join("receipt.json")).unwrap();
        let text = std::str::from_utf8(&raw).unwrap();
        assert!(!text.contains("SECRET_WIRE_FRAME_CANARY"), "{mode}");
        assert!(!text.contains("SECRET_STDERR_CANARY"), "{mode}");
        let receipt: Value = serde_json::from_slice(&raw).unwrap();
        let elapsed = receipt["initializeElapsedMs"].as_u64().unwrap();
        if mode == "timeout" {
            assert!(elapsed >= 10_000);
        }
        assert_eq!(
            receipt,
            json!({
                "outcome": "stopped-unverified",
                "reason": expected_reason,
                "startupElapsedMs": null,
                "lastStartupStep": null,
                "lastInitializeStep": "request-sent",
                "initializeElapsedMs": elapsed,
                "nativeAttempted": true,
                "nativeSpawned": true,
                "groupGone": true,
                "providerConnections": 0,
                "rawRootsRemoved": true,
                "turnsRequested": 0,
                "childLaunchesRequested": 0
            }),
            "{mode}"
        );
    }
}

#[tokio::test]
async fn native_parent_initialize_unavailable_records_fixed_discriminant_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("exit-gate");
    fs::write(&gate, b"hold").unwrap();
    let mut owner = spawn_init_failure_peer(&["unavailable", gate.to_str().unwrap()]);
    let pid = owner.child.as_ref().unwrap().id().to_string();
    let transport = OwnedParentStartupTransport::take(&mut owner).unwrap();
    fs::remove_file(&gate).unwrap();
    // The peer is a fresh `python3` that must start before it sees the gate is
    // gone; a loaded runner can take longer than 2 s (issue #1240). The loop
    // returns at the first exit, so the larger bound costs nothing when healthy.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut exited = false;
    while tokio::time::Instant::now() < deadline {
        let out = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout);
        if stat.trim().is_empty() || stat.trim().starts_with('Z') {
            exited = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(exited, "peer must exit before initialize send");
    let transaction =
        codex_parent_startup_native_fixture(2, "/fixture/work", Scope::Startup.model());
    let mut obs = Observation {
        initialization: None,
        startup: None,
        attempted: true,
        spawned: true,
        group_gone: true,
        provider_connections: 0,
        roots_removed: true,
        ..Default::default()
    };
    let result = run_startup_transport(
        transport,
        Scope::Startup,
        "/fixture/home",
        transaction,
        &mut obs,
    )
    .await
    .map(drop);
    owner.shutdown().await;
    let outcome = write_receipt(dir.path(), result, &obs).unwrap();
    assert_eq!(outcome, "stopped-unverified");
    let receipt: Value =
        serde_json::from_slice(&bounded_read(&dir.path().join("receipt.json")).unwrap()).unwrap();
    assert_eq!(
        receipt,
        json!({
            "outcome": "stopped-unverified",
            "reason": "native-initialize-unavailable",
            "startupElapsedMs": null,
            "lastStartupStep": null,
            "lastInitializeStep": "started",
            "initializeElapsedMs": receipt["initializeElapsedMs"].as_u64().unwrap(),
            "nativeAttempted": true,
            "nativeSpawned": true,
            "groupGone": true,
            "providerConnections": 0,
            "rawRootsRemoved": true,
            "turnsRequested": 0,
            "childLaunchesRequested": 0
        })
    );
}

#[tokio::test]
async fn native_parent_root_failure_records_stopped_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let outcome = run_batch(dir.path(), Err(std::io::ErrorKind::PermissionDenied.into()))
        .await
        .unwrap();
    assert_eq!(outcome, "stopped-unverified");
    let receipt: Value =
        serde_json::from_slice(&bounded_read(&dir.path().join("receipt.json")).unwrap()).unwrap();
    assert_eq!(
        receipt,
        json!({"startupElapsedMs":null,"lastStartupStep":null,"initializeElapsedMs":null,"lastInitializeStep":null,"outcome":"stopped-unverified","reason":"private-root","nativeAttempted":false,"nativeSpawned":false,"groupGone":false,"providerConnections":0,"rawRootsRemoved":false,"turnsRequested":0,"childLaunchesRequested":0})
    );
}

#[tokio::test]
#[ignore = "requires separate owner approval of exact packet; one native startup only"]
async fn native_parent_startup_qualification_one_batch() {
    let dir = packet_dir().expect("fixed private packet directory");
    consume(&dir).expect("exact separately approved one-use packet");
    let root = tempfile::Builder::new()
        .prefix("native-startup-")
        .tempdir_in(&dir);
    let outcome = run_batch(&dir, root).await.expect("new sanitized receipt");
    assert_eq!(
        outcome, "observed-unverified-startup",
        "bounded native batch stopped; see sanitized receipt"
    );
}

#[path = "synthetic_turn/mod.rs"]
mod synthetic_turn;
