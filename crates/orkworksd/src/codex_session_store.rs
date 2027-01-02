use rusqlite::{Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::time::Instant;

#[derive(Clone)]
struct RefreshGeneration {
    number: u64,
    epoch: Arc<()>,
}
impl Default for RefreshGeneration {
    fn default() -> Self {
        Self {
            number: 0,
            epoch: Arc::new(()),
        }
    }
}
#[derive(Clone)]
pub(crate) struct LabelRefreshToken {
    epoch: Arc<()>,
}
impl LabelRefreshToken {
    pub(crate) fn is_current(&self, id: &str) -> bool {
        LABEL_REFRESH_GENERATIONS
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(&current.epoch, &self.epoch))
    }
}
static LABEL_REFRESH_GENERATIONS: LazyLock<
    Mutex<std::collections::HashMap<String, RefreshGeneration>>,
> = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
struct LabelRefreshWindow {
    native_session_id: String,
    started_at: Instant,
    deferred: bool,
}

pub(crate) enum LabelRefreshSchedule {
    Immediate(u64),
    Deferred(DeferredLabelRefresh),
}

pub(crate) struct DeferredLabelRefresh {
    pub(crate) not_before: Instant,
    token: LabelRefreshToken,
}

static LABEL_REFRESH_RESERVATIONS: LazyLock<
    Mutex<std::collections::HashMap<String, LabelRefreshWindow>>,
> = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
static LABEL_REFRESH_GATES: LazyLock<Mutex<std::collections::HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
#[derive(Clone)]
struct BlockedNativeLabelRefresh {
    native_session_id: String,
}
static BLOCKED_NATIVE_LABEL_IDS: LazyLock<
    Mutex<std::collections::HashMap<String, BlockedNativeLabelRefresh>>,
> = LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

pub(crate) fn invalidate_label_refresh_generation(session_id: &str) {
    let gate = label_refresh_gate(session_id);
    let _gate = gate.lock().unwrap();
    let mut generations = LABEL_REFRESH_GENERATIONS.lock().unwrap();
    let generation = generations.entry(session_id.to_owned()).or_default();
    generation.number = generation.number.saturating_add(1);
    generation.epoch = Arc::new(());
    drop(generations);
    LABEL_REFRESH_RESERVATIONS
        .lock()
        .unwrap()
        .remove(session_id);
}

pub(crate) fn clear_label_refresh_generation(session_id: &str) {
    let gate = label_refresh_gate(session_id);
    let _gate = gate.lock().unwrap();
    LABEL_REFRESH_GENERATIONS.lock().unwrap().remove(session_id);
    LABEL_REFRESH_RESERVATIONS
        .lock()
        .unwrap()
        .remove(session_id);
}

/// Serializes an identity-checked refresh reservation with label persistence.
/// The operation can hold the workspace lock while invoking `reserve`, so the
/// persisted identity cannot change between validation and generation advance.
/// A delayed claim has to present its original generation and pass the same
/// admission checks as a new report.
pub(crate) fn with_label_refresh_reservation<T>(
    session_id: &str,
    native_session_id: &str,
    minimum_interval: Duration,
    deferred: Option<&DeferredLabelRefresh>,
    operation: impl FnOnce(&mut dyn FnMut() -> Option<LabelRefreshSchedule>) -> Option<T>,
) -> Option<T> {
    let gate = label_refresh_gate(session_id);
    let _gate = gate.lock().unwrap();
    if deferred
        .is_some_and(|job| Instant::now() < job.not_before || !job.token.is_current(session_id))
    {
        return None;
    }
    let mut reserve = || {
        reserve_label_refresh_at(
            session_id,
            native_session_id,
            Instant::now(),
            minimum_interval,
            deferred.is_none(),
        )
    };
    operation(&mut reserve)
}

fn current_label_refresh_token(id: &str) -> Option<LabelRefreshToken> {
    let generations = LABEL_REFRESH_GENERATIONS.lock().unwrap();
    Some(LabelRefreshToken {
        epoch: generations.get(id)?.epoch.clone(),
    })
}

