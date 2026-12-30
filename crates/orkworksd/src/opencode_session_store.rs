//! Read-only native availability for OpenCode exact resume; never creates a store.
use crate::harness::CommandSpec;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::path::{Path, PathBuf};
use std::time::Duration;

const UNVERIFIABLE: &str = "Cannot verify this exact OpenCode conversation. Check the local OpenCode installation and saved session; no replacement was started.";
const MISSING: &str =
    "OpenCode has no saved local conversation for this exact ID; no replacement was started.";

pub(crate) async fn verify_exact(command: &CommandSpec, id: &str) -> Result<(), &'static str> {
    // The native path command cannot attest remote/custom resume semantics.
    if command.args != ["--standalone", "--session", id] {
        return Err(UNVERIFIABLE);
    }
    let path = selected_path(command).await?;
    let id = id.to_owned();
    match tokio::task::spawn_blocking(move || saved_session_at(&path, &id)).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(MISSING),
        _ => Err(UNVERIFIABLE),
    }
}

async fn selected_path(command: &CommandSpec) -> Result<PathBuf, &'static str> {
    let tool =
        crate::harness::detect::probe_installed_tool(&command.program).ok_or(UNVERIFIABLE)?;
    let mut probe =
        crate::harness::detect::discovery_command(&tool.executable, &["debug", "paths", "db"]);
    // Keep store selection local to this probe. Let OpenCode resolve relative
    // overrides and release channels without inheriting inline config or auth.
    for key in [
        "OPENCODE_DB",
        "OPENCODE_BIN_PATH",
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_DIR",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ] {
        if let Some(value) = std::env::var_os(key) {
            probe.env(key, value);
        }
    }
    probe
        .current_dir(&command.cwd)
        .stdin(std::process::Stdio::null());
    let output = crate::probe_process::run(
        &mut probe,
        crate::probe_process::ProbePolicy {
            max_bytes: 8192,
            reject_overflow: true,
            require_success: true,
        },
        Duration::from_secs(3),
    )
    .await
    .map_err(|_| UNVERIFIABLE)?;
    let path = std::str::from_utf8(&output.stdout)
        .map_err(|_| UNVERIFIABLE)?
        .trim();
    if path.chars().any(char::is_control) || !Path::new(path).is_absolute() {
        return Err(UNVERIFIABLE);
    }
    Ok(PathBuf::from(path))
}

