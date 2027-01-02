use super::windows_process;
use super::QuotaWindow;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Command;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::NamedPipeServer;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};

const FIXTURE: &str = "runtime::quota::windows_process_tests::fixture";

#[test]
fn fixture() {
    let Some(role) = std::env::var_os("ORKWORKS_QUOTA_FIXTURE") else {
        return;
    };
    if role == "marker" {
        std::fs::write(std::env::var_os("ORKWORKS_QUOTA_MARKER").unwrap(), b"ran").unwrap();
    }
    if role == "roundtrip" {
        use std::io::Write;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        let child = command("idle").spawn().unwrap();
        println!(
            "reply:{}:{}:{}",
            line.trim_end(),
            std::process::id(),
            child.id()
        );
        std::io::stdout().flush().unwrap();
    }
    std::thread::sleep(Duration::from_secs(30));
}

fn command(role: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", FIXTURE, "--nocapture", "--test-threads=1"])
        .env("ORKWORKS_QUOTA_FIXTURE", role);
    command
}

async fn exchange_fixture(
    output: &mut NamedPipeServer,
    input: &mut NamedPipeServer,
) -> Vec<OwnedHandle> {
    input.write_all(b"probe\n").await.unwrap();
    let mut lines = BufReader::new(output).lines();
    while let Some(line) = lines.next_line().await.unwrap() {
        let Some((_, ids)) = line.split_once("reply:probe:") else {
            continue;
        };
        return ids
            .split(':')
            .map(|id| {
                let pid = id.parse::<u32>().unwrap();
                // SAFETY: this fixture just reported its own and its child's PID.
                // Open synchronization-only handles before requesting cleanup.
                let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
                assert!(!handle.is_null());
                // SAFETY: OpenProcess returned a fresh owned handle.
                unsafe { OwnedHandle::from_raw_handle(handle) }
            })
            .collect();
    }
    panic!("fixture exited before replying");
}

fn assert_exited(handles: Vec<OwnedHandle>) {
    assert_eq!(handles.len(), 2);
    for handle in handles {
        // SAFETY: this is a live synchronization handle to a fixture process.
        assert_eq!(
            unsafe { WaitForSingleObject(handle.as_raw_handle(), 2000) },
            WAIT_OBJECT_0
        );
    }
}

#[tokio::test]
async fn exchanges_input_and_output_and_terminates_owned_tree() {
    let mut handles = Vec::new();
    let fixture_dir = tempfile::tempdir().unwrap();
    let wrapper = fixture_dir.path().join("quota fixture.cmd");
    std::fs::write(
        &wrapper,
        format!("@echo off\r\n@\"%ORKWORKS_QUOTA_FIXTURE_EXE%\" --exact {FIXTURE} --nocapture --test-threads=1\r\n"),
    )
    .unwrap();
    let mut wrapper_command = Command::new(wrapper);
    wrapper_command.env_clear();
    windows_process::inherit_windows_environment(&mut wrapper_command);
    wrapper_command
        .env(
            "ORKWORKS_QUOTA_FIXTURE_EXE",
            std::env::current_exe().unwrap(),
        )
        .env("ORKWORKS_QUOTA_FIXTURE", "roundtrip");
    let handles_ref = &mut handles;
    let result = windows_process::exchange(
        wrapper_command,
        Duration::from_secs(5),
        |mut output, mut input| async move {
            *handles_ref = exchange_fixture(&mut output, &mut input).await;
            Some(Vec::<QuotaWindow>::new())
        },
    )
    .await;
    assert_eq!(result, Some(vec![]));
    assert_exited(handles);
}

#[tokio::test]
async fn timeout_terminates_owned_tree() {
    let mut handles = Vec::new();
    let handles_ref = &mut handles;
    let result: Option<Vec<QuotaWindow>> = windows_process::exchange(
        command("roundtrip"),
        Duration::from_secs(3),
        |mut output, mut input| async move {
            *handles_ref = exchange_fixture(&mut output, &mut input).await;
            let mut remaining = Vec::new();
            output.read_to_end(&mut remaining).await.ok()?;
            None
        },
    )
    .await;
    assert_eq!(result, None);
    assert_exited(handles);
}

#[tokio::test]
async fn cancellation_terminates_owned_tree() {
    let (ready, handles) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(windows_process::exchange::<_, _, Vec<QuotaWindow>>(
        command("roundtrip"),
        Duration::from_secs(20),
        |mut output, mut input| async move {
            ready
                .send(exchange_fixture(&mut output, &mut input).await)
                .unwrap();
            let mut remaining = Vec::new();
            output.read_to_end(&mut remaining).await.ok()?;
            None
        },
    ));
    let handles = tokio::time::timeout(Duration::from_secs(5), handles)
        .await
        .unwrap()
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_exited(handles);
}

#[tokio::test]
async fn assignment_failure_does_not_resume_child() {
    let directory = tempfile::tempdir().unwrap();
    let marker = directory.path().join("ran");
    let mut child = command("marker");
    child.env("ORKWORKS_QUOTA_MARKER", &marker);
    let _failure = crate::process_job::fail_assignment_for_test();
    let result: Option<Vec<QuotaWindow>> =
        windows_process::exchange(child, Duration::from_secs(5), |_, _| async {
            panic!("unassigned process must not run the exchange")
        })
        .await;
    assert_eq!(result, None);
    assert!(!marker.exists());
}

#[tokio::test]
#[ignore = "requires an installed, signed-in Codex CLI; read-only allowance request"]
async fn installed_codex_allowance() {
    assert!(crate::runtime::codex_native::read_installed_allowance()
        .await
        .and_then(|observation| observation.windows)
        .is_some());
}

#[tokio::test]
#[ignore = "requires an installed, signed-in Copilot CLI; read-only allowance request"]
async fn installed_copilot_allowance() {
    assert!(crate::runtime::copilot_quota::read_copilot_allowance()
        .await
        .and_then(|observation| observation.windows)
        .is_some());
}