fn reserve_label_refresh_at(
    session_id: &str,
    native_session_id: &str,
    now: Instant,
    minimum_interval: Duration,
    retain_deferred: bool,
) -> Option<LabelRefreshSchedule> {
    let mut reservations = LABEL_REFRESH_RESERVATIONS.lock().unwrap();
    if let Some(window) = reservations.get_mut(session_id).filter(|window| {
        window.native_session_id == native_session_id
            && now.saturating_duration_since(window.started_at) < minimum_interval
    }) {
        if !retain_deferred || window.deferred {
            return None;
        }
        let token = current_label_refresh_token(session_id)?;
        window.deferred = true;
        // Reserving the delayed slot does not invalidate the immediate refresh.
        return Some(LabelRefreshSchedule::Deferred(DeferredLabelRefresh {
            not_before: window.started_at + minimum_interval,
            token,
        }));
    }
    reservations.insert(
        session_id.to_owned(),
        LabelRefreshWindow {
            native_session_id: native_session_id.to_owned(),
            started_at: now,
            deferred: false,
        },
    );
    let mut generations = LABEL_REFRESH_GENERATIONS.lock().unwrap();
    let generation = generations.entry(session_id.to_owned()).or_default();
    generation.number = generation.number.saturating_add(1);
    generation.epoch = Arc::new(());
    Some(LabelRefreshSchedule::Immediate(generation.number))
}

#[cfg(test)]
fn try_reserve_label_refresh_generation_at(
    session_id: &str,
    native_session_id: &str,
    now: Instant,
    minimum_interval: Duration,
) -> Option<u64> {
    let gate = label_refresh_gate(session_id);
    let _gate = gate.lock().unwrap();
    let LabelRefreshSchedule::Immediate(epoch) =
        reserve_label_refresh_at(session_id, native_session_id, now, minimum_interval, false)?
    else {
        return None;
    };
    Some(epoch)
}

pub(crate) fn block_native_label_refresh(session_id: &str, native_session_id: &str) {
    BLOCKED_NATIVE_LABEL_IDS.lock().unwrap().insert(
        session_id.to_owned(),
        BlockedNativeLabelRefresh {
            native_session_id: native_session_id.to_owned(),
        },
    );
}

pub(crate) fn clear_native_label_refresh_block(session_id: &str) {
    BLOCKED_NATIVE_LABEL_IDS.lock().unwrap().remove(session_id);
}

pub(crate) fn native_label_refresh_is_blocked(session_id: &str, native_session_id: &str) -> bool {
    BLOCKED_NATIVE_LABEL_IDS
        .lock()
        .unwrap()
        .get(session_id)
        .is_some_and(|blocked| blocked.native_session_id == native_session_id)
}

pub(crate) fn native_identity_reset_is_authorized(
    session_id: &str,
    native_session_id: &str,
) -> bool {
    let blocked = BLOCKED_NATIVE_LABEL_IDS.lock().unwrap();
    let Some(blocked) = blocked.get(session_id) else {
        return false;
    };
    blocked.native_session_id == native_session_id
}

pub(crate) fn accept_native_label_identity(session_id: &str, native_session_id: &str) -> bool {
    let mut blocked = BLOCKED_NATIVE_LABEL_IDS.lock().unwrap();
    match blocked.get(session_id) {
        Some(previous) if previous.native_session_id == native_session_id => false,
        Some(_) => {
            blocked.remove(session_id);
            true
        }
        None => true,
    }
}