fn saved_session_at(path: &Path, id: &str) -> Result<bool, ()> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| ())?;
    db.busy_timeout(Duration::from_millis(100))
        .map_err(|_| ())?;
    let table: Option<String> = db
        .query_row(
            "SELECT type FROM sqlite_master WHERE name = 'session_v2'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|_| ())?;
    if table.as_deref() != Some("table") {
        return Err(());
    }
    let mut columns = db
        .prepare("PRAGMA table_info(session_v2)")
        .map_err(|_| ())?;
    let mut rows = columns.query([]).map_err(|_| ())?;
    let mut indexed_id = false;
    while let Some(row) = rows.next().map_err(|_| ())? {
        indexed_id |= row.get::<_, String>(1).map_err(|_| ())? == "id"
            && row
                .get::<_, String>(2)
                .map_err(|_| ())?
                .eq_ignore_ascii_case("TEXT")
            && row.get::<_, u32>(5).map_err(|_| ())? == 1;
    }
    if !indexed_id {
        return Err(());
    }
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM session_v2 WHERE id = ?1)",
        [id],
        |r| r.get(0),
    )
    .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn exact_identity_requires_the_v2_native_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE session_v2 (id TEXT PRIMARY KEY); CREATE TABLE session (id TEXT PRIMARY KEY); INSERT INTO session_v2 VALUES ('ses_saved'); INSERT INTO session VALUES ('ses_legacy');").unwrap();
        assert_eq!(saved_session_at(&path, "ses_saved"), Ok(true));
        assert_eq!(saved_session_at(&path, "ses_missing"), Ok(false));
        assert_eq!(saved_session_at(&path, "ses_legacy"), Ok(false));
        db.execute("DELETE FROM session_v2 WHERE id = 'ses_saved'", [])
            .unwrap();
        assert_eq!(saved_session_at(&path, "ses_saved"), Ok(false));
    }

    #[test]
    fn unavailable_or_unknown_store_is_not_created_or_claimed_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("absent.db");
        assert_eq!(saved_session_at(&path, "ses_saved"), Err(()));
        assert!(!path.exists());
        std::fs::write(&path, "corrupt database").unwrap();
        assert_eq!(saved_session_at(&path, "ses_saved"), Err(()));
        std::fs::remove_file(&path).unwrap();
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE session (id TEXT PRIMARY KEY)")
            .unwrap();
        assert_eq!(saved_session_at(&path, "ses_saved"), Err(()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn exact_probe_checks_the_selected_store_without_launching_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("opencode-fixture");
        let path = dir.path().join("opencode-fixture.db");
        Connection::open(&path).unwrap().execute_batch("CREATE TABLE session_v2 (id TEXT PRIMARY KEY); INSERT INTO session_v2 VALUES ('ses_saved')").unwrap();
        std::fs::write(&executable, r#"#!/bin/sh
[ "$1" = debug ] && [ "$2" = paths ] && [ "$3" = db ] || exit 80
for key in ORKWORKS_SESSION_ID ORKWORKS_PORT ORKWORKS_REPORT_TOKEN ORKWORKS_PROMPT_HOOK_GENERATION; do
  if printenv "$key" >/dev/null; then exit 81; fi
done
printf '%s\n' "$0.db"
"#).unwrap();
        crate::test_support::make_test_executable(&executable);
        let mut command = CommandSpec {
            program: executable.display().to_string(),
            cwd: dir.path().display().to_string(),
            args: vec![
                "--standalone".into(),
                "--session".into(),
                "ses_saved".into(),
            ],
        };
        assert_eq!(verify_exact(&command, "ses_saved").await, Ok(()));
        command.args[2] = "ses_missing".into();
        assert_eq!(verify_exact(&command, "ses_missing").await, Err(MISSING));
        command.args.push("--server=remote".into());
        assert_eq!(
            verify_exact(&command, "ses_missing").await,
            Err(UNVERIFIABLE)
        );
        std::fs::write(&executable, "#!/bin/sh\nprintf ':memory:\\n'\n").unwrap();
        command.args.pop();
        assert_eq!(
            verify_exact(&command, "ses_missing").await,
            Err(UNVERIFIABLE)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn path_probe_keeps_custom_paths_without_parent_secrets() {
        const CHILD: &str = "ORKWORKS_OPENCODE_PATH_TEST";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            let mut command = CommandSpec {
                program: root.join("opencode").display().to_string(),
                cwd: root.display().to_string(),
                args: vec![
                    "--standalone".into(),
                    "--session".into(),
                    "ses_selected".into(),
                ],
            };
            assert_eq!(verify_exact(&command, "ses_selected").await, Ok(()));
            command.args[2] = "ses_default".into();
            assert_eq!(verify_exact(&command, "ses_default").await, Err(MISSING));
            std::fs::write(root.join("reject"), "").unwrap();
            assert_eq!(
                verify_exact(&command, "ses_default").await,
                Err(UNVERIFIABLE)
            );
            return;
        }

        // Isolate the parent environment without mutating the parallel test runner.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = root.join("custom data");
        std::fs::create_dir(&data).unwrap();
        for (path, id) in [
            (data.join("relative.db"), "ses_selected"),
            (root.join("default.db"), "ses_default"),
        ] {
            let db = Connection::open(path).unwrap();
            db.execute("CREATE TABLE session_v2 (id TEXT PRIMARY KEY)", [])
                .unwrap();
            db.execute("INSERT INTO session_v2 VALUES (?1)", [id])
                .unwrap();
        }
        let executable = root.join("opencode");
        std::fs::write(&executable, r#"#!/bin/sh
echo "$*" >> calls
[ "$*" = "debug paths db" ] && [ ! -e reject ] || exit 1
for key in GH_TOKEN OPENAI_API_KEY AWS_SECRET_ACCESS_KEY UNKNOWN_SECRET NODE_OPTIONS ORKWORKS_REPORT_TOKEN OPENCODE_CONFIG_CONTENT OPENCODE_SERVER_PASSWORD; do
  if /usr/bin/printenv "$key" >/dev/null; then exit 2; fi
done
[ "$OPENCODE_CONFIG" = "$HOME/custom.json" ] && [ "$OPENCODE_CONFIG_DIR" = "$HOME/config" ] || exit 3
[ "$XDG_CONFIG_HOME" = "$HOME/xdg" ] || exit 4
[ "$OPENCODE_BIN_PATH" = "$HOME/custom bin" ] || exit 5
[ "$XDG_CACHE_HOME" = "$HOME/cache" ] && [ "$XDG_STATE_HOME" = "$HOME/state" ] || exit 6
if [ -n "$OPENCODE_DB" ] && [ -n "$XDG_DATA_HOME" ]; then
  printf '%s/%s\n' "$XDG_DATA_HOME" "$OPENCODE_DB"
else
  printf '%s/default.db\n' "$HOME"
fi
"#).unwrap();
        crate::test_support::make_test_executable(&executable);
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "opencode_session_store::tests::path_probe_keeps_custom_paths_without_parent_secrets", "--nocapture"])
            .env_clear()
            .env(CHILD, &root)
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &root)
            .env("OPENCODE_DB", "relative.db")
            .env("OPENCODE_BIN_PATH", root.join("custom bin"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("OPENCODE_CONFIG", root.join("custom.json"))
            .env("OPENCODE_CONFIG_DIR", root.join("config"))
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .env("XDG_DATA_HOME", data)
            .envs(["GH_TOKEN", "OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY", "UNKNOWN_SECRET",
                   "NODE_OPTIONS", "ORKWORKS_REPORT_TOKEN", "OPENCODE_CONFIG_CONTENT",
                   "OPENCODE_SERVER_PASSWORD"].map(|key| (key, "synthetic")))
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(root.join("calls")).unwrap(),
            "debug paths db\n".repeat(3)
        );
    }

    #[test]
    fn wal_availability_preserves_native_conversation_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native.db");
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE session_v2 (id TEXT PRIMARY KEY); INSERT INTO session_v2 VALUES ('ses_wal');").unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(saved_session_at(&path, "ses_wal"), Ok(true));
        assert_eq!(before, std::fs::read(&path).unwrap());
        let count: u32 = writer
            .query_row("SELECT count(*) FROM session_v2", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }
}
