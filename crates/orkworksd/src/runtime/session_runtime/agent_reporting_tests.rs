//! Which launches tell their agent to report through the sidecar API only.
use super::*;
use crate::runtime::agent_reporting::{install_current_reporters, MARKER};
use crate::session_application::sql_fixture::Fixture;
use crate::test_support::test_app_state_with_workspace;

async fn marker(state: &Arc<AppState>, codex: bool, reporters: &std::path::Path) -> bool {
    let command = harness::CommandSpec {
        program: "true".into(),
        args: Vec::new(),
        cwd: reporters.to_string_lossy().into_owned(),
    };
    let options = PtyCommandEnvOptions {
        is_codex_session: codex,
        terminal_color_mode: None,
        terminal_status_profile: None,
        managed_worktree_root: None,
        reporter_dir: Some(reporters.to_path_buf()),
        fixture_env: Vec::new(),
    };
    let built = build_pty_command_and_env(state, "marker", &command, options)
        .await
        .unwrap();
    let (key, value) = MARKER;
    // Native Codex starts from the second list, so both must agree.
    let listed = built.execution_env.contains(&(key.into(), value.into()));
    assert_eq!(built.cmd.get_env(key).is_some_and(|v| v == value), listed);
    listed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_codex_with_current_reporters_in_a_sqlite_workspace_reports_through_the_api() {
    let sql = Fixture::new("sql-marker", "generic", None).await;
    let json_dir = tempfile::tempdir().unwrap();
    let json = test_app_state_with_workspace(json_dir.path());
    let reporters = tempfile::tempdir().unwrap();

    assert!(!marker(&sql.state, true, reporters.path()).await);
    install_current_reporters(reporters.path());
    assert!(marker(&sql.state, true, reporters.path()).await);
    assert!(!marker(&sql.state, false, reporters.path()).await);
    assert!(!marker(&json, true, reporters.path()).await);
    for name in std::fs::read_dir(reporters.path()).unwrap() {
        std::fs::write(name.unwrap().path(), "older").unwrap();
        assert!(!marker(&sql.state, true, reporters.path()).await);
        install_current_reporters(reporters.path());
    }
}