fn label_refresh_gate(session_id: &str) -> Arc<Mutex<()>> {
    LABEL_REFRESH_GATES
        .lock()
        .unwrap()
        .entry(session_id.to_owned())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

pub(crate) fn with_label_refresh_generation<T>(
    session_id: &str,
    expected_generation: u64,
    operation: impl FnOnce() -> T,
) -> Option<T> {
    let gate = label_refresh_gate(session_id);
    let _gate = gate.lock().unwrap();
    let matches = LABEL_REFRESH_GENERATIONS
        .lock()
        .unwrap()
        .get(session_id)
        .map(|value| value.number)
        .unwrap_or(0)
        == expected_generation;
    matches.then(operation)
}

/// For a caller that already holds application guards, which the gate above must
/// never be waited for under.
pub(crate) fn label_refresh_generation_is(session_id: &str, expected_generation: u64) -> bool {
    let generations = LABEL_REFRESH_GENERATIONS.lock().unwrap();
    let current = generations.get(session_id).map(|value| value.number);
    current.unwrap_or(0) == expected_generation
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CodexLabelField {
    Name,
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CodexLabelCandidate {
    pub(crate) text: String,
    pub(crate) field: CodexLabelField,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodexStoreError {
    Unavailable,
}

pub(crate) fn lookup_label_candidate(
    native_session_id: &str,
) -> Result<Option<CodexLabelCandidate>, CodexStoreError> {
    let path = codex_store_path().ok_or(CodexStoreError::Unavailable)?;
    lookup_label_candidate_at(&path, native_session_id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavedSessionProbe {
    Found,
    Missing,
    Unavailable,
}

pub(crate) fn probe_saved_session(native_session_id: &str) -> SavedSessionProbe {
    let Some(path) = codex_store_path() else {
        return SavedSessionProbe::Unavailable;
    };
    probe_saved_session_at(&path, native_session_id)
}

pub(crate) fn probe_saved_session_at(path: &Path, native_session_id: &str) -> SavedSessionProbe {
    if native_session_id.is_empty() {
        return SavedSessionProbe::Missing;
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return SavedSessionProbe::Unavailable,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return if std::fs::symlink_metadata(path).is_ok() {
                SavedSessionProbe::Unavailable
            } else {
                SavedSessionProbe::Missing
            };
        }
        Err(_) => return SavedSessionProbe::Unavailable,
    }
    let Ok(connection) =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return SavedSessionProbe::Unavailable;
    };
    if connection.busy_timeout(Duration::from_millis(100)).is_err() {
        return SavedSessionProbe::Unavailable;
    }
    let rollout_path = match connection
        .query_row(
            "SELECT rollout_path FROM threads WHERE id = ?1 LIMIT 1",
            [native_session_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
    {
        Ok(value) => value.flatten(),
        Err(_) => return SavedSessionProbe::Unavailable,
    };
    let Some(rollout_path) = rollout_path.filter(|p| !p.is_empty()) else {
        return SavedSessionProbe::Missing;
    };
    match std::fs::metadata(&rollout_path) {
        Ok(meta) if meta.is_file() => SavedSessionProbe::Found,
        Ok(_) => SavedSessionProbe::Missing,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => SavedSessionProbe::Missing,
        Err(_) => SavedSessionProbe::Unavailable,
    }
}

pub(crate) fn has_saved_session(native_session_id: &str) -> bool {
    let Some(path) = codex_store_path() else {
        return false;
    };
    is_saved_thread_at(&path, native_session_id)
}

#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_SAVED_SESSIONS: std::cell::RefCell<Option<Box<dyn FnMut(&[String])>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) fn saved_sessions(native_session_ids: &[String]) -> std::collections::HashSet<String> {
    if native_session_ids.is_empty() {
        return std::collections::HashSet::new();
    }
    #[cfg(test)]
    BEFORE_SAVED_SESSIONS.with(|hook| {
        if let Some(callback) = hook.borrow_mut().as_mut() {
            callback(native_session_ids);
        }
    });
    let Some(path) = codex_store_path() else {
        return std::collections::HashSet::new();
    };
    saved_sessions_at(&path, native_session_ids)
}

fn saved_sessions_at(
    path: &Path,
    native_session_ids: &[String],
) -> std::collections::HashSet<String> {
    if native_session_ids.is_empty() {
        return std::collections::HashSet::new();
    }
    let Ok(connection) =
        Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return std::collections::HashSet::new();
    };
    if connection.busy_timeout(Duration::from_millis(100)).is_err() {
        return std::collections::HashSet::new();
    }
    let mut saved = std::collections::HashSet::new();
    for chunk in native_session_ids.chunks(500) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT id, rollout_path FROM threads WHERE id IN ({placeholders})");
        let Ok(mut statement) = connection.prepare(&sql) else {
            return std::collections::HashSet::new();
        };
        let Ok(rows) = statement.query_map(rusqlite::params_from_iter(chunk), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        }) else {
            return std::collections::HashSet::new();
        };
        for row in rows {
            let Ok((native_session_id, rollout_path)) = row else {
                return std::collections::HashSet::new();
            };
            if rollout_path.is_some_and(|path| Path::new(&path).is_file()) {
                saved.insert(native_session_id);
            }
        }
    }
    saved
}

fn is_saved_thread_at(path: &Path, native_session_id: &str) -> bool {
    probe_saved_session_at(path, native_session_id) == SavedSessionProbe::Found
}

fn lookup_label_candidate_at(
    path: &Path,
    native_session_id: &str,
) -> Result<Option<CodexLabelCandidate>, CodexStoreError> {
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| CodexStoreError::Unavailable)?;
    connection
        .busy_timeout(Duration::from_millis(100))
        .map_err(|_| CodexStoreError::Unavailable)?;

    let has_name_column = {
        let mut statement = connection
            .prepare("PRAGMA table_info(threads)")
            .map_err(|_| CodexStoreError::Unavailable)?;
        let mut rows = statement
            .query([])
            .map_err(|_| CodexStoreError::Unavailable)?;
        let mut found = false;
        while let Some(row) = rows.next().map_err(|_| CodexStoreError::Unavailable)? {
            found |= row
                .get::<_, String>(1)
                .map_err(|_| CodexStoreError::Unavailable)?
                == "name";
        }
        found
    };

    let row = if has_name_column {
        connection
            .query_row(
                "SELECT name, title FROM threads WHERE id = ?1 LIMIT 1",
                [native_session_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| CodexStoreError::Unavailable)?
    } else {
        connection
            .query_row(
                "SELECT title FROM threads WHERE id = ?1 LIMIT 1",
                [native_session_id],
                |row| Ok((None, row.get::<_, Option<String>>(0)?)),
            )
            .optional()
            .map_err(|_| CodexStoreError::Unavailable)?
    };

    let Some((name, title)) = row else {
        return Ok(None);
    };

    if let Some(text) = normalize_label(name) {
        return Ok(Some(CodexLabelCandidate {
            text,
            field: CodexLabelField::Name,
        }));
    }
    Ok(normalize_label(title).map(|text| CodexLabelCandidate {
        text,
        field: CodexLabelField::Title,
    }))
}

fn codex_store_path_with(
    codex_home: Option<std::ffi::OsString>,
    user_home: Option<PathBuf>,
) -> Option<PathBuf> {
    let home = codex_home
        .map(PathBuf::from)
        .or_else(|| user_home.map(|path| path.join(".codex")))?;
    Some(home.join("state_5.sqlite"))
}

fn codex_store_path() -> Option<PathBuf> {
    // On Windows `dirs::home_dir()` ignores `HOME`. Only an isolated test
    // child can supply a synthetic Codex home; other tests must never read
    // the real user's `~/.codex/state_5.sqlite` or ambient `CODEX_HOME`.
    #[cfg(test)]
    let (codex_home, user_home) = (
        None,
        crate::test_support::isolated_git_fixture::installation_home().map(Path::to_path_buf),
    );
    #[cfg(not(test))]
    let (codex_home, user_home) = (std::env::var_os("CODEX_HOME"), dirs::home_dir());
    codex_store_path_with(codex_home, user_home)
}

fn normalize_label(value: Option<String>) -> Option<String> {
    let value = value?;
    if value.chars().any(char::is_control) {
        return None;
    }
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded: String = normalized.chars().take(100).collect();
    (!bounded.is_empty()).then_some(bounded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn fixture() -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    name TEXT,
                    title TEXT
                );",
            )
            .unwrap();
        file
    }

    #[test]
    fn prefers_saved_name_over_generated_title() {
        let file = fixture();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, name, title) VALUES (?1, ?2, ?3)",
                ("native-1", "Saved session name", "Generated title"),
            )
            .unwrap();

        assert_eq!(
            lookup_label_candidate_at(file.path(), "native-1").unwrap(),
            Some(CodexLabelCandidate {
                text: "Saved session name".into(),
                field: CodexLabelField::Name,
            })
        );
    }

    #[test]
    fn falls_back_to_title_when_name_is_blank() {
        let file = fixture();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, name, title) VALUES (?1, ?2, ?3)",
                ("native-2", "  ", "Generated title"),
            )
            .unwrap();

        assert_eq!(
            lookup_label_candidate_at(file.path(), "native-2").unwrap(),
            Some(CodexLabelCandidate {
                text: "Generated title".into(),
                field: CodexLabelField::Title,
            })
        );
    }

    #[test]
    fn does_not_match_a_different_native_session_id() {
        let file = fixture();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, name, title) VALUES (?1, ?2, ?3)",
                ("native-3", "Other session", "Other title"),
            )
            .unwrap();

        assert_eq!(
            lookup_label_candidate_at(file.path(), "native-4").unwrap(),
            None
        );
    }

    #[test]
    fn saved_thread_requires_a_matching_row_and_existing_rollout_file() {
        let file = fixture();
        let rollout = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute_batch("ALTER TABLE threads ADD COLUMN rollout_path TEXT;")
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-saved", rollout.path().to_string_lossy().as_ref()),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-no-rollout", "/missing/rollout.jsonl"),
            )
            .unwrap();
        drop(connection);

        assert!(is_saved_thread_at(file.path(), "native-saved"));
        assert!(!is_saved_thread_at(file.path(), "native-missing"));
        assert!(!is_saved_thread_at(file.path(), "native-no-rollout"));

        std::fs::remove_file(rollout.path()).unwrap();
        assert!(!is_saved_thread_at(file.path(), "native-saved"));
    }

    #[test]
    fn probe_saved_session_distinguishes_found_missing_and_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().join("state_5.sqlite");
        let rollout = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(&store_path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    rollout_path TEXT
                );",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-saved", rollout.path().to_string_lossy().as_ref()),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-no-rollout", "/missing/rollout.jsonl"),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, NULL)",
                ("native-null-rollout",),
            )
            .unwrap();
        drop(connection);

        assert_eq!(
            probe_saved_session_at(&store_path, "native-saved"),
            SavedSessionProbe::Found
        );
        assert_eq!(
            probe_saved_session_at(&store_path, "native-missing"),
            SavedSessionProbe::Missing
        );
        assert_eq!(
            probe_saved_session_at(&store_path, "native-no-rollout"),
            SavedSessionProbe::Missing
        );
        assert_eq!(
            probe_saved_session_at(&store_path, "native-null-rollout"),
            SavedSessionProbe::Missing
        );
        assert_eq!(
            probe_saved_session_at(&store_path, ""),
            SavedSessionProbe::Missing
        );

        std::fs::remove_file(rollout.path()).unwrap();
        assert_eq!(
            probe_saved_session_at(&store_path, "native-saved"),
            SavedSessionProbe::Missing
        );

        let absent_store = dir.path().join("does_not_exist.sqlite");
        assert_eq!(
            probe_saved_session_at(&absent_store, "native-saved"),
            SavedSessionProbe::Missing
        );

        let corrupt_store = dir.path().join("corrupt.sqlite");
        std::fs::write(&corrupt_store, b"not a sqlite database").unwrap();
        assert_eq!(
            probe_saved_session_at(&corrupt_store, "native-saved"),
            SavedSessionProbe::Unavailable
        );

        let wrong_schema = dir.path().join("wrong_schema.sqlite");
        let wrong_conn = Connection::open(&wrong_schema).unwrap();
        wrong_conn
            .execute("CREATE TABLE unrelated (id TEXT)", [])
            .unwrap();
        drop(wrong_conn);
        assert_eq!(
            probe_saved_session_at(&wrong_schema, "native-saved"),
            SavedSessionProbe::Unavailable
        );

        assert_eq!(
            probe_saved_session_at(dir.path(), "native-saved"),
            SavedSessionProbe::Unavailable
        );

        #[cfg(unix)]
        {
            let dangling = dir.path().join("dangling.sqlite");
            std::os::unix::fs::symlink(dir.path().join("missing-target.sqlite"), &dangling)
                .unwrap();
            assert_eq!(
                probe_saved_session_at(&dangling, "native-saved"),
                SavedSessionProbe::Unavailable
            );
        }
    }

    #[test]
    fn saved_sessions_batches_ids_on_one_read_connection() {
        let file = fixture();
        let rollout = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute_batch("ALTER TABLE threads ADD COLUMN rollout_path TEXT;")
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-saved", rollout.path().to_string_lossy().as_ref()),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, rollout_path) VALUES (?1, ?2)",
                ("native-no-rollout", "/missing/rollout.jsonl"),
            )
            .unwrap();
        drop(connection);

        let saved = saved_sessions_at(
            file.path(),
            &[
                "native-saved".into(),
                "native-missing".into(),
                "native-no-rollout".into(),
            ],
        );

        assert_eq!(
            saved,
            std::collections::HashSet::from(["native-saved".into()])
        );
    }

    #[test]
    fn rejects_control_text_and_bounds_display_text() {
        let file = fixture();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, name, title) VALUES (?1, ?2, ?3)",
                ("native-5", "has\ncontrol", "unused"),
            )
            .unwrap();
        assert_eq!(
            lookup_label_candidate_at(file.path(), "native-5").unwrap(),
            Some(CodexLabelCandidate {
                text: "unused".into(),
                field: CodexLabelField::Title,
            })
        );

        connection
            .execute(
                "UPDATE threads SET name = NULL, title = ?2 WHERE id = ?1",
                ("native-5", "x".repeat(200)),
            )
            .unwrap();
        let candidate = lookup_label_candidate_at(file.path(), "native-5")
            .unwrap()
            .unwrap();
        assert_eq!(candidate.field, CodexLabelField::Title);
        assert_eq!(candidate.text.chars().count(), 100);
    }

    #[test]
    fn unsupported_schema_is_reported_as_unavailable() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute("CREATE TABLE not_threads (id TEXT)", [])
            .unwrap();

        assert!(matches!(
            lookup_label_candidate_at(file.path(), "native-6"),
            Err(CodexStoreError::Unavailable)
        ));
    }

    #[test]
    fn reads_title_when_the_optional_name_column_is_absent() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let connection = Connection::open(file.path()).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    title TEXT
                );
                INSERT INTO threads (id, title) VALUES ('native-title-only', 'Title only');",
            )
            .unwrap();

        assert_eq!(
            lookup_label_candidate_at(file.path(), "native-title-only").unwrap(),
            Some(CodexLabelCandidate {
                text: "Title only".into(),
                field: CodexLabelField::Title,
            })
        );
    }

    #[test]
    fn reset_blocks_the_previous_native_identity_until_a_new_one_arrives() {
        let session_id = "native-label-reset-block-test";
        let old_native_id = "old-native-id";
        let new_native_id = "new-native-id";
        clear_native_label_refresh_block(session_id);

        block_native_label_refresh(session_id, old_native_id);
        assert!(native_label_refresh_is_blocked(session_id, old_native_id));
        assert!(!accept_native_label_identity(session_id, old_native_id));
        assert!(accept_native_label_identity(session_id, new_native_id));
        assert!(!native_label_refresh_is_blocked(session_id, old_native_id));
        clear_native_label_refresh_block(session_id);
    }

    #[test]
    fn reset_authorization_requires_the_recorded_native_identity() {
        let session_id = "native-label-reset-process-test";
        clear_native_label_refresh_block(session_id);
        block_native_label_refresh(session_id, "old-native-id");

        assert!(native_identity_reset_is_authorized(
            session_id,
            "old-native-id"
        ));
        assert!(!native_identity_reset_is_authorized(
            session_id,
            "different-old-id"
        ));
        assert!(!native_identity_reset_is_authorized(
            "other-session",
            "old-native-id"
        ));

        clear_native_label_refresh_block(session_id);
    }

    #[test]
    fn label_refresh_reservations_throttle_retries_per_native_identity() {
        let session_id = "native-label-refresh-throttle-test";
        clear_label_refresh_generation(session_id);
        let start = Instant::now();
        let cooldown = Duration::from_secs(5);

        assert_eq!(
            try_reserve_label_refresh_generation_at(session_id, "thread-a", start, cooldown),
            Some(1)
        );
        assert_eq!(
            try_reserve_label_refresh_generation_at(
                session_id,
                "thread-a",
                start + Duration::from_secs(4),
                cooldown,
            ),
            None
        );
        assert_eq!(
            try_reserve_label_refresh_generation_at(
                session_id,
                "thread-a",
                start + cooldown,
                cooldown,
            ),
            Some(2)
        );
        assert_eq!(
            try_reserve_label_refresh_generation_at(
                session_id,
                "thread-b",
                start + cooldown,
                cooldown,
            ),
            Some(3)
        );

        clear_label_refresh_generation(session_id);
    }

    #[test]
    fn stale_identity_cannot_advance_label_refresh_generation() {
        let session_id = "native-label-refresh-stale-identity-test";
        clear_label_refresh_generation(session_id);

        let stale_reservation = with_label_refresh_reservation(
            session_id,
            "old-thread",
            Duration::from_secs(5),
            None,
            |reserve| {
                let current_native_id = "new-thread";
                (current_native_id == "old-thread").then(reserve).flatten()
            },
        );
        assert!(stale_reservation.is_none());

        let current_reservation = with_label_refresh_reservation(
            session_id,
            "new-thread",
            Duration::from_secs(5),
            None,
            |reserve| reserve(),
        );
        assert!(matches!(
            current_reservation,
            Some(LabelRefreshSchedule::Immediate(1))
        ));
        clear_label_refresh_generation(session_id);
    }

    #[test]
    fn codex_store_path_with_prefers_codex_home_over_user_home() {
        let custom_codex = PathBuf::from("synthetic-codex-home");
        let user_home = PathBuf::from("synthetic-user-home");

        assert_eq!(
            codex_store_path_with(
                Some(custom_codex.clone().into_os_string()),
                Some(user_home.clone()),
            ),
            Some(custom_codex.join("state_5.sqlite"))
        );
        assert_eq!(
            codex_store_path_with(None, Some(user_home.clone())),
            Some(user_home.join(".codex").join("state_5.sqlite"))
        );
        assert_eq!(codex_store_path_with(None, None), None);
    }

    #[test]
    fn codex_store_path_is_absent_in_unbound_tests_and_never_reads_user_profile() {
        assert_eq!(codex_store_path(), None);
        assert_eq!(
            probe_saved_session("native-unbound"),
            SavedSessionProbe::Unavailable
        );
        assert!(!has_saved_session("native-unbound"));
        assert!(saved_sessions(&["native-unbound".into()]).is_empty());
        assert_eq!(
            lookup_label_candidate("native-unbound"),
            Err(CodexStoreError::Unavailable)
        );
    }

    #[tokio::test]
    async fn codex_store_path_uses_bound_isolated_fixture_home_without_native_profile() {
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "codex_session_store::tests::codex_store_path_uses_bound_isolated_fixture_home_without_native_profile",
            "orkworks-codex-store-home-",
            "codex_session_store.rs",
        )
        .await
        else {
            return;
        };

        // Even inside an isolated child whose HOME is synthetic, native profile
        // lookup stays disabled until the child explicitly binds its synthetic root.
        assert_eq!(codex_store_path(), None);

        crate::test_support::isolated_git_fixture::bind_installation_home(&home);
        let expected_store = home.join(".codex").join("state_5.sqlite");
        assert_eq!(
            codex_store_path().as_deref(),
            Some(expected_store.as_path())
        );

        // Missing synthetic store file reports Missing / false / empty / Unavailable.
        assert_eq!(
            probe_saved_session("native-isolated"),
            SavedSessionProbe::Missing
        );
        assert!(!has_saved_session("native-isolated"));
        assert!(saved_sessions(&["native-isolated".into()]).is_empty());
        assert_eq!(
            lookup_label_candidate("native-isolated"),
            Err(CodexStoreError::Unavailable)
        );

        std::fs::create_dir_all(expected_store.parent().unwrap()).unwrap();
        let rollout = home.join("rollout.jsonl");
        std::fs::write(&rollout, "{}\n").unwrap();
        let connection = Connection::open(&expected_store).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE threads (
                    id TEXT PRIMARY KEY,
                    name TEXT,
                    title TEXT,
                    rollout_path TEXT
                );",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO threads (id, name, title, rollout_path) VALUES (?1, ?2, ?3, ?4)",
                (
                    "native-isolated",
                    "Isolated session",
                    "Fallback title",
                    rollout.to_string_lossy().as_ref(),
                ),
            )
            .unwrap();
        drop(connection);

        assert_eq!(
            probe_saved_session("native-isolated"),
            SavedSessionProbe::Found
        );
        assert!(has_saved_session("native-isolated"));
        assert_eq!(
            saved_sessions(&["native-isolated".into(), "native-absent".into()]),
            std::collections::HashSet::from(["native-isolated".into()])
        );
        assert_eq!(
            lookup_label_candidate("native-isolated").unwrap(),
            Some(CodexLabelCandidate {
                text: "Isolated session".into(),
                field: CodexLabelField::Name,
            })
        );

        // Negative controls: absent thread and deleted rollout file.
        assert_eq!(
            probe_saved_session("native-absent"),
            SavedSessionProbe::Missing
        );
        assert!(!has_saved_session("native-absent"));
        assert_eq!(lookup_label_candidate("native-absent").unwrap(), None);

        std::fs::remove_file(&rollout).unwrap();
        assert_eq!(
            probe_saved_session("native-isolated"),
            SavedSessionProbe::Missing
        );
        assert!(!has_saved_session("native-isolated"));
        assert!(saved_sessions(&["native-isolated".into()]).is_empty());
    }
}

/// Called under short application guards: never wait for the legacy gate, whose
/// JSON owner takes that gate before acquiring the workspace/session locks.
pub(crate) fn try_reserve_native_label_refresh(id: &str, root: &str) -> Option<LabelRefreshToken> {
    let gate = label_refresh_gate(id);
    let _guard = gate.try_lock().ok()?;
    reserve_label_refresh_at(
        id,
        root,
        Instant::from_std(std::time::Instant::now()),
        Duration::from_secs(5),
        false,
    )?;
    current_label_refresh_token(id)
}

#[cfg(test)]
pub(crate) fn test_lookup_label_candidate_at(
    path: &Path,
    root: &str,
) -> Result<Option<CodexLabelCandidate>, CodexStoreError> {
    lookup_label_candidate_at(path, root)
}

#[cfg(test)]
mod sql_refresh_tests {
    use super::*;
    #[test]
    fn sql_label_refresh_epoch_rejects_exhaustion_and_recreated_generations() {
        let id = "sql-label-exhaustion";
        clear_label_refresh_generation(id);
        let old = try_reserve_native_label_refresh(id, "root-one").unwrap();
        LABEL_REFRESH_GENERATIONS
            .lock()
            .unwrap()
            .get_mut(id)
            .unwrap()
            .number = u64::MAX;
        invalidate_label_refresh_generation(id);
        assert!(!old.is_current(id));
        let max = try_reserve_native_label_refresh(id, "root-one").unwrap();
        assert!(max.is_current(id));
        invalidate_label_refresh_generation(id);
        assert!(!max.is_current(id));
        let cleared = try_reserve_native_label_refresh(id, "root-one").unwrap();
        clear_label_refresh_generation(id);
        let new = try_reserve_native_label_refresh(id, "root-one").unwrap();
        assert!(!cleared.is_current(id));
        assert!(new.is_current(id));
        assert!(try_reserve_native_label_refresh(id, "root-one").is_none());
        clear_label_refresh_generation(id);
    }
    #[test]
    fn sql_label_refresh_never_waits_for_a_legacy_gate_under_application_guards() {
        let id = "sql-label-legacy-gate";
        let gate = label_refresh_gate(id);
        let held = gate.lock().unwrap();
        assert!(try_reserve_native_label_refresh(id, "root-one").is_none());
        drop(held);
        assert!(try_reserve_native_label_refresh(id, "root-one").is_some());
        clear_label_refresh_generation(id);
    }
}
