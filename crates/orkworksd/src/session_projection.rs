use crate::capacity_analysis::{CapacityAnalysisCache, CapacityInput, PreparedCapacity};
use crate::git;
use crate::metadata;
#[cfg(test)]
use crate::plan_handoff::resolve_openable_plan_reference;
use crate::plan_handoff::PlanAvailabilityResolver;
use crate::session_types::SessionInfo;
use crate::session_view::{
    detect_conflicts, merge_live_session_info, resolve_harness_or_generic_shell,
    session_recommendation,
};
use crate::AppState;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};
use std::time::{Duration, Instant};

mod cold_decode;
mod saved;

use saved::SavedSessions;

const GIT_CONTEXT_TTL: Duration = Duration::from_secs(5);
const MAX_GIT_CONTEXT_ENTRIES: usize = 512;
const RACY_STAT_WINDOW: Duration = Duration::from_secs(2);

#[cfg(test)]
thread_local! {
    static COLD_BENCH_INITIAL_HOLD: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
    // Manual comparison only. Ordinary tests and all production lists defer misses.
    static EAGER_TOKEN_BENCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CAPACITY_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DEFERRED_TOKEN_SETTLEMENTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static REMEMBERED_SESSION_DISK_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionFileStamp {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    len: u64,
    #[cfg(unix)]
    mtime_sec: i64,
    #[cfg(unix)]
    mtime_nsec: i64,
    #[cfg(unix)]
    ctime_sec: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

impl SessionFileStamp {
    pub(crate) fn from_metadata(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Self {
                dev: meta.dev(),
                ino: meta.ino(),
                len: meta.len(),
                mtime_sec: meta.mtime(),
                mtime_nsec: meta.mtime_nsec(),
                ctime_sec: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                len: meta.len(),
                modified: meta.modified().ok(),
                created: meta.created().ok(),
            }
        }
    }

    /// Reuse cached metadata only for ordinary (non-symlink, non-reparse-point)
    /// files whose mtime is older than the racy-stat window so same-tick
    /// overwrites always re-read.
    pub(crate) fn is_cache_eligible(meta: &std::fs::Metadata, now: std::time::SystemTime) -> bool {
        #[cfg(windows)]
        let ordinary_file = {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        };
        #[cfg(not(windows))]
        let ordinary_file = meta.is_file();
        ordinary_file
            && meta
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= RACY_STAT_WINDOW)
    }
}

struct CachedSessionFile {
    stamp: SessionFileStamp,
    metadata: Arc<metadata::SessionMetadata>,
}

/// A fresh workspace may have no session directory. Once observed, its
/// disappearance is an incomplete read, including across stream reconnects.
#[derive(Default)]
pub(crate) struct SessionDirectoryState {
    directory: Option<PathBuf>,
    established: bool,
    analysis: Arc<std::sync::Mutex<CapacityAnalysisCache>>,
    cached_sessions: HashMap<String, CachedSessionFile>,
    cold_preparation: Arc<std::sync::Mutex<()>>,
}

impl SessionDirectoryState {
    fn observe(&mut self, directory: &Path) -> io::Result<()> {
        if self.directory.as_deref() != Some(directory) {
            self.directory = Some(directory.to_owned());
            self.established = false;
            self.cached_sessions.clear();
        }
        match std::fs::metadata(directory) {
            Ok(metadata) if metadata.is_dir() => {
                self.established = true;
                Ok(())
            }
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "session directory is not a directory",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound && !self.established => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn read(
        &mut self,
        store: &metadata::MetadataStore,
        prepared: Option<&mut cold_decode::PreparedHistory>,
    ) -> io::Result<Vec<Arc<metadata::SessionMetadata>>> {
        let directory = store.session_records_dir()?;
        self.observe(directory)?;
        let sessions = read_remembered_sessions(store, &mut self.cached_sessions, prepared)?;
        self.observe(directory)?;
        Ok(sessions)
    }

    fn cached_location(
        &self,
        sessions_dir: &Path,
        id: &str,
        now: std::time::SystemTime,
    ) -> Option<(String, Option<crate::session_location::WorktreeBinding>)> {
        if self.directory.as_deref() != Some(sessions_dir) {
            return None;
        }
        let entry = self.cached_sessions.get(id)?;
        let path = sessions_dir.join(format!("{id}.json"));
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !SessionFileStamp::is_cache_eligible(&meta, now)
            || SessionFileStamp::from_metadata(&meta) != entry.stamp
        {
            return None;
        }
        Some((
            entry.metadata.cwd.clone(),
            entry.metadata.worktree_binding.clone(),
        ))
    }
}

struct CachedGitContext {
    scanned_at: Instant,
    context: git::GitContext,
}

/// Process-local results shared across projection requests. Callers resolve
/// worktree roots before lookup; workspace adoption clears all entries.
#[derive(Default)]
pub(crate) struct GitContextCache {
    entries: HashMap<PathBuf, CachedGitContext>,
    in_flight: HashMap<PathBuf, Weak<OnceLock<git::GitContext>>>,
    generation: u64,
    pub(crate) changes: Arc<std::sync::Mutex<crate::git_changes::CaptureStore>>,
    pub(crate) changes_busy: Arc<std::sync::atomic::AtomicBool>,
}

impl GitContextCache {
    #[cfg(test)]
    fn get_or_detect(
        &mut self,
        cwd: &Path,
        now: Instant,
        detect: impl FnOnce(&Path) -> git::GitContext,
    ) -> git::GitContext {
        if let Some(entry) = self.entries.get(cwd) {
            if now.saturating_duration_since(entry.scanned_at) < GIT_CONTEXT_TTL {
                return entry.context.clone();
            }
        }
        // Expiry is measured from scan start, not last access: frequent polls
        // must never extend the freshness window. Prune even unused roots.
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.scanned_at) < GIT_CONTEXT_TTL);
        let context = detect(cwd);
        self.insert_entry(cwd, now, context.clone());
        context
    }

    fn get_or_detect_with_mutex(
        cache: &std::sync::Mutex<Self>,
        cwd: &Path,
        now: Instant,
        detect: impl FnOnce(&Path) -> git::GitContext,
    ) -> git::GitContext {
        let (generation, scan) = {
            let mut guard = cache.lock().expect("Git context cache lock poisoned");
            if let Some(entry) = guard.entries.get(cwd) {
                if now.saturating_duration_since(entry.scanned_at) < GIT_CONTEXT_TTL {
                    return entry.context.clone();
                }
            }
            guard.entries.retain(|_, entry| {
                now.saturating_duration_since(entry.scanned_at) < GIT_CONTEXT_TTL
            });
            // Weak slots left by panicking scanners cannot retain a job.
            guard.in_flight.retain(|_, slot| slot.strong_count() != 0);
            let slot = guard.in_flight.entry(cwd.to_path_buf()).or_default();
            let scan = slot.upgrade().unwrap_or_else(|| {
                let scan = Arc::new(OnceLock::new());
                *slot = Arc::downgrade(&scan);
                scan
            });
            (guard.generation, scan)
        };
        // Wait only for this worktree's result, outside the shared cache mutex.
        scan.get_or_init(|| {
            let context = detect(cwd);
            let mut guard = cache.lock().expect("Git context cache lock poisoned");
            if guard.generation == generation {
                guard.insert_entry(cwd, now, context.clone());
                guard.in_flight.remove(cwd);
            }
            context
        })
        .clone()
    }

    fn insert_entry(&mut self, cwd: &Path, now: Instant, context: git::GitContext) {
        if self
            .entries
            .get(cwd)
            .is_some_and(|existing| existing.scanned_at >= now)
        {
            return;
        }
        if !self.entries.contains_key(cwd) && self.entries.len() >= MAX_GIT_CONTEXT_ENTRIES {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.scanned_at)
                .map(|(path, _)| path.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(
            cwd.to_path_buf(),
            CachedGitContext {
                scanned_at: now,
                context,
            },
        );
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.in_flight.clear();
        self.generation = self.generation.wrapping_add(1);
        self.changes = Default::default();
        self.changes_busy = Default::default();
    }
}

/// Shared by the live and remembered session-info paths (issue #399): both
/// resolve the same openable-plan reference from `meta.plan_path` against
/// the current workspace, and previously reimplemented this expression
/// independently.
fn resolve_has_openable_plan(
    plan_path: Option<&metadata::PlanReference>,
    workspace: Option<&WorkspaceSnapshot>,
    resolve: &mut impl FnMut(&Path, &metadata::PlanReference) -> Result<PathBuf, String>,
) -> Option<bool> {
    plan_path.and_then(|reference| {
        workspace.map(|snapshot| resolve(&snapshot.workspace_path, reference).is_ok())
    })
}

/// Stateful coordinator for the session-listing projection.
///
/// This borrows the existing application state; it does not own a second
/// session registry or metadata store.
pub(crate) struct SessionProjection {
    state: Arc<AppState>,
    exclude_archived: bool,
    /// A past session to list with the live ones of a SQLite workspace.
    selected: Option<String>,
}

#[derive(Clone)]
struct WorkspaceSnapshot {
    metadata_root: PathBuf,
    storage: metadata::session_storage::SessionStorage,
    workspace_path: PathBuf,
}

pub(crate) struct StreamProjection {
    pub(crate) infos: Vec<SessionInfo>,
    pub(crate) locations: HashMap<String, Option<LocationInputs>>,
    pub(crate) plans: HashMap<String, Option<metadata::PlanReference>>,
}

#[derive(Debug)]
pub(crate) enum ProjectionError {
    WorkspaceChanged(&'static str),
    SessionLocationChanged,
    Io(io::Error),
}

impl ProjectionError {
    pub(crate) fn is_transient_location_change(&self) -> bool {
        matches!(self, Self::SessionLocationChanged)
    }
}

fn with_transient_retries<T>(
    mut project: impl FnMut() -> Result<T, ProjectionError>,
) -> Result<T, ProjectionError> {
    const MAX_TRANSIENT_LOCATION_RETRIES: usize = 2;
    let mut retries = 0;
    loop {
        match project() {
            Err(error)
                if error.is_transient_location_change()
                    && retries < MAX_TRANSIENT_LOCATION_RETRIES =>
            {
                retries += 1;
                tracing::debug!(
                    attempt = retries + 1,
                    "retrying session projection after transient session location change"
                );
            }
            result => return result,
        }
    }
}

impl std::fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorkspaceChanged(message) => f.write_str(message),
            Self::SessionLocationChanged => {
                f.write_str("session location changed during document inspection")
            }
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ProjectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::WorkspaceChanged(_) | Self::SessionLocationChanged => None,
        }
    }
}

impl From<io::Error> for ProjectionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct ProjectionSnapshot {
    infos: Vec<SessionInfo>,
    // Handle-backed rows come first, including ended handles with retained
    // quota evidence. Disk-only history has no runtime capacity state.
    handle_count: usize,
    live_ids: HashSet<String>,
    plans: HashMap<String, Option<metadata::PlanReference>>,
    codex_resume_states: HashMap<String, crate::harness::ResumeState>,
}

/// Only location-relevant state participates in optimistic validation. Output,
/// labels and summaries can advance without starving session refreshes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocationInputs {
    cwd: String,
    binding: Option<crate::session_location::WorktreeBinding>,
    reported_cwd: Option<String>,
    pid: Option<u32>,
    runtime: Option<crate::runtime::session_runtime::RuntimeIdentity>,
}

impl LocationInputs {
    fn cwd_probe_pid(&self) -> Option<u32> {
        if self.binding.is_some() || self.reported_cwd.is_some() {
            return None;
        }
        self.pid
    }

    pub(crate) fn bind_recovery(&self, snapshot: &str) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(snapshot.as_bytes());
        hash.update(format!("{self:?}").as_bytes());
        hex::encode(hash.finalize())
    }
    pub(crate) fn resolve_root(&self) -> Option<PathBuf> {
        DocumentLocations::default().location_root(self)
    }
    /// Nonblocking while the caller retains the branch lock: another document
    /// reader may own the workspace mutex while waiting for that branch.
    pub(crate) fn try_capture_owned(
        state: &AppState,
        id: &str,
        workspace: &crate::WorkspaceState,
        saved: Option<&SessionInfo>,
    ) -> Option<Self> {
        let live = state.sessions.try_lock().ok()?;
        let known = live.get(id).map(|h| &h.info).or(saved).cloned();
        let info = known.or_else(|| {
            // Final admission must never follow a link or wait on a FIFO.
            // Use the existing bounded regular-file reader, not fs::read.
            let path = workspace.metadata.session_reader().record_path(id).ok()?;
            crate::git_changes_fs::metadata_file(&path)
            .ok()
            .flatten()
            .and_then(|bytes| {
                serde_json::from_slice::<crate::metadata::session_transactions::RevisionedSession>(
                    &bytes,
                )
                .ok()
            })
            .filter(|record| record.metadata.id == id)
            .map(|record| SessionInfo::baseline_from_metadata(&record.metadata))
        })?;
        let reported_cwd = state.peon.reported_cwd.try_read().ok()?.get(id).cloned();
        let pid = state.session_pids.try_lock().ok()?.get(id).copied();
        Some(Self {
            cwd: info.cwd,
            binding: info.worktree_binding,
            reported_cwd,
            pid,
            runtime: live.get(id).map(|h| h.runtime.identity()),
        })
    }
    // Caller holds the projection fence; this captures state and durable
    // metadata without resolving Git, process CWD or filesystem paths.
    #[cfg(test)]
    pub(crate) fn capture(state: &AppState, id: &str) -> Option<Self> {
        Self::capture_with_remembered(state, id, None)
    }

    pub(crate) fn capture_with_remembered(
        state: &AppState,
        id: &str,
        remembered: Option<&SessionInfo>,
    ) -> Option<Self> {
        let info = crate::session_location::subject_info(state, id, remembered).ok()?;
        let runtime = state
            .sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|h| h.runtime.identity());
        let reported_cwd = state.peon.reported_cwd.read().unwrap().get(id).cloned();
        let pid = state.session_pids.lock().unwrap().get(id).copied();
        Some(Self {
            cwd: info.cwd,
            binding: info.worktree_binding,
            reported_cwd,
            pid,
            runtime,
        })
    }

    /// Batch-capture location inputs for a projection snapshot under the
    /// existing lock order (`workspace -> sessions`, then `reported_cwd` and
    /// `session_pids`), avoiding per-row lock acquisitions and `SessionInfo` clones.
    fn capture_batch(
        state: &AppState,
        infos: &[SessionInfo],
        live_ids: &HashSet<String>,
    ) -> HashMap<String, Option<Self>> {
        let mut captured = HashMap::with_capacity(infos.len());
        if infos.is_empty() {
            return captured;
        }
        let mut vanished_live: Vec<&str> = Vec::new();
        let reader = {
            let ws = state.workspace.lock().unwrap();
            let Some(ws) = ws.as_ref() else {
                for info in infos {
                    captured.insert(info.id.clone(), None);
                }
                return captured;
            };
            let live = state.sessions.lock().unwrap();
            for info in infos {
                if !Self::is_valid_session_id(&info.id) {
                    captured.insert(info.id.clone(), None);
                    continue;
                }
                if let Some(handle) = live.get(&info.id) {
                    captured.insert(
                        info.id.clone(),
                        Some(Self {
                            cwd: handle.info.cwd.clone(),
                            binding: handle.info.worktree_binding.clone(),
                            reported_cwd: None,
                            pid: None,
                            runtime: Some(handle.runtime.identity()),
                        }),
                    );
                } else if !live_ids.contains(&info.id) {
                    captured.insert(
                        info.id.clone(),
                        Some(Self {
                            cwd: info.cwd.clone(),
                            binding: info.worktree_binding.clone(),
                            reported_cwd: None,
                            pid: None,
                            runtime: None,
                        }),
                    );
                } else {
                    vanished_live.push(&info.id);
                }
            }
            (!vanished_live.is_empty()).then(|| ws.metadata.session_reader())
        };
        if let Some(reader) = reader {
            for id in vanished_live {
                let entry = reader.read(id).map(|meta| Self {
                    cwd: meta.cwd,
                    binding: meta.worktree_binding,
                    reported_cwd: None,
                    pid: None,
                    runtime: None,
                });
                captured.insert(id.to_owned(), entry);
            }
        }
        {
            let reported = state.peon.reported_cwd.read().unwrap();
            if reported.len() <= captured.len() {
                for (id, cwd) in reported.iter() {
                    if let Some(Some(entry)) = captured.get_mut(id) {
                        entry.reported_cwd = Some(cwd.clone());
                    }
                }
            } else {
                for (id, entry) in captured.iter_mut() {
                    if let Some(entry) = entry {
                        entry.reported_cwd = reported.get(id).cloned();
                    }
                }
            }
        }
        {
            let pids = state.session_pids.lock().unwrap();
            if pids.len() <= captured.len() {
                for (id, &pid) in pids.iter() {
                    if let Some(Some(entry)) = captured.get_mut(id) {
                        entry.pid = Some(pid);
                    }
                }
            } else {
                for (id, entry) in captured.iter_mut() {
                    if let Some(entry) = entry {
                        entry.pid = pids.get(id).copied();
                    }
                }
            }
        }
        captured
    }

    /// The recorded place of a session that had no runtime at capture.
    fn saved_location(&self) -> Option<(String, Option<crate::session_location::WorktreeBinding>)> {
        let is_past = self.runtime.is_none();
        is_past.then(|| (self.cwd.clone(), self.binding.clone()))
    }

    fn is_valid_session_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 256
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    }

    /// Capture location inputs using the racy-safe session directory cache for
    /// untouched remembered files, falling back to `SessionReader::read` outside
    /// workspace/session locks.
    ///
    /// `known` stands in for the record of a past session in a SQLite workspace,
    /// where nothing moves it and a read could wait for the store.
    pub(crate) fn capture_cached(state: &AppState, id: &str, known: Option<&Self>) -> Option<Self> {
        if !Self::is_valid_session_id(id) {
            return None;
        }
        let reader = {
            let ws = state.workspace.lock().unwrap();
            ws.as_ref()?.metadata.session_reader()
        };
        let (cwd, binding, runtime) = {
            let live = state.sessions.lock().unwrap();
            if let Some(handle) = live.get(id) {
                (
                    handle.info.cwd.clone(),
                    handle.info.worktree_binding.clone(),
                    Some(handle.runtime.identity()),
                )
            } else {
                drop(live);
                let cached = match reader.records_dir() {
                    Ok(records) => state
                        .session_directory_state
                        .lock()
                        .unwrap()
                        .cached_location(records, id, std::time::SystemTime::now()),
                    Err(_) => Some(known?.saved_location()?),
                };
                let (cwd, binding) = match cached {
                    Some(pair) => pair,
                    None => {
                        let meta = reader.read(id)?;
                        (meta.cwd, meta.worktree_binding)
                    }
                };
                (cwd, binding, None)
            }
        };
        let reported_cwd = state.peon.reported_cwd.read().unwrap().get(id).cloned();
        let pid = state.session_pids.lock().unwrap().get(id).copied();
        Some(Self {
            cwd,
            binding,
            reported_cwd,
            pid,
            runtime,
        })
    }

    /// Batch-validate captured location inputs under the projection fence without
    /// acquiring workspace/session locks per row or re-parsing aged untouched
    /// remembered session files.
    pub(crate) fn matches_captured(
        state: &AppState,
        expected: &HashMap<String, Option<LocationInputs>>,
    ) -> bool {
        if expected.is_empty() {
            return true;
        }
        let Some(reader) = ({
            let ws = state.workspace.lock().unwrap();
            ws.as_ref().map(|ws| ws.metadata.session_reader())
        }) else {
            return expected.values().all(Option::is_none);
        };
        let snapshot = CapturedLocationSnapshot::capture(state, expected);
        // A SQL workspace lists live sessions and at most one past one, which only a
        // new runtime can move.
        let Ok(sessions_dir) = reader.records_dir() else {
            return expected.iter().all(|(id, expected)| {
                let known = expected.as_ref().and_then(LocationInputs::saved_location);
                let current = snapshot.live_location(id).or_else(|| {
                    let (cwd, binding) = known?;
                    Some(LocationInputs {
                        cwd,
                        binding,
                        reported_cwd: snapshot.reported_cwds.get(id).cloned(),
                        pid: snapshot.pids.get(id).copied(),
                        runtime: None,
                    })
                });
                current == *expected
            });
        };
        let now = std::time::SystemTime::now();
        let Some(remembered_misses) = ({
            let dir_state = state.session_directory_state.lock().unwrap();
            snapshot.collect_remembered_misses(&dir_state, sessions_dir, now, expected)
        }) else {
            return false;
        };
        remembered_misses.into_iter().all(|(id, expected_value)| {
            snapshot.read_remembered_location(&reader, id) == *expected_value
        })
    }
}

struct LiveLocationEntry {
    cwd: String,
    binding: Option<crate::session_location::WorktreeBinding>,
    runtime: crate::runtime::session_runtime::RuntimeIdentity,
}

struct CapturedLocationSnapshot {
    live_snapshot: HashMap<String, LiveLocationEntry>,
    reported_cwds: HashMap<String, String>,
    pids: HashMap<String, u32>,
}

impl CapturedLocationSnapshot {
    fn capture(state: &AppState, expected: &HashMap<String, Option<LocationInputs>>) -> Self {
        let live_snapshot = {
            let live = state.sessions.lock().unwrap();
            live.iter()
                .filter(|(id, _)| expected.contains_key(id.as_str()))
                .map(|(id, handle)| {
                    (
                        id.clone(),
                        LiveLocationEntry {
                            cwd: handle.info.cwd.clone(),
                            binding: handle.info.worktree_binding.clone(),
                            runtime: handle.runtime.identity(),
                        },
                    )
                })
                .collect()
        };
        let reported_cwds = {
            let reported = state.peon.reported_cwd.read().unwrap();
            reported
                .iter()
                .filter(|(id, _)| expected.contains_key(id.as_str()))
                .map(|(id, cwd)| (id.clone(), cwd.clone()))
                .collect()
        };
        let pids = {
            let session_pids = state.session_pids.lock().unwrap();
            session_pids
                .iter()
                .filter(|(id, _)| expected.contains_key(id.as_str()))
                .map(|(id, pid)| (id.clone(), *pid))
                .collect()
        };
        Self {
            live_snapshot,
            reported_cwds,
            pids,
        }
    }

    fn collect_remembered_misses<'a>(
        &self,
        dir_state: &SessionDirectoryState,
        sessions_dir: &Path,
        now: std::time::SystemTime,
        expected: &'a HashMap<String, Option<LocationInputs>>,
    ) -> Option<Vec<(&'a str, &'a Option<LocationInputs>)>> {
        let mut remembered_misses = Vec::new();
        for (id, expected_value) in expected {
            if !LocationInputs::is_valid_session_id(id) {
                if expected_value.is_some() {
                    return None;
                }
                continue;
            }
            if let Some(current) = self.cached_or_live_location(dir_state, sessions_dir, now, id) {
                if Some(current) != *expected_value {
                    return None;
                }
            } else {
                remembered_misses.push((id.as_str(), expected_value));
            }
        }
        Some(remembered_misses)
    }

    fn cached_or_live_location(
        &self,
        dir_state: &SessionDirectoryState,
        sessions_dir: &Path,
        now: std::time::SystemTime,
        id: &str,
    ) -> Option<LocationInputs> {
        if let Some(live) = self.live_location(id) {
            return Some(live);
        }
        let (cwd, binding) = dir_state.cached_location(sessions_dir, id, now)?;
        Some(LocationInputs {
            cwd,
            binding,
            reported_cwd: self.reported_cwds.get(id).cloned(),
            pid: self.pids.get(id).copied(),
            runtime: None,
        })
    }

    fn live_location(&self, id: &str) -> Option<LocationInputs> {
        let entry = self.live_snapshot.get(id)?;
        Some(LocationInputs {
            cwd: entry.cwd.clone(),
            binding: entry.binding.clone(),
            reported_cwd: self.reported_cwds.get(id).cloned(),
            pid: self.pids.get(id).copied(),
            runtime: Some(entry.runtime.clone()),
        })
    }

    fn read_remembered_location(
        &self,
        reader: &metadata::session_reader::SessionReader,
        id: &str,
    ) -> Option<LocationInputs> {
        reader.read(id).map(|meta| LocationInputs {
            cwd: meta.cwd,
            binding: meta.worktree_binding,
            reported_cwd: self.reported_cwds.get(id).cloned(),
            pid: self.pids.get(id).copied(),
            runtime: None,
        })
    }
}

#[derive(Clone)]
struct InspectedWorktree {
    workdir: PathBuf,
    canonical: PathBuf,
    common_dir: PathBuf,
}

/// Fresh for each validation pass: coalesce shared worktrees, but never reuse
/// pre-discovery Git or binding validation during the final pass.
#[derive(Default)]
struct DocumentLocations {
    // None means a standalone check, while Some(empty) is a completed batch.
    process_cwds: Option<HashMap<u32, String>>,
    roots: HashMap<PathBuf, Option<InspectedWorktree>>,
    bindings: HashMap<(String, String), Option<PathBuf>>,
    branches: HashMap<PathBuf, Option<crate::branch_documents::Identity>>,
    common_dirs: HashMap<PathBuf, Option<PathBuf>>,
}

impl DocumentLocations {
    fn for_projection(captured: &HashMap<String, Option<LocationInputs>>) -> Self {
        let pids: Vec<_> = captured
            .values()
            .flatten()
            .filter_map(LocationInputs::cwd_probe_pid)
            .collect();
        Self {
            process_cwds: Some(crate::procfs::live_cwds(&pids)),
            ..Self::default()
        }
    }

    fn inspect_cwd(&mut self, cwd: &Path) -> Option<InspectedWorktree> {
        if let Some(cached) = self.roots.get(cwd) {
            return cached.clone();
        }
        let inspected = git2::Repository::discover(cwd).ok().and_then(|repo| {
            if repo.is_bare() {
                return None;
            }
            let workdir = repo.workdir()?.to_path_buf();
            let canonical = workdir.canonicalize().ok()?;
            let common_dir = crate::session_location::canonical_git_path(repo.commondir()).ok()?;
            let branch = crate::branch_documents::identity_in_repository(&repo).ok();
            self.branches.entry(canonical.clone()).or_insert(branch);
            self.common_dirs
                .entry(canonical.clone())
                .or_insert_with(|| Some(common_dir.clone()));
            Some(InspectedWorktree {
                workdir,
                canonical,
                common_dir,
            })
        });
        self.roots.insert(cwd.to_path_buf(), inspected.clone());
        inspected
    }

    fn root(&mut self, cwd: &Path) -> Option<PathBuf> {
        self.inspect_cwd(cwd).map(|inspected| inspected.canonical)
    }

    fn workdir(&mut self, cwd: &Path) -> Option<PathBuf> {
        self.inspect_cwd(cwd).map(|inspected| inspected.workdir)
    }

    fn common_dir_for_root(&mut self, root: &Path) -> Option<PathBuf> {
        if let Some(cached) = self.common_dirs.get(root) {
            return cached.clone();
        }
        let common = self.inspect_cwd(root).map(|inspected| inspected.common_dir);
        self.common_dirs.insert(root.to_path_buf(), common.clone());
        common
    }

    fn same_repository(&mut self, launch_cwd: &str, root: &Path) -> bool {
        let Some(root_str) = root.to_str() else {
            return false;
        };
        if root_str.len() > 4096
            || root_str.chars().any(char::is_control)
            || !root.is_absolute()
            || !root.is_dir()
        {
            return false;
        }
        let Some(root_common) = self.common_dir_for_root(root) else {
            return false;
        };
        let Some(launch_common) = self
            .inspect_cwd(Path::new(launch_cwd))
            .map(|inspected| inspected.common_dir)
        else {
            return false;
        };
        launch_common == root_common
    }

    fn branch(&mut self, root: &Path) -> Option<crate::branch_documents::Identity> {
        self.branches
            .entry(root.to_path_buf())
            .or_insert_with(|| crate::branch_documents::identity(root).ok())
            .clone()
    }

    fn binding_root(
        &mut self,
        binding: &crate::session_location::WorktreeBinding,
    ) -> Option<PathBuf> {
        let key = (binding.root.clone(), binding.common_dir.clone());
        if let Some(cached) = self.bindings.get(&key) {
            return cached.clone();
        }
        let validated = binding.validate_with_identity().ok().map(|(root, branch)| {
            self.branches.entry(root.clone()).or_insert(branch);
            self.common_dirs
                .entry(root.clone())
                .or_insert_with(|| Some(PathBuf::from(&binding.common_dir)));
            root
        });
        self.bindings.insert(key, validated.clone());
        validated
    }

    fn location_root(&mut self, inputs: &LocationInputs) -> Option<PathBuf> {
        if let Some(binding) = &inputs.binding {
            return self.binding_root(binding);
        }
        let process_cwd = inputs
            .cwd_probe_pid()
            .and_then(|pid| match &self.process_cwds {
                Some(probed) => probed.get(&pid).cloned(),
                None => crate::procfs::live_cwds(&[pid]).remove(&pid),
            });
        let cwd = inputs
            .reported_cwd
            .as_ref()
            .or(process_cwd.as_ref())
            .unwrap_or(&inputs.cwd);
        self.root(Path::new(cwd))
    }

    fn context(
        &mut self,
        inputs: &LocationInputs,
    ) -> Option<(PathBuf, Option<crate::branch_documents::Identity>)> {
        let root = self.location_root(inputs)?;
        let branch = self.branch(&root);
        Some((root, branch))
    }
}

// A path alone cannot distinguish replacement ownership at the same workspace.
struct CapacityWorkspace {
    path: PathBuf,
    lease: Option<std::sync::Weak<crate::workspace_runtime::WorkspaceLease>>,
    instance: u64,
}

impl CapacityWorkspace {
    fn capture(workspace: &crate::WorkspaceState) -> Self {
        Self {
            path: workspace.path.clone(),
            lease: workspace.lease.as_ref().map(Arc::downgrade),
            instance: workspace.workflow_observations.instance_id(),
        }
    }

    fn matches(&self, workspace: &crate::WorkspaceState) -> bool {
        self.path == workspace.path
            && match (&self.lease, &workspace.lease) {
                (Some(expected), Some(current)) => expected
                    .upgrade()
                    .is_some_and(|expected| Arc::ptr_eq(&expected, current)),
                (None, None) => self.instance == workspace.workflow_observations.instance_id(),
                _ => false,
            }
    }
}

fn capacity_fingerprint(
    harness: Option<&crate::harness::registry::ResolvedHarness>,
) -> Option<Vec<u8>> {
    harness.map(|harness| {
        serde_json::to_vec(&(&harness.definition, &harness.effective_capabilities))
            .expect("resolved harness serializes")
    })
}

pub(crate) fn project_peon_diagnostics(
    info: &mut SessionInfo,
    snapshot: Option<crate::session_types::PeonDiagnostics>,
    observation_count: Option<usize>,
) {
    info.peon_diagnostics = None;
    if info.memory_state != crate::session_types::MemoryState::Live {
        return;
    }
    let Some(mut snapshot) = snapshot else {
        return;
    };

    snapshot.observation_count = observation_count;
    info.peon_diagnostics = Some(snapshot);
}

pub(crate) fn project_live_peon_diagnostics_one(state: &AppState, info: &mut SessionInfo) {
    project_live_peon_diagnostics_batch(state, std::slice::from_mut(info));
}

pub(crate) fn project_live_peon_diagnostics_batch(state: &AppState, infos: &mut [SessionInfo]) {
    if infos.is_empty() {
        return;
    }
    let snapshots: Vec<Option<crate::session_types::PeonDiagnostics>> =
        match state.peon.diagnostics.read() {
            Ok(diagnostics) => infos
                .iter()
                .map(|info| {
                    (info.memory_state == crate::session_types::MemoryState::Live)
                        .then(|| {
                            diagnostics
                                .get(&info.id)
                                .map(|entry| entry.snapshot.clone())
                        })
                        .flatten()
                })
                .collect(),
            Err(_) => vec![None; infos.len()],
        };
    let has_any_snapshot = snapshots.iter().any(Option::is_some);
    let counts: Vec<Option<usize>> = if has_any_snapshot {
        match state.workspace.lock() {
            Ok(workspace) => match workspace.as_ref() {
                Some(workspace) => infos
                    .iter()
                    .zip(snapshots.iter())
                    .map(|(info, snapshot)| {
                        snapshot.as_ref().and_then(|_| {
                            workspace
                                .workflow_observations
                                .session_observation_count(&info.id)
                                .ok()
                        })
                    })
                    .collect(),
                None => vec![None; infos.len()],
            },
            Err(_) => vec![None; infos.len()],
        }
    } else {
        vec![None; infos.len()]
    };
    for ((info, snapshot), observation_count) in infos
        .iter_mut()
        .zip(snapshots.into_iter())
        .zip(counts.into_iter())
    {
        project_peon_diagnostics(info, snapshot, observation_count);
    }
}

impl SessionProjection {
    pub(crate) fn new(state: Arc<AppState>) -> Self {
        Self {
            state,
            exclude_archived: false,
            selected: None,
        }
    }

    pub(crate) fn list_excluding_archived(mut self) -> Result<Vec<SessionInfo>, ProjectionError> {
        self.exclude_archived = true;
        self.list_with_transient_retries()
    }

    #[cfg(test)]
    fn snapshot(&self) -> io::Result<ProjectionSnapshot> {
        let mut plans = PlanAvailabilityResolver::default();
        self.snapshot_with_plan_resolver(&mut |workspace, reference| {
            plans.resolve(workspace, reference)
        })
    }

    #[cfg(test)]
    fn snapshot_with_plan_resolver(
        &self,
        resolve: &mut impl FnMut(&Path, &metadata::PlanReference) -> Result<PathBuf, String>,
    ) -> io::Result<ProjectionSnapshot> {
        self.snapshot_with_plan_resolver_mode(resolve, true, None, None)
            .map_err(io::Error::other)
    }

    fn snapshot_with_plan_resolver_mode(
        &self,
        resolve: &mut impl FnMut(&Path, &metadata::PlanReference) -> Result<PathBuf, String>,
        resolve_codex_saved: bool,
        cold_history: Option<&mut cold_decode::PreparedHistory>,
        saved: Option<&SavedSessions>,
    ) -> Result<ProjectionSnapshot, ProjectionError> {
        let registry = self
            .state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned")
            .clone();
        // A reset or return to automatic can clear the stored tuple. Legacy
        // clients treat absence as Idle, which these launches cannot infer.
        let mut native_claude = HashSet::new();
        let live_sessions: Vec<SessionInfo> = self
            .state
            .sessions
            .lock()
            .unwrap()
            .values()
            .map(|handle| {
                if handle.runtime.claude_native {
                    native_claude.insert(handle.info.id.clone());
                }
                handle.info.clone()
            })
            .collect();
        let workspace = self.state.workspace.lock().unwrap().as_ref().map(|ws| {
            let metadata_root = ws.metadata.root_path();
            WorkspaceSnapshot {
                metadata_root,
                storage: ws.metadata.session_storage(),
                workspace_path: ws.path.clone(),
            }
        });

        // State locks are released before constructing the reader or reading
        // metadata from disk.
        let metadata = workspace
            .as_ref()
            .filter(|_| saved.is_none())
            .map(|snapshot| {
                metadata::MetadataStore::with_storage(&snapshot.metadata_root, snapshot.storage)
            });
        let metadata_map = match saved {
            Some(saved) => saved.records_of(&live_sessions)?,
            None => read_live_metadata_map(metadata.as_ref(), &live_sessions)?,
        };
        let remembered_sessions = metadata
            .as_ref()
            .map(|store| {
                self.state
                    .session_directory_state
                    .lock()
                    .map_err(|_| io::Error::other("session directory state lock poisoned"))?
                    .read(store, cold_history)
            })
            .transpose()?
            .unwrap_or_default();
        let remembered_sessions = match saved.and_then(SavedSessions::selected_record) {
            // One still in memory is merged with its record below.
            Some(record) if live_sessions.iter().all(|info| info.id != record.id) => {
                vec![Arc::new(record.clone())]
            }
            _ => remembered_sessions,
        };
        let live_ids: HashSet<String> = live_sessions
            .iter()
            .filter(|info| saved.is_none() || info.has_live_runtime())
            .map(|info| info.id.clone())
            .collect();
        let (saved_codex_session_ids, codex_resume_states) = if resolve_codex_saved {
            (
                collect_saved_codex_session_ids(
                    &live_sessions,
                    &metadata_map,
                    &remembered_sessions,
                    &live_ids,
                ),
                HashMap::new(),
            )
        } else {
            (
                HashSet::new(),
                collect_codex_resume_states(
                    &live_sessions,
                    &metadata_map,
                    &remembered_sessions,
                    &live_ids,
                ),
            )
        };
        // PTY output also writes this map. Capture only live-session values
        // and release its guard before any filesystem/Git plan validation.
        let peon_last_inference: HashMap<_, _> = {
            let inference = self.state.peon.last_inference.read().unwrap();
            live_ids
                .iter()
                .filter_map(|id| inference.get(id).map(|value| (id.clone(), value.clone())))
                .collect()
        };

        let mut plans = HashMap::with_capacity(metadata_map.len() + remembered_sessions.len());
        for (id, meta) in &metadata_map {
            plans.insert(id.clone(), meta.plan_path.clone());
        }
        for meta in &remembered_sessions {
            plans.insert(meta.id.clone(), meta.plan_path.clone());
        }
        let mut infos = Vec::with_capacity(live_sessions.len() + remembered_sessions.len());
        for info in live_sessions {
            let id = info.id.clone();
            let meta = metadata_map.get(&id);
            let harness_id = live_session_harness_id(&info, meta);
            let resolved_harness = resolve_harness_or_generic_shell(&registry, harness_id);
            let mut info = merge_live_session_info(
                info,
                meta,
                peon_last_inference.get(&id),
                resolved_harness,
                &saved_codex_session_ids,
            );
            if info.lifecycle == "alive" && info.attention.is_none() && native_claude.contains(&id)
            {
                info.attention = Some("unknown".into());
            }
            info.has_openable_plan = resolve_has_openable_plan(
                meta.and_then(|meta| meta.plan_path.as_ref()),
                workspace.as_ref(),
                resolve,
            );
            infos.push(info);
        }

        let handle_count = infos.len();
        for meta in &remembered_sessions {
            if !live_ids.contains(&meta.id) {
                infos.push(remembered_session_info(
                    meta,
                    &registry,
                    workspace.as_ref(),
                    &saved_codex_session_ids,
                    resolve,
                ));
            }
        }

        Ok(ProjectionSnapshot {
            infos,
            handle_count,
            live_ids,
            plans,
            codex_resume_states,
        })
    }

    fn apply_codex_resume_diagnostics(
        &self,
        infos: &mut [SessionInfo],
        codex_resume_states: &HashMap<String, crate::harness::ResumeState>,
    ) {
        if codex_resume_states.is_empty() {
            return;
        }
        let mut native_ids = collect_deferred_codex_native_ids(infos, codex_resume_states);
        if native_ids.is_empty() {
            return;
        }
        native_ids.sort_unstable();
        native_ids.dedup();
        let saved_codex_session_ids = crate::codex_session_store::saved_sessions(&native_ids);
        let registry = self
            .state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned")
            .clone();
        for info in infos.iter_mut() {
            if info.memory_state == crate::session_types::MemoryState::Live
                || info.organization.session_state
                    == Some(crate::session_archive::SessionState::Archived)
            {
                continue;
            }
            let Some(original_state) = codex_resume_states.get(&info.id) else {
                continue;
            };
            refresh_deferred_codex_session_resume(
                info,
                original_state,
                &registry,
                &saved_codex_session_ids,
            );
        }
    }

    /// A SQLite workspace lists its live sessions only. This adds one past session,
    /// if it is still saved. A JSON workspace lists them all anyway.
    pub(crate) fn with_selected(mut self, id: Option<String>) -> Self {
        self.selected = id;
        self
    }

    pub(crate) fn list(&self) -> Result<Vec<SessionInfo>, ProjectionError> {
        self.list_with_capacity_analysis(|cache, inputs| cache.analyze(inputs))
    }

    pub(crate) fn list_with_transient_retries(&self) -> Result<Vec<SessionInfo>, ProjectionError> {
        with_transient_retries(|| self.list())
    }

    pub(crate) fn stream_projection(
        &self,
        enrich: bool,
    ) -> Result<StreamProjection, ProjectionError> {
        let project = || self.prepare_projection(|cache, inputs| cache.analyze(inputs), enrich);
        if enrich {
            // The update stream counts and retries stale inspections itself.
            return project();
        }
        with_transient_retries(project)
    }

    // Tests can stall capacity analysis without adding runtime race switches.
    fn list_with_capacity_analysis(
        &self,
        analyze: impl FnOnce(
            &mut CapacityAnalysisCache,
            Vec<CapacityInput>,
        ) -> HashMap<String, PreparedCapacity>,
    ) -> Result<Vec<SessionInfo>, ProjectionError> {
        self.prepare_projection(analyze, true)
            .map(|prepared| prepared.infos)
    }

    fn prepare_projection(
        &self,
        analyze: impl FnOnce(
            &mut CapacityAnalysisCache,
            Vec<CapacityInput>,
        ) -> HashMap<String, PreparedCapacity>,
        enrich: bool,
    ) -> Result<StreamProjection, ProjectionError> {
        self.prepare_projection_using(analyze, enrich, cfg!(unix), || {}, |_| {})
    }

    #[cfg(all(test, unix))]
    fn prepare_projection_with_cold_hook(
        &self,
        analyze: impl FnOnce(
            &mut CapacityAnalysisCache,
            Vec<CapacityInput>,
        ) -> HashMap<String, PreparedCapacity>,
        enrich: bool,
        observe: impl FnOnce(usize),
    ) -> Result<StreamProjection, ProjectionError> {
        self.prepare_projection_using(analyze, enrich, true, || {}, observe)
    }

    fn prepare_projection_using(
        &self,
        analyze: impl FnOnce(
            &mut CapacityAnalysisCache,
            Vec<CapacityInput>,
        ) -> HashMap<String, PreparedCapacity>,
        enrich: bool,
        prepare_cold: bool,
        before_scan: impl FnOnce(),
        observe: impl FnOnce(usize),
    ) -> Result<StreamProjection, ProjectionError> {
        let saved = SavedSessions::read(&self.state, self.selected.as_deref())?;
        let analysis = self
            .state
            .session_directory_state
            .lock()
            .unwrap()
            .analysis
            .clone();
        // Overlapping listings serialize analysis without holding the state
        // locks or the projection fence needed to admit terminal input.
        let mut cache = analysis
            .lock()
            .map_err(|_| io::Error::other("capacity analysis lock poisoned"))?;
        let (workspace, inputs) = {
            let _fence = self.state.lock_projection_fence(
                crate::input_fence_metrics::FenceHolder::ProjectionCaptureCapacity,
            );
            self.capture_capacity(saved.as_ref())?
        };
        let prepared = analyze(&mut cache, inputs);
        drop(cache);
        let cold_slot = prepare_cold.then(|| {
            self.state
                .session_directory_state
                .lock()
                .unwrap()
                .cold_preparation
                .clone()
        });
        let cold_claim = cold_slot.as_ref().and_then(|slot| slot.try_lock().ok());
        let mut cold_history = cold_claim
            .as_ref()
            .map(|_| cold_decode::prepare(&self.state, workspace.as_ref(), before_scan));
        observe(
            cold_history
                .as_ref()
                .map_or(0, cold_decode::PreparedHistory::len),
        );

        let _fence = self
            .state
            .lock_projection_fence(crate::input_fence_metrics::FenceHolder::ProjectionSnapshot);
        #[cfg(test)]
        let initial_hold = std::time::Instant::now();
        let prepared_is_current = {
            let current = self.state.workspace.lock().unwrap();
            let matches = match (&workspace, current.as_ref()) {
                (None, None) => true,
                (Some(expected), Some(current)) => expected.matches(current),
                _ => false,
            };
            let is_saved_here = match (&saved, current.as_ref()) {
                (Some(saved), Some(current)) => saved.matches(current),
                (saved, _) => saved.is_none(),
            };
            if !matches || !is_saved_here {
                return Err(ProjectionError::WorkspaceChanged(
                    "workspace changed during capacity analysis",
                ));
            }
            current.as_ref().is_some_and(|current| {
                cold_history
                    .as_ref()
                    .is_some_and(|history| history.matches(current))
            })
        };
        // Capture metadata only under the input fence. Even legacy plan
        // availability can inspect Git and belongs outside that fence.
        let ProjectionSnapshot {
            mut infos,
            handle_count,
            live_ids,
            plans,
            codex_resume_states,
        } = self.snapshot_with_plan_resolver_mode(
            &mut |_, _| Err("not inspected".into()),
            false,
            cold_history.as_mut().filter(|_| prepared_is_current),
            saved.as_ref(),
        )?;
        self.project_capacity(&mut infos[..handle_count], &prepared);
        #[cfg(test)]
        let defer_tokens = EAGER_TOKEN_BENCH.with(|eager| !eager.get());
        #[cfg(not(test))]
        let defer_tokens = true;
        let mut deferred = match &saved {
            Some(saved) => {
                // Ended sessions stay in memory, where their output still tells of a
                // usage limit. The list leaves them to the paged history.
                infos.retain(|info| live_ids.contains(&info.id) || saved.is_selected(&info.id));
                let mut deferred = Vec::new();
                self.project_organization_with(&mut infos, |store, index, info, _, _, key| {
                    let organization = saved.organization(info);
                    let (projection, token) =
                        store.project_saved(&info.id, &info.created_at, key, organization);
                    deferred.extend(token.map(|token| (index, token)));
                    projection
                });
                deferred
            }
            None => self.project_organization_prepared(
                &mut infos,
                cold_history
                    .as_mut()
                    .filter(|_| prepared_is_current)
                    .and_then(cold_decode::PreparedHistory::organization_mut),
                defer_tokens,
            ),
        };
        if self.exclude_archived {
            // Tokens refer to positions before filtering. Remap them before
            // capturing locations so subsequent work sees only retained rows.
            let mut positions = Vec::with_capacity(infos.len());
            let mut next = 0;
            infos.retain(|info| {
                let keep = info.organization.session_state
                    != Some(crate::session_archive::SessionState::Archived);
                positions.push(keep.then_some(next));
                next += usize::from(keep);
                keep
            });
            deferred.retain_mut(|(index, _)| {
                let Some(position) = positions[*index] else {
                    return false;
                };
                *index = position;
                true
            });
        }
        let documents = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|ws| ws.metadata.branch_documents.clone());
        let captured = LocationInputs::capture_batch(&self.state, &infos, &live_ids);
        #[cfg(test)]
        COLD_BENCH_INITIAL_HOLD.with(|time| time.set(initial_hold.elapsed()));
        drop(_fence);
        drop(cold_history);
        drop(cold_claim);
        // Settle only the captured, immutable token tuples. No storage reads
        // or authorization occur here; current actions still compare the
        // exact current tuple. The old organization owner has no workspace lease.
        let deferred_owner = deferred
            .first()
            .map(|(_, token)| Arc::downgrade(token.owner()));
        #[cfg(test)]
        DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.set(deferred.len()));
        for (index, token) in deferred {
            infos[index].organization.session_action_token = Some(token.settle());
        }
        let organization_is_current = |current: Option<&crate::WorkspaceState>| {
            deferred_owner.as_ref().is_none_or(|owner| {
                current.is_some_and(|ws| owner.ptr_eq(&Arc::downgrade(&ws.metadata.organization)))
            })
        };
        if deferred_owner.is_some() {
            let current = self.state.workspace.lock().unwrap();
            if !organization_is_current(current.as_ref())
                || !matches!(
                    (&workspace, current.as_ref()),
                    (Some(expected), Some(current)) if expected.matches(current)
                )
            {
                return Err(ProjectionError::WorkspaceChanged(
                    "workspace changed during action token settlement",
                ));
            }
        }
        if !enrich {
            self.apply_codex_resume_diagnostics(&mut infos, &codex_resume_states);
            project_live_peon_diagnostics_batch(&self.state, &mut infos);
            crate::next_prompt::project(&self.state, &mut infos);
            return Ok(StreamProjection {
                infos,
                locations: captured,
                plans,
            });
        }
        let mut plan_resolver = PlanAvailabilityResolver::default();
        for info in &mut infos {
            info.has_openable_plan =
                plans
                    .get(&info.id)
                    .and_then(Option::as_ref)
                    .and_then(|reference| {
                        workspace.as_ref().map(|workspace| {
                            plan_resolver.resolve(&workspace.path, reference).is_ok()
                        })
                    });
        }
        let mut locations = DocumentLocations::for_projection(&captured);
        let contexts: HashMap<_, _> = captured
            .iter()
            .map(|(id, inputs)| {
                (
                    id.clone(),
                    inputs.as_ref().and_then(|inputs| locations.context(inputs)),
                )
            })
            .collect();
        let infos =
            self.enrich_workspace_with_documents(infos, documents, Some(&captured), &mut locations);
        // Reinspect the captured inputs with fresh Git/process caches, then
        // compare those inputs under the fence. No repository I/O runs there.
        let mut current_locations = DocumentLocations::for_projection(&captured);
        let context_matches = captured.iter().all(|(id, inputs)| {
            inputs
                .as_ref()
                .and_then(|inputs| current_locations.context(inputs))
                == contexts[id]
        });
        let _fence = self
            .state
            .lock_projection_fence(crate::input_fence_metrics::FenceHolder::ProjectionFinalVerify);
        let matches = {
            let current = self.state.workspace.lock().unwrap();
            organization_is_current(current.as_ref())
                && match (&workspace, current.as_ref()) {
                    (None, None) => true,
                    (Some(expected), Some(current)) => expected.matches(current),
                    _ => false,
                }
        };
        if !matches {
            return Err(ProjectionError::WorkspaceChanged(
                "workspace changed during document inspection",
            ));
        }
        if !context_matches || !LocationInputs::matches_captured(&self.state, &captured) {
            return Err(ProjectionError::SessionLocationChanged);
        }
        drop(_fence);
        let mut infos = infos;
        self.apply_codex_resume_diagnostics(&mut infos, &codex_resume_states);
        project_live_peon_diagnostics_batch(&self.state, &mut infos);
        crate::next_prompt::project(&self.state, &mut infos);
        Ok(StreamProjection {
            infos,
            locations: captured,
            plans,
        })
    }

    fn capture_capacity(
        &self,
        saved: Option<&SavedSessions>,
    ) -> io::Result<(Option<CapacityWorkspace>, Vec<CapacityInput>)> {
        let registry = self.state.harness_catalog.read().unwrap().clone();
        let (workspace, metadata) = {
            let workspace = self.state.workspace.lock().unwrap();
            (
                workspace.as_ref().map(CapacityWorkspace::capture),
                workspace.as_ref().filter(|_| saved.is_none()).map(|w| {
                    metadata::MetadataStore::with_storage(
                        &w.metadata.root_path(),
                        w.metadata.session_storage(),
                    )
                }),
            )
        };
        let mut inputs: Vec<_> = self
            .state
            .sessions
            .lock()
            .unwrap()
            .values()
            .map(|handle| {
                (
                    handle.info.harness_id.clone(),
                    CapacityInput {
                        id: handle.info.id.clone(),
                        identity: handle.runtime.identity(),
                        sender: handle.runtime.control_tx.clone(),
                        fingerprint: None,
                        patterns: None,
                        state: handle.capacity.clone(),
                        lines: handle.output_buffer.shared_snapshot(),
                        raw: handle.scan_buf.clone(),
                        output_at: handle.info.last_output_at.clone(),
                    },
                )
            })
            .collect();
        for (live_harness, input) in &mut inputs {
            let persisted = metadata
                .as_ref()
                .map(|store| store.try_read_revisioned_session(&input.id))
                .transpose()?
                .flatten()
                .map(|record| record.metadata);
            let harness_id = saved
                .and_then(|saved| saved.record(&input.id))
                .or(persisted.as_ref())
                .and_then(|record| (!record.harness.is_empty()).then_some(record.harness.as_str()))
                .or(live_harness.as_deref());
            let resolved = resolve_harness_or_generic_shell(&registry, harness_id);
            input.fingerprint = capacity_fingerprint(resolved);
            input.patterns = resolved.map(|harness| harness.capacity_patterns().to_vec());
            if let Some((revision, bytes)) = input.state.antigravity_progress {
                if matches!(input.patterns.as_deref(), Some([pattern])
                    if pattern.eq_ignore_ascii_case(crate::peon::ANTIGRAVITY_INDIVIDUAL_QUOTA))
                {
                    // Both sources can retain the same historical warning.
                    // Keep the full terminal history for every other consumer.
                    input.lines.retain(|(rev, _)| *rev > revision);
                    let tail = input.state.scan_bytes_seen.saturating_sub(bytes);
                    let start = input.raw.len().saturating_sub(tail as usize);
                    if input.raw.is_char_boundary(start) {
                        input.raw.drain(..start);
                    }
                }
            }
        }
        Ok((
            workspace,
            inputs.into_iter().map(|(_, input)| input).collect(),
        ))
    }

    pub(crate) fn project_organization(&self, infos: &mut [SessionInfo]) {
        let _ = self.project_organization_prepared(infos, None, false);
    }

    /// The organization of a session that has just started. The caller must hold no
    /// application guard.
    pub(crate) async fn project_started(&self, info: &mut SessionInfo) {
        let application = crate::session_application::SessionApplication::new(self.state.clone());
        let Some(writes) = application.sql_writes() else {
            return self.project_organization(std::slice::from_mut(info));
        };
        let saved = writes.organization(&info.id, &info.created_at, true).await;
        let saved = saved.map_err(|error| {
            tracing::warn!(session_id = %info.id, %error, "session organization could not be read");
        });
        self.project_organization_with(std::slice::from_mut(info), |store, _, info, _, _, key| {
            let saved = saved.as_ref().ok();
            let (mut projection, token) =
                store.project_saved(&info.id, &info.created_at, key, saved);
            if let Some(token) = token {
                projection.session_action_token = Some(token.settle());
            }
            projection
        });
    }

    fn project_organization_prepared(
        &self,
        infos: &mut [SessionInfo],
        mut preparation: Option<&mut crate::session_archive::PreparedOrganization>,
        defer_tokens: bool,
    ) -> Vec<(usize, crate::session_archive::DeferredActionToken)> {
        let use_snapshot = infos.len() > 1;
        let now = std::time::SystemTime::now();
        let mut snapshot = None;
        let mut deferred = Vec::new();
        self.project_organization_with(infos, |store, index, info, closed, active, key| {
            let directory = use_snapshot
                .then(|| snapshot.get_or_insert_with(|| store.snapshot_directory()) as &_);
            if defer_tokens {
                let (projection, token) = store.project_with_deferred_token_at(
                    &info.id,
                    &info.created_at,
                    closed,
                    active,
                    key,
                    directory,
                    preparation.as_deref_mut(),
                    now,
                );
                if let Some(token) = token {
                    deferred.push((index, token));
                }
                projection
            } else {
                store.project_with_snapshot_at(
                    &info.id,
                    &info.created_at,
                    closed,
                    active,
                    key.as_ref(),
                    directory,
                    preparation.as_deref_mut(),
                    now,
                )
            }
        });
        deferred
    }

    fn project_organization_with(
        &self,
        infos: &mut [SessionInfo],
        mut read: impl FnMut(
            &Arc<crate::session_archive::OrganizationStore>,
            usize,
            &SessionInfo,
            bool,
            bool,
            std::borrow::Cow<'static, str>,
        ) -> crate::session_archive::OrganizationProjection,
    ) {
        // Snapshot runtime authority under the workspace, sessions and PID
        // mutexes; release all three before filesystem reads. List projection
        // retains its existing outer projection gate for write-back ordering.
        let inputs = {
            let workspace = self.state.workspace.lock().unwrap();
            let sessions = self.state.sessions.lock().unwrap();
            let pids = self.state.session_pids.lock().unwrap();
            workspace.as_ref().map(|ws| {
                let inputs = infos
                    .iter()
                    .map(|info| {
                        let handle = sessions.get(&info.id);
                        let closed = info.lifecycle_phase == "ended"
                            && info.lifecycle == "dead"
                            && crate::session_application::session_actions::runtime_closed(
                                handle,
                                pids.contains_key(&info.id),
                            );
                        let key =
                            crate::session_application::session_actions::runtime_key_cow(handle);
                        let active = !crate::session_application::session_actions::runtime_closed(
                            handle,
                            pids.contains_key(&info.id),
                        );
                        let warning = handle.and_then(|h| h.runtime.auto_archive_warning());
                        (closed, active, key, warning)
                    })
                    .collect::<Vec<_>>();
                (ws.metadata.organization.clone(), inputs)
            })
        };
        if let Some((store, inputs)) = inputs {
            for (index, (info, (closed, active, key, warning))) in
                infos.iter_mut().zip(inputs).enumerate()
            {
                info.organization = read(&store, index, info, closed, active, key);
                info.auto_archive_warning = if info.organization.session_state
                    == Some(crate::session_archive::SessionState::Active)
                    && !info.organization.favorited
                {
                    warning
                } else {
                    None
                };
                if info.organization.session_state
                    == Some(crate::session_archive::SessionState::Archived)
                {
                    crate::resume_diagnostics::mark_archived(
                        &mut info.memory_state,
                        &mut info.resume_strategy,
                        &mut info.resume_options,
                    );
                } else if let Some(wt) = info.organization.managed_worktree.as_ref().filter(|wt| {
                    wt.cleanup_status
                        == crate::session_archive::ManagedWorktreeCleanupStatus::Removed
                }) {
                    crate::resume_diagnostics::mark_worktree_removed(
                        &mut info.memory_state,
                        &mut info.resume_strategy,
                        &mut info.resume_options,
                        &wt.branch,
                    );
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn enrich_workspace(&self, infos: Vec<SessionInfo>) -> Vec<SessionInfo> {
        let documents = self
            .state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|ws| ws.metadata.branch_documents.clone());
        self.enrich_workspace_with_documents(
            infos,
            documents,
            None,
            &mut DocumentLocations::default(),
        )
    }

    fn inspect_and_publish_document_projection(
        &self,
        store: &Arc<crate::branch_documents_store::Store>,
        info_id: &str,
        root: &Path,
        captured: Option<&HashMap<String, Option<LocationInputs>>>,
    ) -> Option<crate::branch_documents::Projection> {
        let scan = store.scan(root, false);
        let prepared = crate::branch_documents::prepare_projection(store, root, scan);
        let failure = prepared
            .as_ref()
            .err()
            .map(|error| crate::branch_documents::recovery_projection(store, root, error.clone()));
        let mut fresh = DocumentLocations::default();
        let context_matches = captured.is_none_or(|captured| {
            captured[info_id]
                .as_ref()
                .and_then(|inputs| fresh.location_root(inputs))
                .as_deref()
                == Some(root)
        }) && prepared.as_ref().map_or(true, |prepared| {
            fresh.branch(root).as_ref() == Some(&prepared.identity)
        });
        let _fence = self.state.lock_projection_fence(
            crate::input_fence_metrics::FenceHolder::ProjectionBranchPublish,
        );
        if !context_matches
            || captured.is_some_and(|captured| {
                let known = captured[info_id].as_ref();
                LocationInputs::capture_cached(&self.state, info_id, known) != captured[info_id]
            })
        {
            return None;
        }
        let workspace = self.state.workspace.lock().unwrap();
        if !workspace
            .as_ref()
            .is_some_and(|ws| Arc::ptr_eq(store, &ws.metadata.branch_documents))
        {
            return None;
        }
        let projection = match prepared {
            Ok(prepared) => match store.try_publish(&prepared.reconciliation) {
                Ok(()) => prepared.projection,
                Err(error) => crate::branch_documents::unavailable_projection(error),
            },
            Err(error) => {
                failure.unwrap_or_else(|| crate::branch_documents::unavailable_projection(error))
            }
        };
        Some(projection)
    }

    fn apply_session_document_projection(
        &self,
        info: &mut SessionInfo,
        projection: Option<crate::branch_documents::Projection>,
        known: Option<&LocationInputs>,
    ) {
        if let Some(mut projection) = projection {
            if let Some(snapshot) = projection.recovery_id.take() {
                let _fence = self.state.lock_projection_fence(
                    crate::input_fence_metrics::FenceHolder::ProjectionBranchPublish,
                );
                projection.recovery_id =
                    LocationInputs::capture_cached(&self.state, &info.id, known)
                        .map(|inputs| inputs.bind_recovery(&snapshot));
            }
            if projection.steps.iter().any(|step| step.available) {
                info.has_openable_plan = Some(true);
            }
            info.plan_documents = Some(projection);
        } else if info.worktree_binding.is_some() {
            info.has_openable_plan = Some(false);
            info.plan_documents = Some(unavailable_worktree_documents_projection());
        }
    }

    fn apply_workspace_documents(
        &self,
        infos: &mut [SessionInfo],
        store: Arc<crate::branch_documents_store::Store>,
        effective_cwds: &HashMap<String, String>,
        captured: Option<&HashMap<String, Option<LocationInputs>>>,
        document_locations: &mut DocumentLocations,
    ) {
        // A scan may fail (and therefore never enter the store's TTL cache).
        // Reuse the complete projection for this request, including errors,
        // rather than multiplying discovery and selection reads by history.
        let mut projections = HashMap::<PathBuf, crate::branch_documents::Projection>::new();
        let mut memberships = HashMap::<(String, PathBuf), bool>::new();
        let mut resolved_roots = HashMap::<String, PathBuf>::new();
        for info in infos.iter_mut() {
            let root = resolve_session_document_root(info, effective_cwds, document_locations);
            if let Some(resolved_root) = &root {
                resolved_roots.insert(info.id.clone(), resolved_root.clone());
            }
            let eligible_root = root.as_deref().filter(|root| {
                info.worktree_binding.is_some()
                    || *memberships
                        .entry((info.cwd.clone(), root.to_path_buf()))
                        .or_insert_with(|| document_locations.same_repository(&info.cwd, root))
            });
            let projection = eligible_root.and_then(|root| {
                if let Some(cached) = projections.get(root) {
                    // No store mutation happens on a request-local hit;
                    // `prepare_projection` validates all sessions in one
                    // fenced batch via `LocationInputs::matches_captured`.
                    return Some(cached.clone());
                }
                let published =
                    self.inspect_and_publish_document_projection(&store, &info.id, root, captured)?;
                projections.insert(root.to_path_buf(), published.clone());
                Some(published)
            });
            let known = captured.and_then(|captured| captured.get(&info.id)?.as_ref());
            self.apply_session_document_projection(info, projection, known);
        }
        update_shared_document_session_counts(
            infos,
            &resolved_roots,
            effective_cwds,
            document_locations,
        );
    }

    fn enrich_workspace_with_documents(
        &self,
        mut infos: Vec<SessionInfo>,
        documents: Option<Arc<crate::branch_documents_store::Store>>,
        captured: Option<&HashMap<String, Option<LocationInputs>>>,
        document_locations: &mut DocumentLocations,
    ) -> Vec<SessionInfo> {
        let session_pids = self.state.session_pids.lock().unwrap().clone();
        let reported_cwds = self.state.peon.reported_cwd.read().unwrap().clone();
        let locations = crate::session_view::resolve_effective_locations(
            &infos,
            &reported_cwds,
            &session_pids,
            crate::procfs::live_cwds,
        );
        let effective_cwds = locations
            .iter()
            .map(|(id, (path, _))| (id.clone(), path.clone()))
            .collect();
        for info in &mut infos {
            info.git_context_source = locations.get(&info.id).map(|(_, source)| *source);
        }
        {
            let locations_ref = std::cell::RefCell::new(&mut *document_locations);
            let refreshed_git = std::cell::Cell::new(false);
            enrich_sessions_with_git_context_using(
                &mut infos,
                &effective_cwds,
                |binding| locations_ref.borrow_mut().binding_root(binding).is_some(),
                |cwd| locations_ref.borrow_mut().workdir(cwd),
                |cwd| {
                    GitContextCache::get_or_detect_with_mutex(
                        &self.state.git_context_cache,
                        cwd,
                        Instant::now(),
                        |path| {
                            refreshed_git.set(true);
                            git::detect(path)
                        },
                    )
                },
            );
            if refreshed_git.get() {
                crate::taskmaster::brain_analysis::spawn_background_on_git_head_change(
                    self.state.clone(),
                );
            }
        }

        let conflict_warnings = detect_conflicts(&infos, &effective_cwds);
        // Release workspace locking before Git/document inspection. The shared
        // store cache coalesces session listings against the same worktree.
        if let Some(store) = documents {
            self.apply_workspace_documents(
                &mut infos,
                store,
                &effective_cwds,
                captured,
                document_locations,
            );
        }
        for info in &mut infos {
            info.conflict_warning = conflict_warnings
                .iter()
                .find(|(id, _)| id == &info.id)
                .map(|(_, warning)| warning.clone());
        }
        infos
    }

    fn project_capacity(
        &self,
        infos: &mut [SessionInfo],
        prepared: &HashMap<String, PreparedCapacity>,
    ) {
        let registry = self
            .state
            .harness_catalog
            .read()
            .expect("harness catalog lock poisoned")
            .clone();
        #[cfg(test)]
        CAPACITY_ROWS.with(|count| count.set(infos.len()));
        // Only immutable references were retained for compute. No text is
        // normalized or copied here, and the input gate is never awaited.
        let mut sessions = self.state.sessions.lock().unwrap();
        let input_guards = acquire_capacity_input_guards(&sessions, infos, prepared, &registry);
        let live_sessions: Vec<LiveCapacityInput> = sessions
            .values()
            .map(|handle| LiveCapacityInput {
                info: handle.info.clone(),
                capacity: handle.capacity.clone(),
                latched_at: handle.runtime.usage_limit_latched_at,
                retained_evidence: handle.runtime.usage_limit_evidence.clone(),
            })
            .collect();
        let durable_harnesses: HashMap<String, String> = infos
            .iter()
            .filter_map(|info| {
                info.harness_id
                    .as_ref()
                    .map(|harness| (info.id.clone(), harness.clone()))
            })
            .collect();

        // Keep own-session evidence separate from the harness-wide projection.
        let live_ctx = LiveCapacityContext {
            projected_infos: infos,
            durable_harnesses: &durable_harnesses,
            registry: &registry,
            input_guards: &input_guards,
            prepared,
        };
        let ProjectedLiveCapacity {
            capacity_infos,
            session_only_caps,
            observations,
            pending_transitions,
        } = project_live_session_capacity(&live_ctx, live_sessions);

        merge_live_capacity_into_infos(infos, &capacity_infos);
        // This session's own capacity evidence, captured before the
        // harness-wide aggregation below overrides it for display. The
        // in-memory latch write-back must use only this own evidence: a peer
        // that never detected a limit must not acquire a sticky latch of its
        // own from a sibling's detection (issue #1083, incident #465).
        let own_capped: HashMap<String, Option<bool>> = infos
            .iter()
            .map(|info| (info.id.clone(), info.at_usage_limit))
            .collect();
        let own_reset_hints: HashMap<String, Option<String>> = infos
            .iter()
            .map(|info| (info.id.clone(), info.usage_limit_reset_hint.clone()))
            .collect();

        let initial_summary = HarnessCapacitySummary::from_infos(infos, &session_only_caps);
        apply_inherited_harness_capacity(infos, &session_only_caps, &initial_summary);

        let write_back_ctx = CapacityWriteBackContext {
            observations: &observations,
            own_capped: &own_capped,
            own_reset_hints: &own_reset_hints,
            session_only_caps: &session_only_caps,
            prepared,
        };
        let write_back =
            write_back_capacity_observations(&mut sessions, infos, &input_guards, &write_back_ctx);
        apply_refreshed_capacity_evidence(
            infos,
            write_back.refreshed_stamps,
            write_back.refreshed_evidence,
        );

        let final_summary = HarnessCapacitySummary::from_infos(infos, &session_only_caps);
        self.state.providers.update_session_capping(
            final_summary.capped,
            final_summary.reset_hint,
            final_summary.provider_checking,
        );
        advance_pending_capacity_visibility(
            &mut sessions,
            &pending_transitions,
            &write_back.snapshot_ids,
        );
    }
}

fn unavailable_worktree_documents_projection() -> crate::branch_documents::Projection {
    crate::branch_documents::Projection {
        branch: None,
        shared_sessions: 1,
        steps: crate::branch_documents::DocumentKind::ALL
            .into_iter()
            .map(|kind| crate::branch_documents::Step {
                kind,
                available: false,
                title: None,
                file_name: None,
                source: None,
                pinned: false,
                selection_id: None,
            })
            .collect(),
        notice: Some("Reported task worktree unavailable.".into()),
        recovery_id: None,
    }
}

fn resolve_session_document_root(
    info: &SessionInfo,
    effective_cwds: &HashMap<String, String>,
    document_locations: &mut DocumentLocations,
) -> Option<PathBuf> {
    if let Some(binding) = &info.worktree_binding {
        return document_locations.binding_root(binding);
    }
    effective_cwds
        .get(&info.id)
        .and_then(|cwd| document_locations.root(Path::new(cwd)))
}

fn update_shared_document_session_counts(
    infos: &mut [SessionInfo],
    resolved_roots: &HashMap<String, PathBuf>,
    effective_cwds: &HashMap<String, String>,
    document_locations: &mut DocumentLocations,
) {
    let keys: HashMap<_, _> = infos
        .iter()
        .filter_map(|info| {
            info.plan_documents.as_ref()?.branch.as_ref()?;
            let root = resolved_roots
                .get(&info.id)
                .map(PathBuf::as_path)
                .or_else(|| effective_cwds.get(&info.id).map(Path::new))?;
            let key = document_locations.branch(root)?;
            Some((info.id.clone(), key))
        })
        .collect();
    let mut shared_counts: HashMap<&crate::branch_documents::Identity, usize> = HashMap::new();
    for info in infos.iter() {
        let is_countable = matches!(
            info.organization.session_state,
            Some(
                crate::session_archive::SessionState::Active
                    | crate::session_archive::SessionState::Closed
            )
        );
        if is_countable {
            if let Some(key) = keys.get(&info.id) {
                *shared_counts.entry(key).or_default() += 1;
            }
        }
    }
    for info in infos.iter_mut() {
        if let (Some(projection), Some(key)) = (&mut info.plan_documents, keys.get(&info.id)) {
            projection.shared_sessions = shared_counts.get(key).copied().unwrap_or_default();
        }
    }
}

fn acquire_capacity_input_guards(
    sessions: &HashMap<String, crate::SessionHandle>,
    projected_infos: &[SessionInfo],
    prepared: &HashMap<String, PreparedCapacity>,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
) -> HashMap<String, tokio::sync::OwnedMutexGuard<()>> {
    let mut input_guards = HashMap::new();
    for (id, handle) in sessions {
        let Some(candidate) = prepared.get(id) else {
            continue;
        };
        let harness_id = projected_infos
            .iter()
            .find(|info| &info.id == id)
            .and_then(|info| info.harness_id.as_deref())
            .or(handle.info.harness_id.as_deref());
        let fingerprint =
            capacity_fingerprint(resolve_harness_or_generic_shell(registry, harness_id));
        let matches_candidate = handle.runtime.matches_identity(&candidate.input.identity)
            && handle
                .runtime
                .control_tx
                .same_channel(&candidate.input.sender)
            && handle.capacity.control_revision().is_some()
            && handle.capacity.control_revision() == candidate.input.state.control_revision()
            && fingerprint == candidate.input.fingerprint;
        if matches_candidate {
            if let Ok(guard) = handle.runtime.input_gate.clone().try_lock_owned() {
                input_guards.insert(id.clone(), guard);
            }
        }
    }
    input_guards
}

struct LiveCapacityInput {
    info: SessionInfo,
    capacity: crate::capacity_state::CapacityState,
    latched_at: Option<chrono::DateTime<chrono::Utc>>,
    retained_evidence: Option<crate::session_types::UsageLimitEvidence>,
}

struct LiveCapacityContext<'a> {
    projected_infos: &'a [SessionInfo],
    durable_harnesses: &'a HashMap<String, String>,
    registry: &'a crate::harness::registry::ResolvedHarnessRegistry,
    input_guards: &'a HashMap<String, tokio::sync::OwnedMutexGuard<()>>,
    prepared: &'a HashMap<String, PreparedCapacity>,
}

struct ProjectedLiveCapacity {
    capacity_infos: Vec<SessionInfo>,
    session_only_caps: HashSet<String>,
    observations: HashMap<String, crate::capacity_state::CapacityObservation>,
    pending_transitions: Vec<(String, bool)>,
}

fn project_single_live_capacity(
    ctx: &LiveCapacityContext<'_>,
    input: LiveCapacityInput,
    session_only_caps: &mut HashSet<String>,
    observations: &mut HashMap<String, crate::capacity_state::CapacityObservation>,
    pending_transitions: &mut Vec<(String, bool)>,
) -> SessionInfo {
    let LiveCapacityInput {
        info,
        capacity,
        latched_at,
        retained_evidence,
    } = input;
    let id = info.id.clone();
    let live_harness_id = info.harness_id.clone();
    let mut merged = ctx
        .projected_infos
        .iter()
        .find(|candidate| candidate.id == id)
        .cloned()
        .unwrap_or(info);
    let harness_id = ctx
        .durable_harnesses
        .get(&id)
        .map(String::as_str)
        .or(live_harness_id.as_deref());
    let resolved_harness = resolve_harness_or_generic_shell(ctx.registry, harness_id);

    let observation = if ctx.input_guards.contains_key(&id) {
        ctx.prepared
            .get(&id)
            .and_then(|candidate| candidate.observation.clone())
    } else {
        resolved_harness.map(|_| crate::capacity_state::CapacityObservation {
            at_usage_limit: capacity.at_usage_limit_latched,
            session_only_latch: capacity.session_only_latch,
            reset_hint: merged.usage_limit_reset_hint.clone(),
            latch_match: None,
            origin_update: None,
            clear_latch: false,
        })
    };
    merged.at_usage_limit = observation.as_ref().map(|o| o.at_usage_limit);
    if merged.lifecycle == "alive" && merged.at_usage_limit == Some(true) {
        merged.attention = Some("capped".into());
        merged.attention_reason = None;
    }
    let preserve_debug_hint = merged.attention_source() == Some("debug")
        && merged.lifecycle == "alive"
        && merged.attention.as_deref() == Some("capped");
    let detected_reset_hint = observation.as_ref().and_then(|o| o.reset_hint.clone());
    let session_only = observation.as_ref().is_some_and(|o| o.session_only_latch);
    if session_only {
        session_only_caps.insert(id.clone());
    }
    let retain_own_hint = capacity.session_only_latch
        && session_only
        && observation
            .as_ref()
            .is_some_and(|o| o.origin_update.is_none());
    if detected_reset_hint.is_some() || !(preserve_debug_hint || retain_own_hint) {
        merged.usage_limit_reset_hint = detected_reset_hint;
    }
    merged.capacity_check_pending = capacity.rendered_check_pending();
    // Projected only for this session's own latch (issue #1082,
    // issue #465: inherited peer displays deliberately have no
    // own latch timestamp or trigger evidence).
    let own_capped = merged.at_usage_limit == Some(true);
    merged.usage_limit_latched_at = own_capped
        .then(|| latched_at.map(|timestamp| timestamp.to_rfc3339()))
        .flatten();
    merged.usage_limit_evidence = own_capped.then_some(retained_evidence).flatten();

    let scanned = ctx
        .prepared
        .get(&id)
        .map(|candidate| &candidate.input.state)
        .unwrap_or(&capacity);
    let has_fresh_resume_output = scanned.capacity_check_pending
        && !scanned.pending_capacity_visible_once
        && scanned.fresh_output_since_origin();
    pending_transitions.push((id.clone(), has_fresh_resume_output));
    if let Some(observation) = observation {
        observations.insert(id, observation);
    }
    merged
}

fn project_live_session_capacity(
    ctx: &LiveCapacityContext<'_>,
    live_sessions: Vec<LiveCapacityInput>,
) -> ProjectedLiveCapacity {
    let mut session_only_caps = HashSet::new();
    let mut observations = HashMap::new();
    let mut pending_transitions = Vec::new();
    let capacity_infos = live_sessions
        .into_iter()
        .map(|input| {
            project_single_live_capacity(
                ctx,
                input,
                &mut session_only_caps,
                &mut observations,
                &mut pending_transitions,
            )
        })
        .collect();
    ProjectedLiveCapacity {
        capacity_infos,
        session_only_caps,
        observations,
        pending_transitions,
    }
}

fn merge_live_capacity_into_infos(infos: &mut [SessionInfo], capacity_infos: &[SessionInfo]) {
    for info in infos {
        let Some(capacity_info) = capacity_infos
            .iter()
            .find(|candidate| candidate.id == info.id)
        else {
            continue;
        };
        info.at_usage_limit = capacity_info.at_usage_limit;
        info.capacity_check_pending = capacity_info.capacity_check_pending;
        info.usage_limit_reset_hint = capacity_info.usage_limit_reset_hint.clone();
        info.usage_limit_latched_at = capacity_info.usage_limit_latched_at.clone();
        info.usage_limit_evidence = capacity_info.usage_limit_evidence.clone();
        if capacity_info.at_usage_limit == Some(true) && info.lifecycle == "alive" {
            info.attention = capacity_info.attention.clone();
            info.attention_reason = None;
        }
    }
}

struct HarnessCapacitySummary {
    capped: HashMap<String, bool>,
    reset_hint: HashMap<String, String>,
    provider_checking: HashSet<String>,
}

impl HarnessCapacitySummary {
    fn from_infos(infos: &[SessionInfo], session_only_caps: &HashSet<String>) -> Self {
        let mut capped: HashMap<String, bool> = HashMap::new();
        let mut reset_hint: HashMap<String, String> = HashMap::new();
        let mut provider_checking: HashSet<String> = HashSet::new();
        for info in infos {
            if session_only_caps.contains(&info.id) {
                continue;
            }
            let Some(hid) = &info.harness_id else {
                continue;
            };
            if let Some(is_capped) = info.at_usage_limit {
                *capped.entry(hid.clone()).or_insert(false) |= is_capped;
            }
            if let Some(hint) = &info.usage_limit_reset_hint {
                reset_hint
                    .entry(hid.clone())
                    .or_insert_with(|| hint.clone());
            }
            if info.capacity_check_pending == Some(true) {
                provider_checking.insert(hid.clone());
            }
        }
        Self {
            capped,
            reset_hint,
            provider_checking,
        }
    }
}

fn apply_inherited_harness_capacity_to_row(
    info: &mut SessionInfo,
    hid: &str,
    summary: &HarnessCapacitySummary,
) {
    if let Some(&capped) = summary.capped.get(hid) {
        let inherited = capped && info.at_usage_limit != Some(true);
        info.at_usage_limit = Some(capped);
        if inherited {
            // Display-only inheritance: the sibling's detection is
            // projected onto this session's row for the cycles it
            // holds, but it is badged as inherited so it cannot be
            // mistaken for this session's own evidence. The latch
            // write-back below keeps using this session's own
            // evidence, so the displayed state clears as soon as
            // the detecting session does.
            info.usage_limit_inherited = Some(true);
        }
        if capped && info.lifecycle == "alive" {
            info.attention = Some("capped".into());
            info.attention_reason = None;
        }
    }
    if info.usage_limit_reset_hint.is_none() {
        info.usage_limit_reset_hint = summary.reset_hint.get(hid).cloned();
    }
}

fn apply_inherited_harness_capacity(
    infos: &mut [SessionInfo],
    session_only_caps: &HashSet<String>,
    summary: &HarnessCapacitySummary,
) {
    for info in infos {
        if info.memory_state != crate::session_types::MemoryState::Live
            || session_only_caps.contains(&info.id)
        {
            continue;
        }
        if let Some(hid) = info.harness_id.clone() {
            apply_inherited_harness_capacity_to_row(info, &hid, summary);
        }
    }
}

struct CapacityWriteBackContext<'a> {
    observations: &'a HashMap<String, crate::capacity_state::CapacityObservation>,
    own_capped: &'a HashMap<String, Option<bool>>,
    own_reset_hints: &'a HashMap<String, Option<String>>,
    session_only_caps: &'a HashSet<String>,
    prepared: &'a HashMap<String, PreparedCapacity>,
}

#[derive(Default)]
struct CapacityWriteBackResult {
    snapshot_ids: HashSet<String>,
    refreshed_stamps: HashMap<String, String>,
    refreshed_evidence: HashMap<String, crate::session_types::UsageLimitEvidence>,
}

fn write_back_session_capacity_handle(
    handle: &mut crate::SessionHandle,
    info_id: &str,
    ctx: &CapacityWriteBackContext<'_>,
    result: &mut CapacityWriteBackResult,
) {
    result.snapshot_ids.insert(info_id.to_owned());
    let scoped_observation = ctx.observations.get(info_id);
    let final_observation = crate::capacity_state::CapacityObservation {
        at_usage_limit: scoped_observation
            .map(|observation| observation.at_usage_limit)
            .or_else(|| ctx.own_capped.get(info_id).copied().flatten())
            .unwrap_or(false),
        session_only_latch: ctx.session_only_caps.contains(info_id),
        reset_hint: None,
        latch_match: None,
        origin_update: scoped_observation.and_then(|o| o.origin_update),
        clear_latch: scoped_observation.is_some_and(|o| o.clear_latch),
    };
    let newly_latched = handle.capacity.apply_observation(&final_observation);
    // Only this session's own hint (from its own scan or its
    // retained state) is durable; a hint borrowed from a harness
    // sibling for display is never written back (issue #1083).
    handle.info.usage_limit_reset_hint = ctx.own_reset_hints.get(info_id).cloned().flatten();
    // A scoped fresh-output recheck that confirms the limit while
    // the latch was already set (numbered issue #1082) is the most
    // recent detection too: refresh the stamp and provenance so
    // the display never frames fresh rejections with older data. A
    // baseline first detection already stamps via `newly_latched`;
    // a clean recheck (`clear_latch`) clears both stamp and
    // provenance (issue #465).
    let reconfirmed_by_recheck = !newly_latched
        && final_observation.origin_update.is_some()
        && final_observation.at_usage_limit
        && !final_observation.clear_latch;
    if newly_latched || reconfirmed_by_recheck {
        let refreshed = ctx
            .prepared
            .get(info_id)
            .and_then(|candidate| candidate.input.output_at.as_deref())
            .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
            .map(|timestamp| timestamp.with_timezone(&chrono::Utc));
        handle.runtime.usage_limit_latched_at = refreshed;
        if let Some(refreshed) = refreshed {
            result
                .refreshed_stamps
                .insert(info_id.to_owned(), refreshed.to_rfc3339());
        }
        let evidence = scoped_observation
            .and_then(|observation| observation.latch_match.as_ref())
            .map(|matched| crate::session_types::UsageLimitEvidence {
                pattern: matched.pattern.clone(),
                matched_row: matched.matched_row.clone(),
                source: matched.source,
                observed_at: refreshed.map(|timestamp| timestamp.to_rfc3339()),
            });
        handle.runtime.usage_limit_evidence = evidence.clone();
        if let Some(evidence) = evidence {
            result
                .refreshed_evidence
                .insert(info_id.to_owned(), evidence);
        }
    } else if final_observation.clear_latch {
        // Physical row counts can outrun logical ring revisions after blank
        // or wrapped redraws (ADR 0065). Exclude the cleared prefix using the
        // exact snapshot we scanned, never output that arrived during analysis.
        if let Some(prepared) = ctx.prepared.get(info_id) {
            let input = &prepared.input;
            if matches!(input.patterns.as_deref(), Some([pattern])
                if pattern.eq_ignore_ascii_case(crate::peon::ANTIGRAVITY_INDIVIDUAL_QUOTA))
            {
                if let Some(&(revision, _)) = input.lines.last() {
                    handle.capacity.antigravity_progress =
                        Some((revision, input.state.scan_bytes_seen));
                }
            }
        }
        handle.runtime.usage_limit_latched_at = None;
        handle.runtime.usage_limit_evidence = None;
    }
}

fn write_back_capacity_observations(
    sessions: &mut crate::session_registry::SessionRegistry,
    infos: &[SessionInfo],
    input_guards: &HashMap<String, tokio::sync::OwnedMutexGuard<()>>,
    ctx: &CapacityWriteBackContext<'_>,
) -> CapacityWriteBackResult {
    let mut result = CapacityWriteBackResult::default();
    for info in infos {
        if !input_guards.contains_key(&info.id) {
            continue;
        }
        if let Some(handle) = sessions.get_mut(&info.id) {
            write_back_session_capacity_handle(handle, &info.id, ctx, &mut result);
        }
    }
    result
}

fn apply_refreshed_capacity_evidence(
    infos: &mut [SessionInfo],
    refreshed_stamps: HashMap<String, String>,
    refreshed_evidence: HashMap<String, crate::session_types::UsageLimitEvidence>,
) {
    // Same-cycle consistency: the projection values above were built
    // from the pre-write-back runtime state; a fresh detection (or the
    // re-check confirmation above) is the detection time and evidence
    // this very listing already displays.
    for (id, value) in refreshed_stamps {
        if let Some(entry) = infos.iter_mut().find(|info| info.id == id) {
            entry.usage_limit_latched_at = Some(value);
        }
    }
    for (id, value) in refreshed_evidence {
        if let Some(entry) = infos.iter_mut().find(|info| info.id == id) {
            entry.usage_limit_evidence = Some(value);
        }
    }
}

fn advance_pending_capacity_visibility(
    sessions: &mut crate::session_registry::SessionRegistry,
    pending_transitions: &[(String, bool)],
    write_back_snapshot_ids: &HashSet<String>,
) {
    for (id, has_fresh_resume_output) in pending_transitions {
        if !write_back_snapshot_ids.contains(id) {
            continue;
        }
        let Some(handle) = sessions.get_mut(id) else {
            continue;
        };
        if let Some(new_value) = handle
            .capacity
            .advance_pending_visibility(*has_fresh_resume_output)
        {
            handle.info.capacity_check_pending = new_value;
        }
    }
}

fn live_session_harness_id<'a>(
    info: &'a SessionInfo,
    meta: Option<&'a metadata::SessionMetadata>,
) -> Option<&'a str> {
    meta.and_then(|meta| (!meta.harness.is_empty()).then_some(meta.harness.as_str()))
        .or(info.harness_id.as_deref())
}

fn read_live_metadata_map(
    store: Option<&metadata::MetadataStore>,
    live_sessions: &[SessionInfo],
) -> io::Result<HashMap<String, metadata::SessionMetadata>> {
    let mut metadata_map = HashMap::new();
    let Some(store) = store else {
        return Ok(metadata_map);
    };
    for info in live_sessions {
        if let Some(record) = store.try_read_revisioned_session(&info.id)? {
            metadata_map.insert(info.id.clone(), record.metadata);
        }
    }
    Ok(metadata_map)
}

fn collect_saved_codex_session_ids(
    live_sessions: &[SessionInfo],
    metadata_map: &HashMap<String, metadata::SessionMetadata>,
    remembered_sessions: &[Arc<metadata::SessionMetadata>],
    live_ids: &HashSet<String>,
) -> HashSet<String> {
    let mut codex_native_session_ids = live_sessions
        .iter()
        .filter_map(|info| {
            let meta = metadata_map.get(&info.id);
            (live_session_harness_id(info, meta) == Some("codex"))
                .then(|| {
                    meta.and_then(|meta| meta.resume.as_ref())
                        .or(info.resume.as_ref())
                })
                .flatten()
                .and_then(|resume| resume.harness_session_id.clone())
        })
        .collect::<Vec<_>>();
    codex_native_session_ids.extend(
        remembered_sessions
            .iter()
            .filter(|meta| !live_ids.contains(&meta.id) && meta.harness == "codex")
            .filter_map(|meta| {
                meta.resume
                    .as_ref()
                    .and_then(|resume| resume.harness_session_id.clone())
            }),
    );
    codex_native_session_ids.sort_unstable();
    codex_native_session_ids.dedup();
    crate::codex_session_store::saved_sessions(&codex_native_session_ids)
}

fn collect_codex_resume_states(
    live_sessions: &[SessionInfo],
    metadata_map: &HashMap<String, metadata::SessionMetadata>,
    remembered_sessions: &[Arc<metadata::SessionMetadata>],
    live_ids: &HashSet<String>,
) -> HashMap<String, crate::harness::ResumeState> {
    let mut codex_resume_states = HashMap::new();
    for info in live_sessions {
        let meta = metadata_map.get(&info.id);
        if live_session_harness_id(info, meta) != Some("codex") {
            continue;
        }
        if let Some(resume) = meta
            .and_then(|meta| meta.resume.as_ref())
            .or(info.resume.as_ref())
        {
            codex_resume_states.insert(info.id.clone(), resume.state.clone());
        }
    }
    for meta in remembered_sessions {
        if live_ids.contains(&meta.id) || meta.harness != "codex" {
            continue;
        }
        if let Some(resume) = meta.resume.as_ref() {
            codex_resume_states
                .entry(meta.id.clone())
                .or_insert_with(|| resume.state.clone());
        }
    }
    codex_resume_states
}

fn collect_deferred_codex_native_ids(
    infos: &mut [SessionInfo],
    codex_resume_states: &HashMap<String, crate::harness::ResumeState>,
) -> Vec<String> {
    let mut native_ids = Vec::new();
    for info in infos.iter_mut() {
        let Some(original_state) = codex_resume_states.get(&info.id) else {
            continue;
        };
        if info.organization.session_state == Some(crate::session_archive::SessionState::Archived) {
            // Deferred snapshot projection passed an empty saved-session set,
            // which marked Codex resume state Unavailable before organization
            // marked the row archived; restore the persisted resume state.
            if let Some(resume) = info.resume.as_mut() {
                resume.state = original_state.clone();
            }
            continue;
        }
        if info.memory_state == crate::session_types::MemoryState::Live {
            continue;
        }
        if let Some(native_id) = crate::resume_diagnostics::valid_native_session_id(
            info.resume
                .as_ref()
                .and_then(|resume| resume.harness_session_id.as_deref()),
        ) {
            native_ids.push(native_id.to_owned());
        }
    }
    native_ids
}

fn refresh_deferred_codex_session_resume(
    info: &mut SessionInfo,
    original_state: &crate::harness::ResumeState,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    saved_codex_session_ids: &HashSet<String>,
) {
    if let Some(resume) = info.resume.as_mut() {
        resume.state = original_state.clone();
    }
    let harness_id = info.harness_id.as_deref().or(info.harness.as_deref());
    let resolved_harness = resolve_harness_or_generic_shell(registry, harness_id);
    let assessment = crate::resume_diagnostics::derive_assessment(
        &crate::resume_diagnostics::ResumeContext::for_projection(
            false,
            false,
            resolved_harness,
            harness_id,
            info.resume.as_ref(),
            saved_codex_session_ids,
        ),
    );
    info.memory_state = assessment.memory_state;
    info.resume_strategy = assessment.preferred_strategy;
    info.resume_options = assessment.options;
    if info.memory_state == crate::session_types::MemoryState::Unsupported
        && resolved_harness.is_some_and(|harness| harness.definition.id == "codex")
    {
        if let Some(resume) = info.resume.as_mut() {
            resume.state = crate::harness::ResumeState::Unavailable;
        }
    }
}

fn try_reuse_cached_session_file(
    cache: &HashMap<String, CachedSessionFile>,
    next_cache: &mut HashMap<String, CachedSessionFile>,
    id: &str,
    stat_before: Option<&std::fs::Metadata>,
    now: std::time::SystemTime,
) -> Option<Arc<metadata::SessionMetadata>> {
    let meta = stat_before.filter(|meta| SessionFileStamp::is_cache_eligible(meta, now))?;
    let stamp = SessionFileStamp::from_metadata(meta);
    let cached = cache.get(id).filter(|cached| cached.stamp == stamp)?;
    let shared = Arc::clone(&cached.metadata);
    next_cache.insert(
        id.to_owned(),
        CachedSessionFile {
            stamp,
            metadata: Arc::clone(&shared),
        },
    );
    Some(shared)
}

fn cache_session_file_if_stable(
    next_cache: &mut HashMap<String, CachedSessionFile>,
    path: &Path,
    id: &str,
    stat_before: Option<std::fs::Metadata>,
    now: std::time::SystemTime,
    metadata: &Arc<metadata::SessionMetadata>,
) {
    let (Some(before), Ok(after)) = (stat_before, std::fs::symlink_metadata(path)) else {
        return;
    };
    if !SessionFileStamp::is_cache_eligible(&before, now)
        || !SessionFileStamp::is_cache_eligible(&after, now)
    {
        return;
    }
    let stamp = SessionFileStamp::from_metadata(&before);
    if stamp == SessionFileStamp::from_metadata(&after) {
        next_cache.insert(
            id.to_owned(),
            CachedSessionFile {
                stamp,
                metadata: Arc::clone(metadata),
            },
        );
    }
}

/// Scan remembered records without the legacy read path's quarantine and
/// skip-on-error behavior. A missing directory is a fresh workspace; a file
/// listed by the directory must remain readable and valid for this response.
fn read_remembered_sessions(
    store: &metadata::MetadataStore,
    cache: &mut HashMap<String, CachedSessionFile>,
    mut prepared: Option<&mut cold_decode::PreparedHistory>,
) -> io::Result<Vec<Arc<metadata::SessionMetadata>>> {
    let entries = match std::fs::read_dir(store.session_records_dir()?) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            cache.clear();
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let now = std::time::SystemTime::now();
    let mut sessions = Vec::with_capacity(cache.len());
    let mut next_cache = HashMap::with_capacity(cache.len());
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "invalid session filename")
            })?;
        let stat_before = std::fs::symlink_metadata(&path).ok();
        if let Some(cached) =
            try_reuse_cached_session_file(cache, &mut next_cache, id, stat_before.as_ref(), now)
        {
            sessions.push(cached);
            continue;
        }
        #[cfg(test)]
        REMEMBERED_SESSION_DISK_READS.with(|count| count.set(count.get() + 1));
        let current = match prepared.as_deref_mut().and_then(|history| history.take(id)) {
            Some(record) => store.try_read_revisioned_session_with_prepared(id, record),
            None => store.try_read_revisioned_session(id),
        };
        let record = current?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "listed session record disappeared")
        })?;
        let metadata = Arc::new(record.metadata);
        cache_session_file_if_stable(&mut next_cache, &path, id, stat_before, now, &metadata);
        sessions.push(metadata);
    }
    *cache = next_cache;
    sessions.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(sessions)
}

#[cfg(test)]
pub(crate) fn enrich_sessions_with_git_context<F>(
    infos: &mut [SessionInfo],
    effective_cwds: &HashMap<String, String>,
    detect_git: F,
) where
    F: FnMut(&std::path::Path) -> git::GitContext,
{
    enrich_sessions_with_git_context_using(
        infos,
        effective_cwds,
        |binding| binding.validate().is_ok(),
        git::worktree_root,
        detect_git,
    );
}

fn clear_session_git_context(info: &mut SessionInfo, reason: String) {
    info.repo_root = None;
    info.branch = None;
    info.dirty = None;
    info.changed_files = None;
    info.line_changes = None;
    info.is_worktree = None;
    info.recommendation = Some(reason);
}

fn apply_git_context_recommendations(
    infos: &mut [SessionInfo],
    effective_cwds: &HashMap<String, String>,
    roots: &HashMap<String, String>,
    contexts: &HashMap<String, git::GitContext>,
) {
    // Count only after enrichment: persisted repoRoot values can be stale, and
    // unavailable bindings/status scans must not count as known participants.
    let mut worktree_counts: HashMap<String, usize> = HashMap::new();
    for info in infos.iter() {
        let is_active = info.organization.session_state
            != Some(crate::session_archive::SessionState::Archived)
            && (info.status == "running" || info.status == "creating")
            && info.dirty.is_some();
        if is_active {
            let key = crate::session_view::git_context_group_key(info, effective_cwds);
            *worktree_counts.entry(key.to_owned()).or_default() += 1;
        }
    }
    for info in infos.iter_mut() {
        if info.dirty.is_none() {
            continue;
        }
        let cwd = effective_cwds
            .get(&info.id)
            .map(String::as_str)
            .unwrap_or(info.cwd.as_str());
        let Some(ctx) = roots.get(cwd).and_then(|root| contexts.get(root)) else {
            continue;
        };
        let key = crate::session_view::git_context_group_key(info, effective_cwds);
        let count = worktree_counts.get(key).copied().unwrap_or(1);
        info.recommendation = if info.organization.session_state
            == Some(crate::session_archive::SessionState::Archived)
        {
            None
        } else {
            session_recommendation(ctx, count)
        };
    }
}

fn enrich_sessions_with_git_context_using(
    infos: &mut [SessionInfo],
    effective_cwds: &HashMap<String, String>,
    mut valid_binding: impl FnMut(&crate::session_location::WorktreeBinding) -> bool,
    mut worktree_root: impl FnMut(&Path) -> Option<PathBuf>,
    mut detect_git: impl FnMut(&Path) -> git::GitContext,
) {
    // A workspace can retain hundreds of sessions in the same directory.
    // Root discovery opens/parses Git configuration too, so deduplicate it
    // before consulting the root-keyed status cache. Keep this request-local
    // so repository creation/removal is observed on the next projection.
    let mut heads = HashMap::new();
    let mut roots: HashMap<String, String> = HashMap::new();
    let mut contexts: HashMap<String, git::GitContext> = HashMap::new();
    // Like root discovery, binding validation opens Git configuration. Share
    // identical identities only within this invocation; publication and action
    // checks retain their own fresh validation passes.
    let mut bindings: HashMap<(String, String), bool> = HashMap::new();
    for info in infos.iter_mut() {
        if let Some(checkpoint) = &mut info.provenance.handover_checkpoint {
            checkpoint.head_changed = None;
        }
        if info.worktree_binding.as_ref().is_some_and(|binding| {
            !*bindings
                .entry((binding.root.clone(), binding.common_dir.clone()))
                .or_insert_with(|| valid_binding(binding))
        }) {
            clear_session_git_context(info, "Reported task worktree unavailable.".into());
            continue;
        }
        let cwd = effective_cwds
            .get(&info.id)
            .cloned()
            .unwrap_or_else(|| info.cwd.clone());
        let git_cwd = roots.entry(cwd.clone()).or_insert_with(|| {
            worktree_root(Path::new(&cwd))
                .map(|root| root.display().to_string())
                .unwrap_or_else(|| cwd.clone())
        });
        let ctx = contexts
            .entry(git_cwd.clone())
            .or_insert_with(|| detect_git(std::path::Path::new(&git_cwd)));
        if let Some(reason) = &ctx.unavailable_reason {
            clear_session_git_context(info, reason.clone());
            continue;
        }
        if info.at_usage_limit == Some(true)
            && info.worktree_binding.is_none()
            && info.organization.managed_worktree.is_none()
        {
            if let Some(checkpoint) = &mut info.provenance.handover_checkpoint {
                if let (Some(saved), Some(root)) = (&checkpoint.head_oid, &ctx.repo_root) {
                    // Git can resolve a workspace alias (e.g. /var to /private/var).
                    // Sessions sharing a cwd can still have different effective roots.
                    let current = heads
                        .entry((info.cwd.clone(), root.clone()))
                        .or_insert_with(|| {
                            let cwd = Path::new(&info.cwd);
                            let detected = Path::new(root);
                            if cwd != detected
                                && cwd.canonicalize().ok()? != detected.canonicalize().ok()?
                            {
                                return None;
                            }
                            crate::metadata::provenance::checkpoint_head(cwd)
                        });
                    checkpoint.head_changed = current.as_ref().map(|oid| oid != saved);
                }
            }
        }
        info.repo_root = ctx.repo_root.clone();
        info.branch = ctx.branch.clone();
        info.dirty = Some(ctx.dirty);
        info.changed_files = Some(ctx.changed_files);
        info.line_changes = ctx.line_changes;
        info.is_worktree = Some(ctx.is_worktree);
    }

    apply_git_context_recommendations(infos, effective_cwds, &roots, &contexts);
}

/// Projects a remembered (no live handle) session's persisted metadata into
/// a `SessionInfo`. Delegates all field precedence to
/// `session_view::project_session_info` — the same function the live path
/// uses — via a baseline built purely from `meta`
/// ([`SessionInfo::baseline_from_metadata`]) and `is_live: false` (a
/// remembered session's live handle is gone, regardless of what its stale
/// persisted `lifecycle`/`status` claim; issue #399).
fn remembered_session_info(
    meta: &metadata::SessionMetadata,
    registry: &crate::harness::registry::ResolvedHarnessRegistry,
    workspace: Option<&WorkspaceSnapshot>,
    saved_codex_session_ids: &std::collections::HashSet<String>,
    resolve: &mut impl FnMut(&Path, &metadata::PlanReference) -> Result<PathBuf, String>,
) -> SessionInfo {
    let harness_id = (!meta.harness.is_empty()).then_some(meta.harness.as_str());
    let resolved_harness = resolve_harness_or_generic_shell(registry, harness_id);
    let baseline = SessionInfo::baseline_from_metadata(meta);
    let mut info = crate::session_view::project_session_info(
        baseline,
        Some(meta),
        false,
        None,
        resolved_harness,
        saved_codex_session_ids,
    );
    info.has_openable_plan = resolve_has_openable_plan(meta.plan_path.as_ref(), workspace, resolve);
    info
}

#[cfg(test)]
mod tests {
    use super::{remembered_session_info, SessionProjection};
    use crate::harness::definition::{BuiltinDocument, HarnessUserDocument, EMBEDDED_BUILTINS};
    use crate::harness::registry::resolve_document;
    use crate::session_types::MemoryState;
    use crate::test_support::test_session_metadata;
    use crate::AppState;
    use std::sync::Arc;

    fn input_fixture() -> (
        tempfile::TempDir,
        Arc<AppState>,
        tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let receiver = insert_live_session(&state, dir.path(), "lag-test", "codex");
        (dir, state, receiver)
    }

    fn insert_live_session(
        state: &AppState,
        root: &std::path::Path,
        id: &str,
        harness: &str,
    ) -> tokio::sync::mpsc::Receiver<crate::runtime::session_runtime::RuntimeCommand> {
        let (runtime, receiver) = crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let (kill_tx, _) = tokio::sync::watch::channel(false);
        let mut info = crate::test_support::test_session_info(
            id,
            "Known",
            root.display().to_string(),
            "running",
            "now",
        );
        info.harness_id = Some(harness.into());
        info.harness = Some(harness.into());
        state.sessions.lock().unwrap().insert(
            id.into(),
            crate::SessionHandle {
                info,
                runtime,
                kill_tx,
                active_work_hook: false,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
        receiver
    }

    #[cfg(unix)]
    fn cold_record(state: &AppState, root: &std::path::Path) -> std::path::PathBuf {
        use std::time::{Duration, SystemTime};

        let mut workspace = state.workspace.lock().unwrap();
        let ws = workspace.as_mut().unwrap();
        ws.lease = Some(Arc::new(
            crate::workspace_runtime::WorkspaceLease::acquire(&ws.metadata.root_path()).unwrap(),
        ));
        let meta = test_session_metadata(
            "cold-record",
            "Before",
            root.to_str().unwrap(),
            "ended",
            "2026-11-30T10:00:00Z",
            "2026-11-30T10:00:00Z",
        );
        ws.metadata.write_session(&meta);
        let path = ws.metadata.sessions_dir().join("cold-record.json");
        std::fs::File::open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_secs(60)),
            )
            .unwrap();
        path
    }

    #[cfg(unix)]
    fn cold_organization_record(state: &AppState, root: &std::path::Path) -> std::path::PathBuf {
        cold_record(state, root);
        let workspace = state.workspace.lock().unwrap();
        let metadata = &workspace.as_ref().unwrap().metadata;
        metadata
            .organization
            .write_at(
                "cold-record",
                "2026-11-30T10:00:00Z",
                crate::session_archive::SessionState::Archived,
                "2026-12-01T00:00:00Z",
            )
            .unwrap();
        let path = metadata.root_path().join("session-state/cold-record.json");
        std::fs::File::open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(
                    std::time::SystemTime::now() - std::time::Duration::from_secs(60),
                ),
            )
            .unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn deferred_action_token_allows_input_and_rejects_stale_action() {
        use crate::runtime::session_runtime::RuntimeCommand;
        use crate::session_application::session_actions::{
            SessionAction, SessionActionOutcome, SessionActionRequest,
        };
        use crate::session_application::{SessionApplication, SessionError};
        let (dir, state, mut commands) = input_fixture();
        cold_organization_record(&state, dir.path());
        let before = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap()
            .infos
            .into_iter()
            .find(|row| row.id == "cold-record")
            .unwrap();
        let old_token = before.organization.session_action_token.clone().unwrap();
        assert!(!before.organization.favorited);
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .organization
            .reset_projection_cache_for_test();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, paused) = std::sync::mpsc::channel();
        let worker = state.clone();
        let projection = tokio::task::spawn_blocking(move || {
            crate::session_archive::install_action_token_hook(move || {
                entered.send(()).unwrap();
                let _ = paused.recv_timeout(std::time::Duration::from_secs(8));
            });
            SessionProjection::new(worker).stream_projection(false)
        });
        let limit = std::time::Duration::from_secs(3);
        tokio::time::timeout(limit, ready).await.unwrap().unwrap();
        assert!(
            state.projection_lock.try_lock().is_ok(),
            "token work must not hold projection fence"
        );
        assert!(state.workspace.try_lock().is_ok());
        assert!(state.sessions.try_lock().is_ok());
        assert!(state.session_pids.try_lock().is_ok());
        let worker = state.clone();
        let input = tokio::spawn(async move {
            crate::runtime::terminal_runtime::submit_approved_input(&worker, "lag-test", "x".into())
                .await
        });
        let RuntimeCommand::Input {
            data,
            accepted: Some(ack),
            ..
        } = tokio::time::timeout(limit, commands.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("expected real input command")
        };
        assert_eq!(data, "x");
        ack.send(Ok(())).unwrap();
        assert!(tokio::time::timeout(limit, input)
            .await
            .unwrap()
            .unwrap()
            .is_ok());
        let application = SessionApplication::new(state.clone());
        let changed = application
            .session_action(
                "cold-record",
                SessionActionRequest {
                    action: SessionAction::Favorite,
                    token: old_token.clone(),
                },
            )
            .await
            .unwrap();
        let SessionActionOutcome::Projection(changed) = changed else {
            panic!("expected current projection")
        };
        assert!(changed.favorited);
        assert_ne!(
            changed.session_action_token.as_deref(),
            Some(old_token.as_str())
        );
        release.send(()).unwrap();
        let captured = projection
            .await
            .unwrap()
            .unwrap()
            .infos
            .into_iter()
            .find(|row| row.id == "cold-record")
            .unwrap();
        assert_eq!(
            captured.organization, before.organization,
            "settle exactly captured tuple rather than reread"
        );
        let rejected = application
            .session_action(
                "cold-record",
                SessionActionRequest {
                    action: SessionAction::Unfavorite,
                    token: captured.organization.session_action_token.unwrap(),
                },
            )
            .await;
        assert_eq!(
            rejected.unwrap_err(),
            SessionError::ConflictWithMessage("Session changed; refresh and try again")
        );
        let current = SessionProjection::new(state)
            .stream_projection(false)
            .unwrap()
            .infos
            .into_iter()
            .find(|row| row.id == "cold-record")
            .unwrap();
        assert_eq!(
            current.organization, changed,
            "late token caching may not change current value"
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn deferred_action_token_rejects_same_lease_reopen_and_replacement() {
        for enrich in [false, true] {
            for reopen in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let replacement = tempfile::tempdir().unwrap();
                let state = crate::test_support::test_app_state_with_workspace(dir.path());
                cold_organization_record(&state, dir.path());
                let old_lease = Arc::downgrade(
                    state
                        .workspace
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .lease
                        .as_ref()
                        .unwrap(),
                );
                let (entered, ready) = tokio::sync::oneshot::channel();
                let (release, paused) = std::sync::mpsc::channel();
                let worker = state.clone();
                let projection = tokio::task::spawn_blocking(move || {
                    crate::session_archive::install_action_token_hook(move || {
                        entered.send(()).unwrap();
                        let _ = paused.recv_timeout(std::time::Duration::from_secs(8));
                    });
                    SessionProjection::new(worker).stream_projection(enrich)
                });
                tokio::time::timeout(std::time::Duration::from_secs(3), ready)
                    .await
                    .unwrap()
                    .unwrap();
                {
                    let _fence = state
                        .projection_lock
                        .try_lock()
                        .expect("token settlement outside fence");
                    if reopen {
                        let mut guard = state.workspace.lock().unwrap();
                        let ws = guard.as_mut().unwrap();
                        ws.metadata = ws.metadata.reopen_with_shared_workspace_memory();
                    } else {
                        crate::test_support::swap_workspace(&state, replacement.path());
                    }
                }
                if !reopen {
                    assert!(
                        old_lease.upgrade().is_none(),
                        "token must not retain strong workspace lease"
                    );
                }
                release.send(()).unwrap();
                let result = projection.await.unwrap();
                assert!(
                    matches!(result, Err(super::ProjectionError::WorkspaceChanged(_))),
                    "replaced exact owner may not return old token"
                );
                let new = SessionProjection::new(state)
                    .stream_projection(enrich)
                    .unwrap();
                if reopen {
                    assert_eq!(new.infos.len(), 1);
                    assert!(new.infos[0].organization.session_action_token.is_some());
                } else {
                    assert!(new.infos.is_empty());
                }
            }
        }
    }

    #[test]
    fn archived_exclude_skips_git_and_token_work_and_preserves_retained_rows() {
        let dir = tempfile::tempdir().unwrap();
        let kept_repo = dir.path().join("kept-repo");
        let archived_repo = dir.path().join("archived-repo");
        std::fs::create_dir_all(&kept_repo).unwrap();
        std::fs::create_dir_all(&archived_repo).unwrap();
        git2::Repository::init(&kept_repo).unwrap();
        git2::Repository::init(&archived_repo).unwrap();

        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let ws_guard = state.workspace.lock().unwrap();
            let ws = ws_guard.as_ref().unwrap();
            let mut kept = test_session_metadata(
                "kept-session",
                "Kept",
                dir.path().display().to_string(),
                "ended",
                "2026-06-28T09:00:00Z",
                "2026-06-28T09:00:00Z",
            );
            kept.cwd = kept_repo.display().to_string();
            kept.lifecycle_phase = "ended".into();
            kept.lifecycle = "dead".into();
            ws.metadata.write_session(&kept);

            for (id, ts) in [
                ("archived-1", "2026-06-28T11:00:00Z"),
                ("archived-2", "2026-06-28T07:00:00Z"),
                ("archived-3", "2026-06-28T06:00:00Z"),
            ] {
                let mut archived = test_session_metadata(
                    id,
                    id,
                    dir.path().display().to_string(),
                    "ended",
                    ts,
                    ts,
                );
                archived.cwd = archived_repo.display().to_string();
                archived.lifecycle_phase = "ended".into();
                archived.lifecycle = "dead".into();
                ws.metadata.write_session(&archived);
                ws.metadata
                    .organization
                    .write(id, ts, crate::session_archive::SessionState::Archived)
                    .unwrap();
            }
        }

        super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.set(0));
        let filtered = SessionProjection::new(state.clone())
            .list_excluding_archived()
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "kept-session");
        assert!(filtered[0].organization.session_action_token.is_some());
        assert_eq!(
            super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.get()),
            1,
            "archived rows must not settle deferred HMAC action tokens under archived=exclude"
        );

        let canonical_kept = kept_repo.canonicalize().unwrap();
        let canonical_archived = archived_repo.canonicalize().unwrap();
        let cached_roots: Vec<std::path::PathBuf> = state
            .git_context_cache
            .lock()
            .unwrap()
            .entries
            .keys()
            .filter_map(|path| path.canonicalize().ok())
            .collect();
        assert!(
            cached_roots.contains(&canonical_kept),
            "kept session worktree should be git-enriched"
        );
        assert!(
            !cached_roots.contains(&canonical_archived),
            "archived-only worktree should not be git-enriched under archived=exclude"
        );
        let full = SessionProjection::new(state.clone()).list().unwrap();
        assert_eq!(full.len(), 4);
        let kept_from_full = full
            .into_iter()
            .find(|row| row.id == "kept-session")
            .unwrap();
        assert_eq!(
            serde_json::to_value(&filtered[0]).unwrap(),
            serde_json::to_value(kept_from_full).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn deferred_action_token_error_never_fabricates_token() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let path = cold_organization_record(&state, dir.path());
        std::fs::write(path, b"malformed synthetic record").unwrap();
        super::EAGER_TOKEN_BENCH.with(|eager| eager.set(true));
        let baseline = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap()
            .infos;
        super::EAGER_TOKEN_BENCH.with(|eager| eager.set(false));
        let deferred = SessionProjection::new(state)
            .stream_projection(false)
            .unwrap()
            .infos;
        assert_eq!(
            super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.get()),
            0
        );
        assert_eq!(baseline, deferred);
        assert!(deferred[0].organization.session_state_error.is_some());
        assert!(deferred[0].organization.session_action_token.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn deferred_action_token_warm_hit_uses_exact_cached_value() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        cold_organization_record(&state, dir.path());
        let before = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap()
            .infos;
        assert_eq!(
            super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.get()),
            1
        );
        crate::session_archive::install_action_token_hook(|| {
            panic!("warm hit should not settle a token miss")
        });
        let after = SessionProjection::new(state)
            .stream_projection(false)
            .unwrap()
            .infos;
        assert!(crate::session_archive::take_action_token_hook().is_some());
        assert_eq!(
            super::DEFERRED_TOKEN_SETTLEMENTS.with(|count| count.get()),
            0
        );
        assert_eq!(before, after);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn deferred_action_token_remains_stale_after_runtime_or_creation_replacement() {
        use crate::runtime::session_runtime::SessionRuntime;
        use crate::session_application::session_actions::{SessionAction, SessionActionRequest};
        use crate::session_application::{SessionApplication, SessionError};
        for runtime_change in [false, true] {
            let (dir, state, _commands) = input_fixture();
            let id = if runtime_change {
                "lag-test"
            } else {
                "cold-record"
            };
            if runtime_change {
                let mut meta = test_session_metadata(
                    id,
                    "Known",
                    dir.path().display().to_string(),
                    "running",
                    "now",
                    "now",
                );
                meta.cwd = dir.path().display().to_string();
                meta.lifecycle = "alive".into();
                meta.lifecycle_phase = "active".into();
                meta.connectivity = "online".into();
                meta.terminal_outcome = None;
                meta.final_observed_status_snapshot = None;
                state
                    .workspace
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .metadata
                    .write_session(&meta);
            } else {
                cold_organization_record(&state, dir.path());
            }
            let before = SessionProjection::new(state.clone())
                .stream_projection(false)
                .unwrap()
                .infos
                .into_iter()
                .find(|row| row.id == id)
                .unwrap()
                .organization;
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .organization
                .reset_projection_cache_for_test();
            let (entered, ready) = tokio::sync::oneshot::channel();
            let (release, paused) = std::sync::mpsc::channel();
            let worker = state.clone();
            let projection = tokio::task::spawn_blocking(move || {
                crate::session_archive::install_action_token_hook(move || {
                    entered.send(()).unwrap();
                    let _ = paused.recv_timeout(std::time::Duration::from_secs(8));
                });
                SessionProjection::new(worker).stream_projection(false)
            });
            tokio::time::timeout(std::time::Duration::from_secs(3), ready)
                .await
                .unwrap()
                .unwrap();
            {
                let _fence = state
                    .projection_lock
                    .try_lock()
                    .expect("token settlement outside projection");
                if runtime_change {
                    let (runtime, _receiver) = SessionRuntime::live(24, 80);
                    state.sessions.lock().unwrap().get_mut(id).unwrap().runtime = runtime;
                } else {
                    let ws = state.workspace.lock().unwrap();
                    let store = &ws.as_ref().unwrap().metadata;
                    let mut replacement = store.read_session(id).unwrap();
                    replacement.created_at = "2026-12-11T00:00:00Z".into();
                    store.write_session(&replacement);
                }
            }
            release.send(()).unwrap();
            let captured = projection
                .await
                .unwrap()
                .unwrap()
                .infos
                .into_iter()
                .find(|row| row.id == id)
                .unwrap()
                .organization;
            assert_eq!(captured, before);
            let stale = SessionApplication::new(state.clone())
                .session_action(
                    id,
                    SessionActionRequest {
                        action: SessionAction::Favorite,
                        token: captured.session_action_token.unwrap(),
                    },
                )
                .await;
            assert_eq!(
                stale.unwrap_err(),
                SessionError::ConflictWithMessage("Session changed; refresh and try again")
            );
            let current = SessionProjection::new(state)
                .stream_projection(false)
                .unwrap()
                .infos
                .into_iter()
                .find(|row| row.id == id)
                .unwrap()
                .organization;
            assert_ne!(current.session_action_token, before.session_action_token);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cold_organization_prepares_exact_current_record_and_skips_warm_refresh() {
        use crate::session_archive::{take_prepared_organization_reuses, SessionState};
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        cold_organization_record(&state, dir.path());
        let projection = SessionProjection::new(state);
        crate::session_archive::take_organization_file_opens();
        let first = projection.stream_projection(false).unwrap();
        assert_eq!(crate::session_archive::take_organization_file_opens(), 1);
        let (reads, bytes, retained) = super::cold_decode::testing::take_organization_reads();
        assert_eq!(reads, 1);
        assert!(bytes > 0);
        assert_eq!(bytes, retained);
        assert_eq!(
            first.infos[0].organization.session_state,
            Some(SessionState::Archived)
        );
        assert_eq!(
            take_prepared_organization_reuses(),
            1,
            "cold organization decode should be reused only after authoritative read"
        );
        let warm = projection.stream_projection(false).unwrap();
        assert_eq!(warm.infos[0].organization, first.infos[0].organization);
        assert_eq!(take_prepared_organization_reuses(), 0);
        assert_eq!(
            super::cold_decode::testing::take_organization_reads(),
            (0, 0, 0)
        );
        assert_eq!(crate::session_archive::take_organization_file_opens(), 0);
    }

    #[cfg(unix)]
    fn apply_cold_organization_mutation(
        case: &str,
        path: &std::path::Path,
        stamp: std::time::SystemTime,
        state: &Arc<crate::AppState>,
    ) {
        use crate::session_archive::SessionState;

        match case {
            "revision" | "creation" => {
                let before = std::fs::read_to_string(path).unwrap();
                let after = if case == "revision" {
                    before.replacen("\"revision\":1", "\"revision\":2", 1)
                } else {
                    before.replacen("2026-11-30T10:00:00Z", "2026-11-29T10:00:00Z", 1)
                };
                assert_ne!(before, after);
                assert_eq!(before.len(), after.len());
                std::fs::write(path, after).unwrap();
                std::fs::File::open(path)
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(stamp))
                    .unwrap();
            }
            "deleted" => std::fs::remove_file(path).unwrap(),
            "malformed" => std::fs::write(path, b"{").unwrap(),
            "owner" => {
                let mut workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_mut().unwrap();
                ws.metadata.organization = Arc::new(
                    crate::session_archive::OrganizationStore::new(&ws.metadata.root_path()),
                );
            }
            "reader" => {
                let mut workspace = state.workspace.lock().unwrap();
                let ws = workspace.as_mut().unwrap();
                ws.metadata = ws.metadata.reopen_with_shared_workspace_memory();
            }
            "cached" => {
                let workspace = state.workspace.lock().unwrap();
                let store = &workspace.as_ref().unwrap().metadata.organization;
                assert_eq!(
                    store
                        .project(
                            "cold-record",
                            "2026-11-30T10:00:00Z",
                            true,
                            false,
                            "remembered"
                        )
                        .session_state,
                    Some(SessionState::Archived)
                );
            }
            _ => {}
        }
    }

    #[cfg(unix)]
    fn assert_cold_organization_case(case: &str) {
        use crate::session_archive::{
            take_organization_file_opens, take_prepared_organization_reuses, SessionState,
        };

        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let path = cold_organization_record(&state, dir.path());
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        if case == "young" {
            std::fs::File::open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::now()))
                .unwrap();
        }
        if case == "unleased" {
            state.workspace.lock().unwrap().as_mut().unwrap().lease = None;
        }
        take_organization_file_opens();
        let projection = SessionProjection::new(state.clone());
        let result = projection
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |_| {
                    let (reads, bytes, retained) =
                        super::cold_decode::testing::take_organization_reads();
                    assert_eq!(
                        reads,
                        usize::from(!["young", "unleased"].contains(&case)),
                        "{case} preparation"
                    );
                    assert_eq!(bytes, retained, "only valid candidates in this fixture");
                    apply_cold_organization_mutation(case, &path, stamp, &state);
                },
            )
            .unwrap();
        let opens = take_organization_file_opens();
        assert_eq!(take_prepared_organization_reuses(), 0, "{case} reuse");
        let projected = &result.infos[0].organization;
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .organization
            .clone();
        let expected = store.project(
            "cold-record",
            "2026-11-30T10:00:00Z",
            true,
            false,
            "remembered",
        );
        assert!(
            projected == &expected,
            "{case} current action precondition and state"
        );
        if case == "malformed" {
            assert!(
                projected.session_state_error.is_some() && projected.session_action_token.is_none()
            );
        } else if ["deleted", "creation"].contains(&case) {
            assert_eq!(projected.session_state, Some(SessionState::Closed));
        } else {
            assert_eq!(projected.session_state, Some(SessionState::Archived));
        }
        if case == "revision" {
            assert_eq!(
                store
                    .read_details("cold-record", "2026-11-30T10:00:00Z", true, false)
                    .unwrap()
                    .revision,
                2
            );
        }
        if case == "cached" {
            assert_eq!(opens, 1, "one open by observe, none by projection");
        }
    }

    #[cfg(unix)]
    #[test]
    fn cold_organization_uses_authoritative_bytes_cache_and_owner() {
        for case in [
            "revision",
            "deleted",
            "malformed",
            "creation",
            "owner",
            "reader",
            "cached",
            "young",
            "unleased",
        ] {
            assert_cold_organization_case(case);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_uses_current_bytes_after_same_length_and_mtime_edit() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let path = cold_record(&state, dir.path());
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        let snapshot = SessionProjection::new(state)
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 1);
                    let before = std::fs::read_to_string(&path).unwrap();
                    let after = before.replacen("\"Before\"", "\"Latest\"", 1);
                    assert_ne!(before, after);
                    assert_eq!(before.len(), after.len());
                    std::fs::write(&path, after).unwrap();
                    std::fs::File::open(&path)
                        .unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(stamp))
                        .unwrap();
                },
            )
            .unwrap();
        assert_eq!(snapshot.infos[0].label, "Latest");
        assert_eq!(super::cold_decode::testing::take_reuses(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_uses_exact_match_and_skips_warm_projection() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        cold_record(&state, dir.path());
        let projection = SessionProjection::new(state);
        let first = projection
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| assert_eq!(prepared, 1),
            )
            .unwrap();
        let warm = projection
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| assert_eq!(prepared, 0),
            )
            .unwrap();
        assert_eq!(super::cold_decode::testing::take_reuses(), 1);
        assert_eq!(warm.infos[0].label, first.infos[0].label);
        assert_eq!(warm.infos[0].provenance, first.infos[0].provenance);
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_does_not_credit_a_reopened_reader_with_the_same_lease() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        cold_record(&state, dir.path());
        let projection = SessionProjection::new(state.clone());
        let snapshot = projection
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 1);
                    let mut workspace = state.workspace.lock().unwrap();
                    let ws = workspace.as_mut().unwrap();
                    let reader = ws.metadata.session_reader();
                    ws.metadata = ws.metadata.reopen_with_shared_workspace_memory();
                    assert!(!Arc::ptr_eq(&reader, &ws.metadata.session_reader()));
                },
            )
            .unwrap();
        assert_eq!(snapshot.infos[0].label, "Before");
        assert_eq!(super::cold_decode::testing::take_reuses(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_preserves_deletion_and_strict_read_error() {
        for corrupt in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let state = crate::test_support::test_app_state_with_workspace(dir.path());
            let path = cold_record(&state, dir.path());
            let result = SessionProjection::new(state).prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 1);
                    if corrupt {
                        std::fs::write(&path, b"{").unwrap();
                    } else {
                        std::fs::remove_file(&path).unwrap();
                    }
                },
            );
            if corrupt {
                assert!(result.is_err());
            } else {
                assert!(result.unwrap().infos.is_empty());
            }
            assert_eq!(super::cold_decode::testing::take_reuses(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_leaves_new_live_runtime_authoritative() {
        let (dir, state, _commands) = input_fixture();
        cold_organization_record(&state, dir.path());
        let identity = state.sessions.lock().unwrap()["lag-test"]
            .runtime
            .identity();
        let result = SessionProjection::new(state.clone())
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 1);
                    assert_eq!(super::cold_decode::testing::take_organization_reads().0, 1);
                    {
                        let mut sessions = state.sessions.lock().unwrap();
                        let mut handle = sessions.remove("lag-test").unwrap();
                        handle.info.id = "cold-record".into();
                        sessions.insert("cold-record".into(), handle);
                    }
                    let workspace = state.workspace.lock().unwrap();
                    let store = &workspace.as_ref().unwrap().metadata;
                    let mut current = store
                        .try_read_revisioned_session("cold-record")
                        .unwrap()
                        .unwrap()
                        .metadata;
                    current.status = "running".into();
                    current.lifecycle_phase = "active".into();
                    current.lifecycle = "alive".into();
                    current.connectivity = "live".into();
                    current.terminal_outcome = None;
                    store.write_session(&current);
                },
            )
            .unwrap();
        assert_eq!(result.infos.len(), 1);
        assert_eq!(result.infos[0].memory_state, MemoryState::Live);
        assert_eq!(
            crate::session_archive::take_prepared_organization_reuses(),
            1
        );
        assert_eq!(
            result.infos[0].organization.session_state,
            Some(crate::session_archive::SessionState::Active)
        );
        let workspace = state.workspace.lock().unwrap();
        let sessions = state.sessions.lock().unwrap();
        let key =
            crate::session_application::session_actions::runtime_key(sessions.get("cold-record"));
        assert!(
            result.infos[0].organization
                == workspace.as_ref().unwrap().metadata.organization.project(
                    "cold-record",
                    &result.infos[0].created_at,
                    false,
                    true,
                    &key
                )
        );
        assert_eq!(super::cold_decode::testing::take_reuses(), 0);
        assert_eq!(
            result.locations["cold-record"]
                .as_ref()
                .unwrap()
                .runtime
                .as_ref(),
            Some(&identity)
        );
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_hydrates_exact_bytes_with_authoritative_mtime() {
        use std::time::{Duration, SystemTime};

        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let path = cold_record(&state, dir.path());
        let new_modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let result = SessionProjection::new(state)
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 1);
                    std::fs::File::open(&path)
                        .unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(new_modified))
                        .unwrap();
                },
            )
            .unwrap();
        assert_eq!(super::cold_decode::testing::take_reuses(), 1);
        assert_eq!(
            result.infos[0].provenance.work_metadata_updated_at,
            Some(chrono::DateTime::<chrono::Utc>::from(new_modified).to_rfc3339())
        );
    }

    #[cfg(unix)]
    #[test]
    fn cold_preparation_skips_unleased_store_and_preserves_established_directory_error() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let path = cold_record(&state, dir.path());
        state.workspace.lock().unwrap().as_mut().unwrap().lease = None;
        let projection = SessionProjection::new(state);
        let result = projection
            .prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| assert_eq!(prepared, 0),
            )
            .unwrap();
        assert_eq!(result.infos[0].label, "Before");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        assert!(projection.stream_projection(false).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cold_preparation_busy_fallback_preserves_input_and_new_workspace_refresh() {
        let (dir, state, mut commands) = input_fixture();
        cold_organization_record(&state, dir.path());
        let old_org = Arc::downgrade(
            &state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .organization,
        );
        let old_lease = {
            let workspace = state.workspace.lock().unwrap();
            Arc::downgrade(workspace.as_ref().unwrap().lease.as_ref().unwrap())
        };
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, paused) = std::sync::mpsc::channel();
        let old_state = state.clone();
        let original = tokio::task::spawn_blocking(move || {
            SessionProjection::new(old_state).prepare_projection_using(
                |_, _| Default::default(),
                false,
                true,
                || {
                    entered.send(()).unwrap();
                    let _ = paused.recv_timeout(std::time::Duration::from_secs(8));
                },
                |prepared| {
                    assert_eq!(prepared, 1);
                    assert_eq!(super::cold_decode::testing::take_organization_reads().0, 1);
                },
            )
        });
        let limit = std::time::Duration::from_secs(4);
        tokio::time::timeout(limit, ready).await.unwrap().unwrap();

        let input_state = state.clone();
        let input = tokio::spawn(async move {
            crate::runtime::terminal_runtime::submit_approved_input(
                &input_state,
                "lag-test",
                "x".into(),
            )
            .await
        });
        let crate::runtime::session_runtime::RuntimeCommand::Input {
            data,
            accepted: Some(ack),
            ..
        } = tokio::time::timeout(limit, commands.recv())
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("accepted input command")
        };
        assert_eq!(data, "x");
        ack.send(Ok(())).unwrap();
        assert!(tokio::time::timeout(limit, input)
            .await
            .unwrap()
            .unwrap()
            .is_ok());

        assert!(state.sessions.lock().unwrap()["lag-test"]
            .capacity
            .control_revision()
            .is_some_and(|revision| revision > 0));
        {
            let _fence = state.projection_lock.lock().unwrap();
            crate::test_support::swap_workspace(&state, dir.path());
        }
        assert!(
            old_lease.upgrade().is_none(),
            "optional read must release its lease"
        );
        assert!(
            old_org.upgrade().is_none(),
            "optional preparation must not retain organization owner"
        );
        let path = cold_record(&state, dir.path());
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let after = before.replacen("\"Before\"", "\"Latest\"", 1);
        assert_ne!(before, after);
        std::fs::write(&path, after).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(stamp))
            .unwrap();
        let new_state = state.clone();
        let fallback = tokio::task::spawn_blocking(move || {
            SessionProjection::new(new_state).prepare_projection_with_cold_hook(
                |_, _| Default::default(),
                false,
                |prepared| {
                    assert_eq!(prepared, 0);
                    assert_eq!(
                        super::cold_decode::testing::take_organization_reads(),
                        (0, 0, 0)
                    );
                },
            )
        });
        let current = tokio::time::timeout(limit, fallback)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(current.infos.iter().any(|info| info.id == "cold-record"
            && info.label == "Latest"
            && info.organization.session_state
                == Some(crate::session_archive::SessionState::Archived)));
        release.send(()).unwrap();
        assert!(matches!(
            original.await.unwrap(),
            Err(super::ProjectionError::WorkspaceChanged(_))
        ));
    }

    #[tokio::test]
    async fn status_projection_reuses_remembered_location_without_rereading() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "remembered-location";
        let mut metadata = test_session_metadata(
            id,
            "Remembered",
            dir.path().to_str().unwrap(),
            "ended",
            "2026-11-19T10:00:00Z",
            "2026-11-19T10:00:00Z",
        );
        git2::Repository::init(dir.path()).unwrap();
        metadata.cwd = dir.path().to_str().unwrap().into();
        metadata.worktree_binding = Some(
            crate::session_location::WorktreeBinding::resolve(&metadata.cwd, &metadata.cwd)
                .unwrap(),
        );
        let path = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&metadata);
            store.sessions_dir().join(format!("{id}.json"))
        };
        let mut reread = crate::metadata::session_reader::testing::hold_nth_read(&path, 1);
        let projection_state = state.clone();
        let mut projection = tokio::task::spawn_blocking(move || {
            SessionProjection::new(projection_state).stream_projection(false)
        });
        let result = tokio::select! {
            _ = reread.entered() => None,
            result = &mut projection => Some(result.unwrap().unwrap()),
        };
        drop(reread);
        let Some(result) = result else {
            projection.await.unwrap().unwrap();
            panic!("status refresh reread the remembered session for its location");
        };
        let fresh = super::LocationInputs::capture(&state, id);
        assert!(fresh.is_some());
        assert_eq!(result.locations.get(id), Some(&fresh));
    }

    #[test]
    fn remembered_cache_reuses_unchanged_metadata_allocation() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().metadata;
        let id = "unchanged";
        let metadata = test_session_metadata(
            id,
            "Original label",
            dir.path().display().to_string(),
            "ended",
            "2026-11-19T10:00:00Z",
            "2026-11-19T10:00:00Z",
        );
        store.write_session(&metadata);
        std::fs::OpenOptions::new()
            .write(true)
            .open(store.sessions_dir().join(format!("{id}.json")))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(10))
            .unwrap();

        let mut cache = std::collections::HashMap::new();
        super::read_remembered_sessions(store, &mut cache, None).unwrap();
        let original = cache[id].metadata.label.as_ptr();
        let mut result = super::read_remembered_sessions(store, &mut cache, None).unwrap();
        assert_eq!(cache[id].metadata.label.as_ptr(), original);
        assert!(Arc::ptr_eq(&result[0], &cache[id].metadata));
        Arc::make_mut(&mut result[0]).label = "Changed returned copy".into();
        assert_eq!(cache[id].metadata.label, "Original label");

        let invalid = store.sessions_dir().join("invalid.json");
        std::fs::write(&invalid, "not JSON").unwrap();
        assert!(super::read_remembered_sessions(store, &mut cache, None).is_err());
        assert_eq!(cache[id].metadata.label.as_ptr(), original);
        std::fs::remove_file(invalid).unwrap();
        assert_eq!(
            super::read_remembered_sessions(store, &mut cache, None).unwrap()[0].label,
            "Original label"
        );
    }

    #[test]
    #[ignore = "manual populated remembered-session refresh benchmark"]
    fn benchmark_unchanged_remembered_cache() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let count = 833;
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            for i in 0..count {
                let id = format!("history-{i}");
                let mut metadata = test_session_metadata(
                    &id,
                    "Synthetic remembered session",
                    dir.path().display().to_string(),
                    "ended",
                    "2026-11-19T10:00:00Z",
                    "2026-11-19T10:00:00Z",
                );
                metadata.summary = Some("Synthetic session summary. ".repeat(16));
                store.write_session(&metadata);
                if i < 824 {
                    store
                        .organization
                        .write(
                            &id,
                            "2026-11-19T10:00:00Z",
                            crate::session_archive::SessionState::Archived,
                        )
                        .unwrap();
                }
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(store.sessions_dir().join(format!("{id}.json")))
                    .unwrap()
                    .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
                    .unwrap();
            }
        }
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut cache = std::collections::HashMap::new();
            assert_eq!(
                super::read_remembered_sessions(store, &mut cache, None)
                    .unwrap()
                    .len(),
                count
            );
            super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.set(0));
            for _ in 0..5 {
                let start = std::time::Instant::now();
                for _ in 0..20 {
                    std::hint::black_box(
                        super::read_remembered_sessions(store, &mut cache, None).unwrap(),
                    );
                }
                println!(
                    "remembered_scan_ms={:.3}",
                    start.elapsed().as_secs_f64() * 1000.0 / 20.0
                );
            }
            assert_eq!(
                super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.get()),
                0
            );
        }
        let first = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        assert_eq!(first.infos.len(), count);
        super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.set(0));
        for _ in 0..5 {
            let start = std::time::Instant::now();
            for _ in 0..20 {
                std::hint::black_box(
                    SessionProjection::new(state.clone())
                        .stream_projection(false)
                        .unwrap(),
                );
            }
            println!(
                "workspace_projection_ms={:.3}",
                start.elapsed().as_secs_f64() * 1000.0 / 20.0
            );
        }
        assert_eq!(
            super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.get()),
            0
        );
    }

    #[tokio::test]
    async fn aged_remembered_sessions_reuse_stat_cache_for_refresh_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "aged-remembered";
        let mut metadata = test_session_metadata(
            id,
            "Initial label",
            dir.path().to_str().unwrap(),
            "ended",
            "2026-11-19T10:00:00Z",
            "2026-11-19T10:00:00Z",
        );
        metadata.cwd = dir.path().to_str().unwrap().into();
        metadata.worktree_binding = Some(
            crate::session_location::WorktreeBinding::resolve(&metadata.cwd, &metadata.cwd)
                .unwrap(),
        );
        let path = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&metadata);
            store.sessions_dir().join(format!("{id}.json"))
        };
        let old_time = std::time::SystemTime::now() - std::time::Duration::from_secs(10);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        // Warm the session directory cache with one enriched projection.
        let initial = SessionProjection::new(state.clone())
            .stream_projection(true)
            .unwrap();
        assert_eq!(initial.infos.len(), 1);
        assert_eq!(initial.infos[0].label, "Initial label");

        // A subsequent enriched projection must not re-read the aged unchanged file via
        // either SessionReader or read_remembered_sessions.
        let mut reread = crate::metadata::session_reader::testing::hold_nth_read(&path, 1);
        let projection_state = state.clone();
        let mut projection = tokio::task::spawn_blocking(move || {
            super::REMEMBERED_SESSION_DISK_READS.with(|count| count.set(0));
            let result = SessionProjection::new(projection_state).stream_projection(true);
            let disk_reads = super::REMEMBERED_SESSION_DISK_READS.with(|count| count.get());
            (result, disk_reads)
        });
        let second = tokio::select! {
            _ = reread.entered() => None,
            result = &mut projection => Some(result.unwrap()),
        };
        drop(reread);
        let Some((second_result, disk_reads)) = second else {
            projection.await.unwrap().0.unwrap();
            panic!(
                "enriched projection re-read unchanged aged remembered session via SessionReader"
            );
        };
        let second = second_result.unwrap();
        assert_eq!(
            disk_reads, 0,
            "unchanged aged remembered session must hit the stat cache instead of re-parsing disk"
        );
        assert_eq!(second.infos[0].label, "Initial label");

        // Updating the aged session file must be observed immediately.
        metadata.label = "Updated label".into();
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&metadata);
        }
        let updated = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        assert_eq!(updated.infos[0].label, "Updated label");

        // In-place corruption must still fail closed rather than serving stale cached data.
        std::fs::write(&path, b"not json").unwrap();
        assert!(SessionProjection::new(state.clone())
            .stream_projection(false)
            .is_err());

        // Deletion must remove the session from subsequent projections.
        std::fs::remove_file(&path).unwrap();
        let after_delete = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        assert!(after_delete.infos.is_empty());
    }

    #[test]
    fn fresh_remembered_session_inside_racy_window_rereads_even_with_same_length() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let id = "fresh-racy";
        let metadata = test_session_metadata(
            id,
            "Alpha",
            dir.path().to_str().unwrap(),
            "ended",
            "2026-11-19T10:00:00Z",
            "2026-11-19T10:00:00Z",
        );
        let path = {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            store.write_session(&metadata);
            store.sessions_dir().join(format!("{id}.json"))
        };
        let first = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        assert_eq!(first.infos[0].label, "Alpha");
        assert!(
            !state
                .session_directory_state
                .lock()
                .unwrap()
                .cached_sessions
                .contains_key(id),
            "fresh file inside racy-stat window must not be inserted into stat cache"
        );

        // Overwrite in-place with an identical byte length inside the racy-mtime window.
        let original = std::fs::read_to_string(&path).unwrap();
        let replaced = original.replacen("\"Alpha\"", "\"Bravo\"", 1);
        assert_eq!(original.len(), replaced.len());
        std::fs::write(&path, replaced).unwrap();

        let second = SessionProjection::new(state.clone())
            .stream_projection(false)
            .unwrap();
        assert_eq!(second.infos[0].label, "Bravo");
    }

    #[test]
    fn status_projection_does_not_inspect_repository_or_resolve_plans() {
        let (dir, state, _receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        crate::branch_documents::REPOSITORY_OPENS.with(|n| n.set(0));
        let prepared = SessionProjection::new(state)
            .stream_projection(false)
            .unwrap();
        assert_eq!(prepared.infos.len(), 1);
        assert!(prepared.infos[0].branch.is_none());
        assert!(prepared.infos[0].plan_documents.is_none());
        assert_eq!(
            crate::branch_documents::REPOSITORY_OPENS.with(|n| n.get()),
            0
        );
        assert!(prepared.locations.contains_key("lag-test"));
    }

    #[tokio::test]
    async fn overlapping_session_requests_wait_for_capacity_analysis_without_holding_input_fence() {
        use axum::response::IntoResponse;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let first_state = state.clone();
        let first = std::thread::spawn(move || {
            SessionProjection::new(first_state).list_with_capacity_analysis(|cache, inputs| {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                cache.analyze(inputs)
            })
        });
        entered_rx.await.unwrap();

        let second_state = state.clone();
        let mut second = tokio::spawn(async move {
            crate::http::session_handlers::list_sessions(
                axum::extract::State(second_state),
                axum::extract::Query(Default::default()),
            )
            .await
            .into_response()
        });
        let early_response = tokio::time::timeout(Duration::from_millis(100), &mut second).await;
        let input_fence_available = state.projection_lock.try_lock().is_ok();
        release_tx.send(()).unwrap();
        first.join().unwrap().unwrap();
        let response = match early_response {
            Ok(response) => response.unwrap(),
            Err(_) => tokio::time::timeout(Duration::from_secs(5), second)
                .await
                .unwrap()
                .unwrap(),
        };

        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert!(
            input_fence_available,
            "waiting must not hold the terminal input fence"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!([])
        );
    }

    #[test]
    fn acknowledged_input_excludes_capacity_commit_until_bookkeeping_finishes() {
        use std::time::Duration;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(1)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (_dir, state, mut receiver) = input_fixture();
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut("lag-test").unwrap();
                handle.info.harness_id = Some("opencode".into());
                handle.info.harness = Some("opencode".into());
                handle.output_buffer.push("usage limit reached".into());
            }
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let (done_tx, done_rx) = tokio::sync::oneshot::channel();
            let projection_state = state.clone();
            let projection = std::thread::spawn(move || {
                let result = SessionProjection::new(projection_state).list_with_capacity_analysis(
                    |cache, inputs| {
                        let prepared = cache.analyze(inputs);
                        let _ = entered_tx.send(());
                        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                        prepared
                    },
                );
                let _ = done_tx.send(result);
            });
            entered_rx.await.unwrap();
            let (identity, sender) = {
                let sessions = state.sessions.lock().unwrap();
                (
                    sessions["lag-test"].runtime.identity(),
                    sessions["lag-test"].runtime.control_tx.clone(),
                )
            };
            let input_state = state.clone();
            let owner = tokio::spawn(async move {
                crate::runtime::terminal_runtime::submit_approved_input_to_runtime(
                    &input_state,
                    "lag-test",
                    &identity,
                    &sender,
                    "x".into(),
                )
                .await
            });
            let command = tokio::time::timeout(Duration::from_secs(3), receiver.recv())
                .await
                .unwrap()
                .unwrap();
            let crate::runtime::session_runtime::RuntimeCommand::Input {
                accepted: Some(ack),
                ..
            } = command
            else {
                panic!("expected input");
            };
            // One blocking worker: preparation has completed before this barrier,
            // and acknowledged-input bookkeeping cannot run until we release it.
            let (blocked_tx, blocked_rx) = tokio::sync::oneshot::channel();
            let (unblock_tx, unblock_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                let _ = blocked_tx.send(());
                unblock_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            });
            blocked_rx.await.unwrap();
            ack.send(Ok(())).unwrap();
            release_tx.send(()).unwrap();
            let result = tokio::time::timeout(Duration::from_secs(3), done_rx).await;
            let before = state.sessions.lock().unwrap()["lag-test"].capacity.clone();
            unblock_tx.send(()).unwrap();
            blocker.await.unwrap();
            let delivered = owner.await.unwrap();
            projection.join().unwrap();
            assert!(delivered.is_ok());
            assert_eq!(
                result.unwrap().unwrap().unwrap()[0].at_usage_limit,
                Some(false)
            );
            assert!(!before.at_usage_limit_latched);
            assert_eq!(
                before.control_revision(),
                Some(0),
                "bookkeeping was held after delivery"
            );
            assert!(
                state.sessions.lock().unwrap()["lag-test"]
                    .capacity
                    .control_revision()
                    .unwrap()
                    > 0
            );
        });
    }

    #[test]
    fn recovered_capacity_restores_authoritative_attention_in_the_same_list() {
        for hook_clear in [false, true] {
            let (_dir, state, _receiver) = input_fixture();
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut("lag-test").unwrap();
                handle.info.harness_id = Some("opencode".into());
                handle.info.harness = Some("opencode".into());
                handle.info.attention = Some("working".into());
                handle.output_buffer.push("usage limit reached".into());
                handle.capacity.record_output(1, 20);
            }
            let mut meta = test_session_metadata(
                "lag-test",
                "Known",
                _dir.path().display().to_string(),
                "running",
                "2026-11-01T00:00:00Z",
                "2026-11-01T00:00:00Z",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "alive".into();
            meta.harness = "opencode".into();
            meta.attention = Some("working".into());
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
            let projection = SessionProjection::new(state.clone());
            let capped = projection.list().unwrap();
            assert_eq!(capped[0].attention.as_deref(), Some("capped"));
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut("lag-test").unwrap();
                if hook_clear {
                    handle.capacity.clear_latch_and_rearm();
                } else {
                    handle
                        .capacity
                        .accepted_input(handle.output_buffer.revision());
                }
                handle.output_buffer.push("ordinary fresh output".into());
                handle.capacity.record_output(1, 20);
            }
            let recovered = projection.list().unwrap();
            assert_eq!(recovered[0].at_usage_limit, Some(false));
            assert_eq!(
                recovered[0].attention.as_deref(),
                Some("working"),
                "hook_clear={hook_clear}"
            );
        }
    }

    #[test]
    fn antigravity_progress_supersedes_only_earlier_quota_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let _receiver = insert_live_session(&state, dir.path(), "agy", "antigravity");
        let projection = SessionProjection::new(state.clone());
        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let append = |text: &str, progress: bool| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("agy").unwrap();
            h.info.attention = Some("working".into());
            h.info.last_output_at = Some("2026-12-19T09:00:00Z".into());
            let revision = h.output_buffer.push(text.into());
            h.scan_buf.push_str(text);
            h.scan_buf.push('\n');
            if progress {
                h.capacity
                    .record_antigravity_progress(revision, h.scan_buf.len() as u64);
            }
            h.capacity.record_output(1, text.len() as u64 + 1);
        };
        append(quota, false);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
        append("ordinary redraw", false);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
        append("completed", true);
        let recovered = projection.list().unwrap().remove(0);
        assert_eq!(recovered.at_usage_limit, Some(false));
        assert!(recovered.usage_limit_evidence.is_none());
        assert!(recovered.usage_limit_latched_at.is_none());
        append("completed", true);
        append(quota, false);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
    }

    #[test]
    fn stale_badge_antigravity_redraw_cannot_recover_a_cleared_quota_from_scrollback() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let _receiver = insert_live_session(&state, dir.path(), "agy", "antigravity");
        let projection = SessionProjection::new(state.clone());
        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let append = |text: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("agy").unwrap();
            let rows: Vec<_> = text.lines().map(str::to_owned).collect();
            for line in crate::peon::rejoin_hard_wrapped_rows_streaming(&mut None, &rows, 100) {
                h.output_buffer.push(line);
            }
            h.scan_buf.push_str(text);
            h.scan_buf.push('\n');
            h.capacity
                .record_output(rows.len() as u64, text.len() as u64 + 1);
        };
        append(quota);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
        crate::runtime::terminal_runtime::record_terminal_input(&state, "agy", "retry\r");
        append("\n\nworking again");
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(false));

        crate::runtime::terminal_runtime::record_terminal_input(&state, "agy", "\x1b[I");
        // Blank physical rows are skipped by the logical output buffer.
        append("\n\nterminal repaint");
        let clear = projection.list().unwrap().remove(0);
        assert_eq!(clear.at_usage_limit, Some(false));
        assert!(clear.usage_limit_evidence.is_none());
        append(quota);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));
    }

    #[test]
    fn antigravity_draft_keystrokes_do_not_clear_capped_until_enter_is_submitted() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let mut meta = test_session_metadata(
                "agy",
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = "antigravity".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
        }
        let _receiver = insert_live_session(&state, dir.path(), "agy", "antigravity");
        let projection = SessionProjection::new(state.clone());
        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let append = |text: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("agy").unwrap();
            h.info.last_output_at = Some("2027-01-02T07:29:00Z".into());
            h.output_buffer.push(text.into());
            h.scan_buf.push_str(text);
            h.scan_buf.push('\n');
            h.capacity.record_output(1, text.len() as u64 + 1);
        };
        append(quota);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));

        // Unsubmitted draft characters, backspace, cursor keys, and bracketed pastes
        // must not arm a recheck or clear Capped on echoed bytes.
        for draft in [
            "w",
            "hy?",
            "\x7f",
            "\x1b[D",
            "\x1b[200~pasted line 1\npasted line 2\x1b[201~",
        ] {
            crate::runtime::terminal_runtime::record_terminal_input(&state, "agy", draft);
            append("echoed draft");
            assert_eq!(
                projection.list().unwrap()[0].at_usage_limit,
                Some(true),
                "unsubmitted input {draft:?} must not clear Capped"
            );
        }

        // Submitting Enter arms the recheck; subsequent clean output clears Capped.
        crate::runtime::terminal_runtime::record_terminal_input(&state, "agy", "\r");
        append("working again");
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(false));
    }

    #[test]
    fn antigravity_work_signal_advances_recheck_past_pre_work_tui_repaint() {
        use crate::runtime::terminal_status::{Profile, Status};

        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let mut meta = test_session_metadata(
                "agy",
                "Known",
                dir.path().display().to_string(),
                "running",
                "now",
                "now",
            );
            meta.harness = "antigravity".into();
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "active".into();
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
        }
        let _receiver = insert_live_session(&state, dir.path(), "agy", "antigravity");
        let generation = {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("agy").unwrap();
            h.info.lifecycle = "alive".into();
            h.info.lifecycle_phase = "active".into();
            h.runtime.terminal_status_profile = Some(Profile::Antigravity);
            h.runtime.run_generation()
        };
        let app = crate::session_application::SessionApplication::new(state.clone());
        let projection = SessionProjection::new(state.clone());
        let quota =
            "⚠ Individual quota reached. Please upgrade your subscription to increase your limits.";
        let append = |text: &str| {
            let mut sessions = state.sessions.lock().unwrap();
            let h = sessions.get_mut("agy").unwrap();
            h.info.last_output_at = Some("2027-01-02T07:29:00Z".into());
            h.output_buffer.push(text.into());
            h.scan_buf.push_str(text);
            h.scan_buf.push('\n');
            h.capacity.record_output(1, text.len() as u64 + 1);
        };

        append(quota);
        assert_eq!(projection.list().unwrap()[0].at_usage_limit, Some(true));

        // User submits Enter (arms recheck at rev1), then the TUI repaints the old quota
        // banner at rev2 before Antigravity emits native Working at rev3.
        crate::runtime::terminal_runtime::record_terminal_input(&state, "agy", "retry\r");
        append(quota);
        assert!(app.apply_terminal_status("agy", generation, Status::Working));
        append("clean turn response");
        assert!(app.apply_terminal_status("agy", generation, Status::Idle));

        let cleared = projection.list().unwrap().remove(0);
        assert_eq!(cleared.at_usage_limit, Some(false));
        assert_eq!(cleared.attention.as_deref(), Some("idle"));
        assert!(cleared.usage_limit_evidence.is_none());
        assert!(cleared.usage_limit_latched_at.is_none());

        // A new quota banner emitted after a subsequent Working signal still latches Capped.
        assert!(app.apply_terminal_status("agy", generation, Status::Working));
        append(quota);
        let relatch = projection.list().unwrap().remove(0);
        assert_eq!(relatch.at_usage_limit, Some(true));
        assert_eq!(relatch.attention.as_deref(), Some("capped"));
    }

    #[test]
    fn antigravity_individual_quota_survives_idle_redraw_without_capping_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let receivers = ["first", "second", "unaffected"]
            .map(|id| insert_live_session(&state, dir.path(), id, "antigravity"));
        let projection = SessionProjection::new(state.clone());
        let banner = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h13m22s.";
        for time in ["2026-12-19T09:00:00Z", "2026-12-19T09:43:00Z"] {
            {
                let mut sessions = state.sessions.lock().unwrap();
                for id in ["first", "second"] {
                    let source = sessions.get_mut(id).unwrap();
                    source.info.attention = Some("idle".into());
                    source.info.last_output_at = Some(time.into());
                    source.output_buffer.push(banner.into());
                    source.capacity.record_output(1, banner.len() as u64);
                }
            }
            let infos = projection.list().unwrap();
            assert_eq!(infos.len(), 3);
            for info in infos {
                if info.id == "unaffected" {
                    assert_eq!(info.at_usage_limit, Some(false));
                } else {
                    assert_eq!(info.attention.as_deref(), Some("capped"));
                    assert_eq!(
                        info.usage_limit_latched_at.as_deref(),
                        Some("2026-12-19T09:00:00+00:00")
                    );
                }
            }
            for focus in ["\x1b[O", "\x1b[I"] {
                crate::runtime::terminal_runtime::record_terminal_input(&state, "first", focus);
            }
        }
        crate::runtime::terminal_runtime::record_terminal_input(&state, "first", "retry\r");
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("first").unwrap();
            source.output_buffer.push("ordinary output".into());
            source.capacity.record_output(1, 15);
        }
        let infos = projection.list().unwrap();
        assert_eq!(
            infos
                .iter()
                .find(|s| s.id == "first")
                .unwrap()
                .at_usage_limit,
            Some(false)
        );
        assert_eq!(
            infos
                .iter()
                .find(|s| s.id == "second")
                .unwrap()
                .at_usage_limit,
            Some(true)
        );
        drop(receivers);
    }

    #[test]
    fn opencode_free_message_cap_stays_local_through_projection_and_recheck() {
        let (dir, state, _receiver) = input_fixture();
        let (peer_runtime, _peer_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut peer = crate::test_support::test_session_info(
            "paid-peer",
            "Paid peer",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        peer.harness_id = Some("opencode".into());
        peer.harness = Some("opencode".into());
        peer.model_provider_id = Some("opencode-go".into());
        peer.attention = Some("working".into());
        let banner = "You've used today's free messages. They reset at 21:00.";
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.info.harness_id = Some("opencode".into());
            source.info.harness = Some("opencode".into());
            source.info.last_output_at = Some("2026-11-30T06:00:00Z".into());
            source.output_buffer.push(banner.into());
            source.capacity.record_output(1, banner.len() as u64);
            sessions.insert(
                "paid-peer".into(),
                crate::SessionHandle {
                    info: peer,
                    runtime: peer_runtime,
                    kill_tx: tokio::sync::watch::channel(false).0,
                    active_work_hook: false,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: Default::default(),
                },
            );
        }
        let projection = SessionProjection::new(state.clone());
        let assert_local = || {
            let infos = projection.list().unwrap();
            let source = infos.iter().find(|info| info.id == "lag-test").unwrap();
            let peer = infos.iter().find(|info| info.id == "paid-peer").unwrap();
            assert_eq!(source.at_usage_limit, Some(true));
            assert_eq!(source.attention.as_deref(), Some("capped"));
            assert_eq!(source.usage_limit_inherited, None);
            assert_eq!(
                source.usage_limit_reset_hint.as_deref(),
                Some("They reset at 21:00")
            );
            assert_eq!(peer.at_usage_limit, Some(false));
            assert_eq!(peer.attention.as_deref(), Some("working"));
            assert_eq!(peer.usage_limit_inherited, None);
            assert_eq!(peer.usage_limit_reset_hint, None);
            let providers = state.providers.get_providers_response();
            let opencode = providers
                .providers
                .iter()
                .find(|provider| provider.id == "opencode")
                .unwrap();
            assert_ne!(opencode.effective_state, "capped");
            assert_eq!(opencode.runtime.reset_hint, None);
        };
        assert_local();
        // Losing the retained PTY row does not turn the existing latch into a harness cap.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.output_buffer = crate::peon::RingBuffer::new(200);
        }
        assert_local();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source
                .capacity
                .accepted_input(source.output_buffer.revision());
            source.output_buffer.push("ordinary new output".into());
            source.capacity.record_output(1, 19);
        }
        let recovered = projection.list().unwrap();
        let source = recovered.iter().find(|info| info.id == "lag-test").unwrap();
        assert_eq!(source.at_usage_limit, Some(false));
        assert_eq!(source.usage_limit_reset_hint, None);

        let go_banner = "OpenCode Go weekly usage limit reached";
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.output_buffer.push(banner.into());
            source.capacity.record_output(1, banner.len() as u64);
        }
        assert_local();
        // An ordinary scan must not widen the existing cap.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.output_buffer.push(go_banner.into());
            source.capacity.record_output(1, go_banner.len() as u64);
        }
        assert_local();

        // A new turn provides independent, current harness-wide evidence.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source
                .capacity
                .accepted_input(source.output_buffer.revision());
            source.output_buffer.push(go_banner.into());
            source.capacity.record_output(1, go_banner.len() as u64);
        }
        let infos = projection.list().unwrap();
        let source = infos.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = infos.iter().find(|info| info.id == "paid-peer").unwrap();
        assert_eq!(source.usage_limit_reset_hint, None);
        assert_eq!(peer.usage_limit_inherited, Some(true));
        assert_eq!(peer.usage_limit_reset_hint, None);
        let providers = state.providers.get_providers_response();
        let opencode = providers
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(opencode.effective_state, "capped");
        assert_eq!(opencode.runtime.reset_hint, None);
    }

    #[test]
    fn fresh_mixed_opencode_caps_still_project_go_to_peers_and_provider() {
        let (dir, state, _receiver) = input_fixture();
        let (peer_runtime, _peer_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut peer = crate::test_support::test_session_info(
            "paid-peer",
            "Paid peer",
            dir.path().display().to_string(),
            "running",
            "now",
        );
        peer.harness_id = Some("opencode".into());
        peer.harness = Some("opencode".into());
        peer.attention = Some("working".into());
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.info.harness_id = Some("opencode".into());
            source.info.harness = Some("opencode".into());
            source.info.last_output_at = Some("2026-11-30T06:00:00Z".into());
            let go = "│ OpenCode Go weekly usage limit reached";
            let free = "│ You've used today's free messages. They reset at 21:00.";
            source.output_buffer.push(go.into());
            source.output_buffer.push(free.into());
            source
                .capacity
                .record_output(2, (go.len() + free.len()) as u64);
            sessions.insert(
                "paid-peer".into(),
                crate::SessionHandle {
                    info: peer,
                    runtime: peer_runtime,
                    kill_tx: tokio::sync::watch::channel(false).0,
                    active_work_hook: false,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: Default::default(),
                },
            );
        }
        let infos = SessionProjection::new(state.clone()).list().unwrap();
        let source = infos.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = infos.iter().find(|info| info.id == "paid-peer").unwrap();
        assert_eq!(source.at_usage_limit, Some(true));
        assert_eq!(
            source.usage_limit_evidence.as_ref().unwrap().pattern,
            "OpenCode Go weekly usage limit reached"
        );
        assert!(
            !state.sessions.lock().unwrap()["lag-test"]
                .capacity
                .session_only_latch
        );
        assert_eq!(peer.at_usage_limit, Some(true));
        assert_eq!(peer.usage_limit_inherited, Some(true));
        assert_eq!(peer.usage_limit_reset_hint, None);
        let providers = state.providers.get_providers_response();
        let opencode = providers
            .providers
            .iter()
            .find(|provider| provider.id == "opencode")
            .unwrap();
        assert_eq!(opencode.effective_state, "capped");
        assert_eq!(opencode.runtime.reset_hint, None);
    }

    #[test]
    fn capacity_projection_skips_disk_history_but_keeps_ended_handles() {
        let (dir, state, _commands) = input_fixture();
        let _ended = insert_live_session(&state, dir.path(), "ended-handle", "codex");
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("ended-handle").unwrap();
            handle.info.status = "ended".into();
            handle.info.lifecycle = "dead".into();
            handle.info.lifecycle_phase = "ended".into();
            sessions.refresh_live_membership("ended-handle");
        }
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            for i in 0..32 {
                store.write_session(&test_session_metadata(
                    format!("remembered-{i}"),
                    "Remembered",
                    dir.path().display().to_string(),
                    "ended",
                    "2026-12-01T00:00:00Z",
                    "2026-12-01T00:00:00Z",
                ));
            }
        }
        super::CAPACITY_ROWS.with(|count| count.set(0));
        let rows = SessionProjection::new(state).list().unwrap();
        assert_eq!(rows.len(), 34);
        assert_eq!(super::CAPACITY_ROWS.with(|count| count.get()), 2);
        for row in rows.iter().filter(|row| row.id.starts_with("remembered-")) {
            assert_eq!(row.at_usage_limit, None);
            assert_eq!(row.usage_limit_reset_hint, None);
            assert_eq!(row.capacity_check_pending, None);
        }
    }

    #[test]
    fn harness_wide_capped_display_never_latches_the_peers() {
        let (_dir, state, _receiver) = input_fixture();
        let (peer_runtime, _peer_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let peer_info = {
            let mut info = crate::test_support::test_session_info(
                "cap-peer",
                "Peer",
                _dir.path().display().to_string(),
                "running",
                "now",
            );
            info.harness_id = Some("opencode".into());
            info.harness = Some("opencode".into());
            info.attention = Some("working".into());
            info
        };
        state.sessions.lock().unwrap().insert(
            "cap-peer".into(),
            crate::SessionHandle {
                info: peer_info,
                runtime: peer_runtime,
                kill_tx: tokio::sync::watch::channel(false).0,
                active_work_hook: false,
                output_buffer: crate::peon::RingBuffer::new(200),
                scan_buf: String::new(),
                pending_work_signal: None,
                terminal_attached: false,
                resume_in_progress: false,
                capacity: Default::default(),
            },
        );
        let projection = SessionProjection::new(state.clone());

        // Sibling "lag-test" (same harness from the fixture) detects a usage
        // limit on its own terminal scan; "cap-peer" has produced no output.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle.info.harness_id = Some("opencode".into());
            handle.info.harness = Some("opencode".into());
            // The runtime latch stamp derives from this output timestamp
            // (matching the production stamping source).
            handle.info.last_output_at = Some("2026-11-04T20:00:00Z".into());
            handle.output_buffer.push("usage limit reached".into());
            handle.capacity.record_output(1, 20);
        }
        let infos = projection.list().unwrap();
        let source = infos.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = infos.iter().find(|info| info.id == "cap-peer").unwrap();
        assert_eq!(source.at_usage_limit, Some(true));
        assert_eq!(source.attention.as_deref(), Some("capped"));
        assert_eq!(
            source.usage_limit_inherited, None,
            "own detection is not inherited"
        );
        let sessions = state.sessions.lock().unwrap();
        assert!(sessions["lag-test"].capacity.at_usage_limit_latched);
        assert!(
            !sessions["cap-peer"].capacity.at_usage_limit_latched,
            "a harness sibling's detection must not write a sticky latch into a peer"
        );
        assert!(sessions["cap-peer"]
            .runtime
            .usage_limit_latched_at
            .is_none());
        drop(sessions);
        // Display-only inheritance: the peer shows the harness-wide capped
        // state, but badged as inherited from the detecting sibling.
        assert_eq!(peer.at_usage_limit, Some(true));
        assert_eq!(peer.attention.as_deref(), Some("capped"));
        assert_eq!(peer.usage_limit_inherited, Some(true));

        // The next projection carries the detecting session's own latch
        // timestamp for the aged display; the peer has no own latch to age.
        let again = projection.list().unwrap();
        let source = again.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = again.iter().find(|info| info.id == "cap-peer").unwrap();
        assert!(source.usage_limit_latched_at.is_some());
        assert_eq!(
            peer.usage_limit_latched_at, None,
            "inherited display carries no own latch timestamp to age"
        );

        // A fresh-output recheck that confirms the limit without clearing the
        // latch refreshes the stamp: the rejection just received is the most
        // recent detection (issue #1082), so the aged display must not frame
        // it with the old time. accepted_input mirrors the production retry
        // flow, which is what arms the scoped recheck window.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle
                .capacity
                .accepted_input(handle.output_buffer.revision());
            handle.info.last_output_at = Some("2026-11-04T20:05:00Z".into());
            handle.output_buffer.push("usage limit reached".into());
            handle.capacity.record_output(1, 20);
        }
        let reconfirmed = projection.list().unwrap();
        assert_eq!(
            reconfirmed
                .iter()
                .find(|info| info.id == "lag-test")
                .unwrap()
                .at_usage_limit,
            Some(true)
        );
        {
            let sessions = state.sessions.lock().unwrap();
            assert_eq!(
                sessions["lag-test"]
                    .runtime
                    .usage_limit_latched_at
                    .unwrap()
                    .to_rfc3339(),
                "2026-11-04T20:05:00+00:00"
            );
        }
        let refreshed = reconfirmed
            .iter()
            .find(|info| info.id == "lag-test")
            .unwrap()
            .usage_limit_latched_at
            .clone()
            .unwrap();
        assert!(refreshed.starts_with("2026-11-04T20:05:00"), "{refreshed}");

        // The source recovers on accepted input plus fresh clean output; the
        // peer's displayed state must clear with it.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle
                .capacity
                .accepted_input(handle.output_buffer.revision());
            handle.output_buffer.push("ordinary fresh output".into());
            handle.capacity.record_output(1, 20);
        }
        let recovered = projection.list().unwrap();
        let source = recovered.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = recovered.iter().find(|info| info.id == "cap-peer").unwrap();
        assert_eq!(source.at_usage_limit, Some(false));
        assert_eq!(peer.at_usage_limit, Some(false));
        assert_eq!(
            peer.usage_limit_inherited, None,
            "inherited state clears with the detecting sibling"
        );
        let sessions = state.sessions.lock().unwrap();
        assert!(
            !sessions["cap-peer"].capacity.at_usage_limit_latched,
            "the peer still holds no latch after the sibling recovers"
        );
        assert_eq!(sessions["lag-test"].runtime.usage_limit_latched_at, None);
        assert_eq!(sessions["lag-test"].runtime.usage_limit_evidence, None);
    }

    #[test]
    fn capacity_override_clears_projected_attention_reason_for_own_and_inherited_caps() {
        use crate::session_types::AttentionReason;

        let (_dir, state, _receiver) = input_fixture();
        let (peer_runtime, _peer_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let mut peer_info = crate::test_support::test_session_info(
            "cap-peer",
            "Peer",
            _dir.path().display().to_string(),
            "running",
            "now",
        );
        peer_info.harness_id = Some("opencode".into());
        peer_info.harness = Some("opencode".into());
        peer_info.attention = Some("needs_you".into());
        peer_info.attention_reason = Some(AttentionReason::Question);
        peer_info.provenance.attention_source = Some("hook".into());
        peer_info.provenance.attention_origin = Some("opencode_plugin_v2".into());
        peer_info.provenance.attention_updated_at = Some("2026-11-28T10:00:00Z".into());

        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.info.harness_id = Some("opencode".into());
            source.info.harness = Some("opencode".into());
            source.info.attention = Some("needs_you".into());
            source.info.attention_reason = Some(AttentionReason::Approval);
            source.info.provenance.attention_source = Some("hook".into());
            source.info.provenance.attention_origin = Some("opencode_plugin_v2".into());
            source.info.provenance.attention_updated_at = Some("2026-11-28T10:00:00Z".into());

            sessions.insert(
                "cap-peer".into(),
                crate::SessionHandle {
                    info: peer_info,
                    runtime: peer_runtime,
                    kill_tx: tokio::sync::watch::channel(false).0,
                    active_work_hook: false,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: Default::default(),
                },
            );
        }

        for (id, name) in [("lag-test", "Known"), ("cap-peer", "Peer")] {
            let mut meta = test_session_metadata(
                id,
                name,
                _dir.path().display().to_string(),
                "running",
                "2026-11-28T10:00:00Z",
                "2026-11-28T10:00:00Z",
            );
            meta.lifecycle = "alive".into();
            meta.lifecycle_phase = "alive".into();
            meta.harness = "opencode".into();
            meta.attention = Some("needs_you".into());
            meta.provenance.attention_source = Some("hook".into());
            meta.provenance.attention_origin = Some("opencode_plugin_v2".into());
            meta.provenance.attention_updated_at = Some("2026-11-28T10:00:00Z".into());
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
        }

        let projection = SessionProjection::new(state.clone());
        let before = projection.list().unwrap();
        let before_source = before.iter().find(|info| info.id == "lag-test").unwrap();
        let before_peer = before.iter().find(|info| info.id == "cap-peer").unwrap();
        assert_eq!(before_source.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            before_source.attention_reason,
            Some(AttentionReason::Approval)
        );
        assert_eq!(before_peer.attention.as_deref(), Some("needs_you"));
        assert_eq!(
            before_peer.attention_reason,
            Some(AttentionReason::Question)
        );

        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.output_buffer.push("usage limit reached".into());
            source.capacity.record_output(1, 20);
        }

        let capped = projection.list().unwrap();
        let capped_source = capped.iter().find(|info| info.id == "lag-test").unwrap();
        let capped_peer = capped.iter().find(|info| info.id == "cap-peer").unwrap();
        assert_eq!(capped_source.attention.as_deref(), Some("capped"));
        assert_eq!(capped_source.attention_reason, None);
        assert_eq!(capped_peer.attention.as_deref(), Some("capped"));
        assert_eq!(capped_peer.usage_limit_inherited, Some(true));
        assert_eq!(capped_peer.attention_reason, None);
        assert!(serde_json::to_value(capped_source)
            .unwrap()
            .get("attentionReason")
            .is_none());
        assert!(serde_json::to_value(capped_peer)
            .unwrap()
            .get("attentionReason")
            .is_none());
    }

    #[test]
    fn usage_limit_evidence_records_updates_and_clears_across_latch_lifecycle() {
        let (_dir, state, _receiver) = input_fixture();
        let (peer_runtime, _peer_rx) =
            crate::runtime::session_runtime::SessionRuntime::live(24, 80);
        let peer_info = {
            let mut info = crate::test_support::test_session_info(
                "cap-peer",
                "Peer",
                _dir.path().display().to_string(),
                "running",
                "now",
            );
            info.harness_id = Some("opencode".into());
            info.harness = Some("opencode".into());
            info.attention = Some("working".into());
            info
        };
        {
            let mut sessions = state.sessions.lock().unwrap();
            let source = sessions.get_mut("lag-test").unwrap();
            source.info.harness_id = Some("opencode".into());
            source.info.harness = Some("opencode".into());
            source.info.last_output_at = Some("2026-11-04T20:00:00Z".into());
            source
                .output_buffer
                .push("\x1b[31mUsage limit reached · resets in 2h\x1b[0m".into());
            source.capacity.record_output(1, 0);

            sessions.insert(
                "cap-peer".into(),
                crate::SessionHandle {
                    info: peer_info,
                    runtime: peer_runtime,
                    kill_tx: tokio::sync::watch::channel(false).0,
                    active_work_hook: false,
                    output_buffer: crate::peon::RingBuffer::new(200),
                    scan_buf: String::new(),
                    pending_work_signal: None,
                    terminal_attached: false,
                    resume_in_progress: false,
                    capacity: Default::default(),
                },
            );
        }
        let projection = SessionProjection::new(state.clone());

        // 1. Initial latch captures ANSI-stripped row, pattern, line_snapshot source, and timestamp.
        let initial = projection.list().unwrap();
        let source = initial.iter().find(|info| info.id == "lag-test").unwrap();
        let peer = initial.iter().find(|info| info.id == "cap-peer").unwrap();
        let expected_initial = crate::session_types::UsageLimitEvidence {
            pattern: "usage limit reached".into(),
            matched_row: "Usage limit reached · resets in 2h".into(),
            source: crate::session_types::UsageLimitEvidenceSource::LineSnapshot,
            observed_at: Some("2026-11-04T20:00:00+00:00".into()),
        };
        assert_eq!(
            source.usage_limit_evidence.as_ref(),
            Some(&expected_initial)
        );
        assert_eq!(peer.usage_limit_inherited, Some(true));
        assert_eq!(
            peer.usage_limit_evidence, None,
            "inherited peer display must not claim the detecting sibling's evidence"
        );
        let wire = serde_json::to_value(source).unwrap();
        assert_eq!(
            wire["usageLimitEvidence"],
            serde_json::json!({
                "pattern": "usage limit reached",
                "matchedRow": "Usage limit reached · resets in 2h",
                "source": "line_snapshot",
                "observedAt": "2026-11-04T20:00:00+00:00",
            })
        );

        // 2. While still latched without a recheck, retained evidence survives scrolling past the banner.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle.output_buffer = crate::peon::RingBuffer::new(200);
            handle
                .output_buffer
                .push("ordinary scrolling output".into());
            handle.capacity.record_output(1, 0);
        }
        let still_latched = projection.list().unwrap();
        let source = still_latched
            .iter()
            .find(|info| info.id == "lag-test")
            .unwrap();
        assert_eq!(source.at_usage_limit, Some(true));
        assert_eq!(
            source.usage_limit_evidence.as_ref(),
            Some(&expected_initial)
        );

        // 3. Recheck reconfirmation from the raw scan buffer updates evidence source, row, pattern, and timestamp.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle
                .capacity
                .accepted_input(handle.output_buffer.revision());
            handle.info.last_output_at = Some("2026-11-04T20:10:00Z".into());
            let raw_chunk = "\x1b[2;1H│ OpenCode Go weekly usage limit reached · resets 4pm";
            handle.scan_buf.push_str(raw_chunk);
            handle.capacity.record_output(0, raw_chunk.len() as u64);
        }
        let reconfirmed = projection.list().unwrap();
        let source = reconfirmed
            .iter()
            .find(|info| info.id == "lag-test")
            .unwrap();
        assert_eq!(
            source.usage_limit_evidence,
            Some(crate::session_types::UsageLimitEvidence {
                pattern: "OpenCode Go weekly usage limit reached".into(),
                matched_row: "│ OpenCode Go weekly usage limit reached · resets 4pm".into(),
                source: crate::session_types::UsageLimitEvidenceSource::RawScanBuffer,
                observed_at: Some("2026-11-04T20:10:00+00:00".into()),
            })
        );

        // 4. Clean recheck clears both the latch and its retained evidence.
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle
                .capacity
                .accepted_input(handle.output_buffer.revision());
            handle.output_buffer.push("fresh normal output".into());
            handle.capacity.record_output(1, 0);
        }
        let cleared = projection.list().unwrap();
        let source = cleared.iter().find(|info| info.id == "lag-test").unwrap();
        assert_eq!(source.at_usage_limit, Some(false));
        assert_eq!(source.usage_limit_evidence, None);
        assert_eq!(source.usage_limit_latched_at, None);
        let sessions = state.sessions.lock().unwrap();
        assert_eq!(sessions["lag-test"].runtime.usage_limit_evidence, None);
        assert_eq!(sessions["lag-test"].runtime.usage_limit_latched_at, None);
    }

    #[test]
    fn output_churn_commits_the_scanned_prefix_without_rewinding_newer_counters() {
        let (_dir, state, _receiver) = input_fixture();
        {
            let mut sessions = state.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle.info.harness_id = Some("opencode".into());
            handle.info.harness = Some("opencode".into());
            handle.output_buffer.push("usage limit reached".into());
            handle.capacity.record_output(1, 20);
            handle.capacity.resume_scan_origin = Some((0, 0));
            handle.info.last_output_at = Some("2026-10-31T20:00:00Z".into());
        }
        let mutation = state.clone();
        let infos = SessionProjection::new(state.clone())
            .list_with_capacity_analysis(|cache, inputs| {
                let prepared = cache.analyze(inputs);
                let mut sessions = mutation.sessions.lock().unwrap();
                let handle = sessions.get_mut("lag-test").unwrap();
                handle.capacity.record_output(2, 100);
                handle.output_buffer.push("newer unrelated output".into());
                handle.info.last_output_at = Some("2026-10-31T20:01:00Z".into());
                prepared
            })
            .unwrap();
        assert_eq!(infos.len(), 1);
        assert_eq!(infos[0].at_usage_limit, Some(true));
        let sessions = state.sessions.lock().unwrap();
        let handle = &sessions["lag-test"];
        assert_eq!(
            (
                handle.capacity.output_lines_seen,
                handle.capacity.scan_bytes_seen
            ),
            (3, 120)
        );
        assert_eq!(handle.capacity.resume_scan_origin, Some((1, 20)));
        assert!(handle.capacity.at_usage_limit_latched);
        assert_eq!(
            handle.runtime.usage_limit_latched_at.unwrap().to_rfc3339(),
            "2026-10-31T20:00:00+00:00"
        );
    }

    #[test]
    fn control_runtime_and_workspace_changes_reject_old_capacity_evidence() {
        for change in ["input", "clear", "runtime", "workspace"] {
            let (dir, state, _receiver) = input_fixture();
            {
                let mut sessions = state.sessions.lock().unwrap();
                let handle = sessions.get_mut("lag-test").unwrap();
                handle.info.harness_id = Some("opencode".into());
                handle.info.harness = Some("opencode".into());
                handle.output_buffer.push("usage limit reached".into());
            }
            let mutation = state.clone();
            let result =
                SessionProjection::new(state.clone()).list_with_capacity_analysis(
                    |cache, inputs| {
                        let prepared = cache.analyze(inputs);
                        match change {
                            "workspace" => {
                                *mutation.workspace.lock().unwrap() = Some(crate::WorkspaceState {
                                    adopted_identity: None,
            evaluation_revocation: None,
                                path: dir.path().to_owned(),
                                metadata: crate::metadata::MetadataStore::new(
                                    &dir.path().join(".orkworks"),
                                ),
                                workflow_observations:
                                    crate::workflow_observations::WorkflowObservationStore::open(
                                        dir.path().join(".replacement"),
                                    )
                                    .unwrap(),
                                recommendation_store:
                                    crate::taskmaster::store::RecommendationStore::open(
                                        dir.path().join(".replacement"),
                                    )
                                    .unwrap(),
                                lease: None,
                            });
                            }
                            _ => {
                                let mut sessions = mutation.sessions.lock().unwrap();
                                let handle = sessions.get_mut("lag-test").unwrap();
                                match change {
                                    "input" => handle
                                        .capacity
                                        .accepted_input(handle.output_buffer.revision()),
                                    "clear" => handle.capacity.clear_latch_and_rearm(),
                                    "runtime" => handle.runtime =
                                        crate::runtime::session_runtime::SessionRuntime::detached(
                                            24, 80,
                                        ),
                                    _ => unreachable!(),
                                }
                            }
                        }
                        prepared
                    },
                );
            if change == "workspace" {
                assert!(result.is_err());
            } else {
                assert_eq!(result.unwrap()[0].at_usage_limit, Some(false), "{change}");
            }
            assert!(
                !state.sessions.lock().unwrap()["lag-test"]
                    .capacity
                    .at_usage_limit_latched,
                "{change}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stalled_capacity_scan_does_not_block_real_input_delivery_or_bookkeeping() {
        use std::time::Duration;
        let (_dir, state, mut receiver) = input_fixture();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let projection_state = state.clone();
        let projection = std::thread::spawn(move || {
            SessionProjection::new(projection_state).list_with_capacity_analysis(|cache, inputs| {
                let _ = entered_tx.send(());
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                cache.analyze(inputs)
            })
        });
        entered_rx.await.unwrap();
        let (identity, sender) = {
            let sessions = state.sessions.lock().unwrap();
            let runtime = &sessions["lag-test"].runtime;
            (runtime.identity(), runtime.control_tx.clone())
        };
        let input_state = state.clone();
        let owner = tokio::spawn(async move {
            crate::runtime::terminal_runtime::submit_approved_input_to_runtime(
                &input_state,
                "lag-test",
                &identity,
                &sender,
                "x".into(),
            )
            .await
        });
        let command = tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await;
        if let Ok(Some(crate::runtime::session_runtime::RuntimeCommand::Input {
            accepted: Some(ack),
            ..
        })) = command
        {
            ack.send(Ok(())).unwrap();
        } else {
            let _ = release_tx.send(());
            projection.join().unwrap().unwrap();
            panic!("input could not pass while pure capacity analysis was paused");
        }
        let result = tokio::time::timeout(Duration::from_secs(2), owner).await;
        release_tx.send(()).unwrap();
        projection.join().unwrap().unwrap();
        assert!(
            result.unwrap().unwrap().is_ok(),
            "bookkeeping must also finish before analysis resumes"
        );
        assert!(
            state.sessions.lock().unwrap()["lag-test"]
                .capacity
                .control_revision()
                .unwrap()
                > 0
        );
        let fence_snapshot = state.input_fence_metrics.snapshot();
        assert_eq!(fence_snapshot.terminal_input.acquisitions, 2);
        let prepare = fence_snapshot
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_prepare")
            .unwrap();
        let bookkeeping = fence_snapshot
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_bookkeeping")
            .unwrap();
        assert_eq!(prepare.summary.acquisitions, 1);
        assert_eq!(bookkeeping.summary.acquisitions, 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stalled_output_recency_file_sync_allows_other_session_input() {
        check_input_during_recency_sync(crate::metadata::atomic_write::testing::SyncPoint::File)
            .await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stalled_output_recency_directory_sync_allows_other_session_input() {
        check_input_during_recency_sync(
            crate::metadata::atomic_write::testing::SyncPoint::Directory,
        )
        .await;
    }

    async fn check_input_during_recency_sync(
        point: crate::metadata::atomic_write::testing::SyncPoint,
    ) {
        use crate::runtime::session_runtime::RuntimeCommand;
        use std::time::Duration;

        const OUTPUT_ID: &str = "recency-output";
        const TIMESTAMP: &str = "2026-11-19T08:00:00Z";
        let (dir, state, mut receiver) = input_fixture();
        let output_meta = crate::test_support::test_session_metadata(
            OUTPUT_ID,
            "Output",
            &dir.path().display().to_string(),
            "running",
            "now",
            "now",
        );
        let (identity, sender) = {
            let sessions = state.sessions.lock().unwrap();
            let runtime = &sessions["lag-test"].runtime;
            (runtime.identity(), runtime.control_tx.clone())
        };
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&output_meta);
        }
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let writer_state = state.clone();
        let writer = tokio::task::spawn_blocking(move || {
            let mut entered_tx = Some(entered_tx);
            let _hook = crate::metadata::atomic_write::testing::install(move |event, _| {
                if event == point {
                    if let Some(tx) = entered_tx.take() {
                        let _ = tx.send(());
                        let _ = release_rx.recv_timeout(Duration::from_secs(10));
                    }
                }
                Ok(())
            });
            crate::session_application::SessionApplication::new(writer_state)
                .persist_test_output_recency(OUTPUT_ID, TIMESTAMP.into());
        });
        let entered = tokio::time::timeout(Duration::from_secs(5), entered_rx).await;
        let mut input = tokio::spawn(async move {
            crate::runtime::terminal_runtime::submit_approved_input_to_runtime(
                &state,
                "lag-test",
                &identity,
                &sender,
                "x".into(),
            )
            .await
        });
        let delivered = if let Ok(Some(RuntimeCommand::Input {
            accepted: Some(ack),
            data,
        })) = tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await
        {
            let _ = ack.send(Ok(()));
            data == "x"
        } else {
            false
        };
        let completed = delivered
            && matches!(
                tokio::time::timeout(Duration::from_secs(2), &mut input).await,
                Ok(Ok(Ok(())))
            );
        let _ = release_tx.send(());
        writer.await.unwrap();
        input.abort();
        assert!(
            matches!(entered, Ok(Ok(()))),
            "recency write must reach the sync hook"
        );
        assert!(
            delivered,
            "input must reach the writer while another session's recency sync is paused"
        );
        assert!(
            completed,
            "input bookkeeping must finish while recency sync is paused"
        );
    }

    #[test]
    fn shared_worktree_document_inspection_runs_once_even_when_discovery_fails() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        fn count_scans(store: &Arc<crate::branch_documents_store::Store>, count: Arc<AtomicUsize>) {
            let weak = Arc::downgrade(store);
            *store.before_scan.lock().unwrap() = Some(Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                if let Some(store) = weak.upgrade() {
                    count_scans(&store, count);
                }
            }));
        }
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let specs = dir.path().join("specs");
        std::fs::create_dir(&specs).unwrap();
        // Exceed the discovery document bound, exercising the uncached error
        // path that repeatedly rescanned large real repositories for each row.
        for i in 0..501 {
            std::fs::write(specs.join(format!("design-{i}.md")), "# Design\n").unwrap();
        }
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let count = Arc::new(AtomicUsize::new(0));
        count_scans(&store, count.clone());
        let infos = (0..20)
            .map(|i| warning_session(&format!("history-{i}"), dir.path(), "ended"))
            .collect();
        let projected = SessionProjection::new(state).enrich_workspace(infos);
        assert_eq!(projected.len(), 20);
        assert!(projected.iter().all(|info| info
            .plan_documents
            .as_ref()
            .unwrap()
            .notice
            .is_some()));
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "shared history must not repeat a failed document scan"
        );
    }

    #[test]
    #[ignore = "manual isolated 800-row refresh and input-fence benchmark"]
    fn benchmark_shared_history_input_fence_wait() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mode = std::env::var("ORKWORKS_COLD_BENCH").ok();
        let paired_tokens = std::env::var_os("ORKWORKS_DEFERRED_TOKEN_BENCH").is_some();
        let populated = paired_tokens && std::env::var_os("ORKWORKS_COLD_POPULATED").is_some();
        #[cfg(unix)]
        if mode.is_some() {
            let mut workspace = state.workspace.lock().unwrap();
            let workspace = workspace.as_mut().unwrap();
            workspace.lease = Some(Arc::new(
                crate::workspace_runtime::WorkspaceLease::acquire(&workspace.metadata.root_path())
                    .unwrap(),
            ));
        }
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            for i in 0..800 {
                let mut meta = test_session_metadata(
                    format!("history-{i}"),
                    "claude",
                    dir.path().display().to_string(),
                    "ended",
                    "2026-11-10T10:00:00Z",
                    "2026-11-10T10:00:00Z",
                );
                meta.cwd = dir.path().display().to_string();
                meta.worktree_binding = Some(
                    crate::session_location::WorktreeBinding::resolve(&meta.cwd, &meta.cwd)
                        .unwrap(),
                );
                metadata.write_session(&meta);
                if populated {
                    let now = "2026-12-01T00:00:00Z";
                    if i % 2 == 0 {
                        metadata
                            .organization
                            .write_at(
                                &meta.id,
                                &meta.created_at,
                                crate::session_archive::SessionState::Archived,
                                now,
                            )
                            .unwrap();
                    } else {
                        metadata
                            .organization
                            .set_favorited_at(&meta.id, &meta.created_at, true, now)
                            .unwrap();
                    }
                    std::fs::File::open(
                        metadata
                            .root_path()
                            .join("session-state")
                            .join(format!("{}.json", meta.id)),
                    )
                    .unwrap()
                    .set_times(std::fs::FileTimes::new().set_modified(
                        std::time::SystemTime::now() - std::time::Duration::from_secs(60),
                    ))
                    .unwrap();
                }
                if mode.is_some() {
                    std::fs::File::open(metadata.sessions_dir().join(format!("{}.json", meta.id)))
                        .unwrap()
                        .set_times(std::fs::FileTimes::new().set_modified(
                            std::time::SystemTime::now() - std::time::Duration::from_secs(60),
                        ))
                        .unwrap();
                }
            }
        }
        #[cfg(unix)]
        if paired_tokens {
            let mode = mode
                .as_deref()
                .expect("set ORKWORKS_COLD_BENCH to status-prepared or full-prepared");
            assert!(matches!(mode, "status-prepared" | "full-prepared"));
            for pair in 0..9 {
                let mut prior = None;
                for eager in if pair % 2 == 0 {
                    [true, false]
                } else {
                    [false, true]
                } {
                    *state.session_directory_state.lock().unwrap() = Default::default();
                    state
                        .workspace
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .metadata
                        .organization
                        .reset_projection_cache_for_test();
                    super::EAGER_TOKEN_BENCH.with(|v| v.set(eager));
                    super::REMEMBERED_SESSION_DISK_READS.with(|v| v.set(0));
                    crate::session_archive::take_organization_file_opens();
                    let projection = SessionProjection::new(state.clone());
                    let start = std::time::Instant::now();
                    let mut rows = projection
                        .stream_projection(mode.starts_with("full"))
                        .unwrap()
                        .infos;
                    let total = start.elapsed();
                    let hold = super::COLD_BENCH_INITIAL_HOLD.with(|v| v.get());
                    assert_eq!(
                        super::DEFERRED_TOKEN_SETTLEMENTS.with(|v| v.get()),
                        if eager { 0 } else { 800 }
                    );
                    assert_eq!(super::REMEMBERED_SESSION_DISK_READS.with(|v| v.get()), 800);
                    assert_eq!(
                        crate::session_archive::take_organization_file_opens(),
                        if populated { 800 } else { 0 }
                    );
                    assert_eq!(rows.len(), 800);
                    assert!(rows
                        .iter()
                        .all(|row| row.organization.session_action_token.is_some()));
                    if populated {
                        assert_eq!(
                            rows.iter()
                                .filter(|r| r.organization.session_state
                                    == Some(crate::session_archive::SessionState::Archived))
                                .count(),
                            400
                        );
                        assert_eq!(
                            rows.iter().filter(|r| r.organization.favorited).count(),
                            400
                        );
                    }
                    rows.sort_by(|a, b| a.id.cmp(&b.id));
                    eprintln!("TOKEN_PAIR mode={mode} populated={populated} pair={pair} eager={eager} hold_us={} total_us={}",hold.as_micros(),total.as_micros());
                    super::REMEMBERED_SESSION_DISK_READS.with(|v| v.set(0));
                    let warm_start = std::time::Instant::now();
                    let mut warm = projection
                        .stream_projection(mode.starts_with("full"))
                        .unwrap()
                        .infos;
                    let warm_total = warm_start.elapsed();
                    let warm_hold = super::COLD_BENCH_INITIAL_HOLD.with(|v| v.get());
                    assert_eq!(
                        super::DEFERRED_TOKEN_SETTLEMENTS.with(|v| v.get()),
                        0,
                        "warm hits remain inline"
                    );
                    assert_eq!(super::REMEMBERED_SESSION_DISK_READS.with(|v| v.get()), 0);
                    assert_eq!(crate::session_archive::take_organization_file_opens(), 0);
                    warm.sort_by(|a, b| a.id.cmp(&b.id));
                    assert_eq!(rows, warm);
                    if let Some(previous) = prior.take() {
                        assert_eq!(rows, previous);
                    } else {
                        prior = Some(rows);
                    }
                    eprintln!("TOKEN_WARM mode={mode} populated={populated} pair={pair} eager={eager} hold_us={} total_us={}",warm_hold.as_micros(),warm_total.as_micros());
                }
            }
            super::EAGER_TOKEN_BENCH.with(|v| v.set(false));
            return;
        }
        for pass in 0..3 {
            let done = Arc::new(AtomicBool::new(false));
            let observe_state = state.clone();
            let observe_done = done.clone();
            let (ready, started) = std::sync::mpsc::sync_channel(0);
            let observer = std::thread::spawn(move || {
                let mut maximum = std::time::Duration::ZERO;
                let mut count = 0_u64;
                ready.send(()).unwrap();
                while !observe_done.load(Ordering::Acquire) {
                    let start = std::time::Instant::now();
                    let guard = observe_state.projection_lock.lock().unwrap();
                    maximum = maximum.max(start.elapsed());
                    drop(guard);
                    count += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                (count, maximum)
            });
            started.recv().unwrap();
            super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.set(0));
            let start = std::time::Instant::now();
            let projection = SessionProjection::new(state.clone());
            let mut candidates = 0;
            let outcome = if let Some(mode) = mode.as_deref() {
                projection
                    .prepare_projection_using(
                        |cache, inputs| cache.analyze(inputs),
                        mode.starts_with("full"),
                        mode.ends_with("prepared"),
                        || {},
                        |n| candidates = n,
                    )
                    .map(|projection| projection.infos)
            } else {
                projection.list()
            };
            let elapsed = start.elapsed();
            done.store(true, Ordering::Release);
            let (count, maximum) = observer.join().unwrap();
            assert_eq!(outcome.unwrap().len(), 800);
            if let Some(mode) = mode.as_deref() {
                #[cfg(unix)]
                {
                    let hold = super::COLD_BENCH_INITIAL_HOLD.with(|time| time.get());
                    let reuses = super::cold_decode::testing::take_reuses();
                    let authoritative_reads =
                        super::REMEMBERED_SESSION_DISK_READS.with(|reads| reads.get());
                    let fallback_decodes = authoritative_reads - reuses;
                    let (extra_reads, raw_bytes, retained_bytes) =
                        super::cold_decode::testing::take_reads();
                    assert!(count > 0);
                    eprintln!("COLD_DECODE_BENCH mode={mode} pass={pass} candidates={candidates} reuses={reuses} extra_reads={extra_reads} raw_bytes={raw_bytes} retained_bytes={retained_bytes} authoritative_reads={authoritative_reads} fallback_decodes={fallback_decodes} initial_hold_us={} total_us={} observer_count={count} observer_wait_us={}", hold.as_micros(), elapsed.as_micros(), maximum.as_micros());
                }
                #[cfg(not(unix))]
                let _ = mode;
            }
            eprintln!("800-row bound-worktree refresh pass {pass}: {elapsed:?}");
            eprintln!("input-fence observer pass {pass}: {count} acquisitions, maximum observed wait {maximum:?}");
        }
    }

    #[test]
    #[ignore = "manual read-only real-history projection benchmark"]
    fn benchmark_real_history_document_projection() {
        let source = std::env::var("ORKWORKS_BENCH_SESSION_DIR").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            for file in std::fs::read_dir(source).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    let meta: crate::metadata::SessionMetadata =
                        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                    metadata.write_session(&meta);
                }
            }
        }
        let start = std::time::Instant::now();
        let rows = SessionProjection::new(state).list().unwrap();
        eprintln!(
            "real-history: {} sessions in {:?}",
            rows.len(),
            start.elapsed()
        );
        let notices: std::collections::BTreeSet<_> = rows
            .iter()
            .filter_map(|row| row.plan_documents.as_ref()?.notice.as_deref())
            .collect();
        eprintln!("document notices: {notices:?}");
        assert!(rows.len() > 700);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "manual real-history projection must complete within five seconds"
        );
    }

    #[test]
    fn enriched_projection_batches_cwd_probes_per_validation_pass() {
        use crate::procfs::CWD_PROBE_COUNTS;

        let dir = tempfile::tempdir().unwrap();
        let _repo = warning_repo(dir.path());
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let cwd = dir.path().to_str().unwrap();
        {
            let workspace = state.workspace.lock().unwrap();
            let store = &workspace.as_ref().unwrap().metadata;
            let mut pids = state.session_pids.lock().unwrap();
            for index in 0..8 {
                let id = format!("process-cwd-{index}");
                let mut metadata = test_session_metadata(
                    &id,
                    &id,
                    cwd,
                    "ended",
                    "2026-11-19T10:00:00Z",
                    "2026-11-19T10:00:00Z",
                );
                metadata.cwd = cwd.to_owned();
                store.write_session(&metadata);
                // Unavailable PIDs exercise the probe and the launch-directory fallback.
                pids.insert(id, u32::MAX - index);
            }
        }

        CWD_PROBE_COUNTS.with(|counts| counts.set((0, 0)));
        let projection = SessionProjection::new(state)
            .stream_projection(true)
            .unwrap();
        assert_eq!(projection.infos.len(), 8);
        assert!(projection.infos.iter().all(|session| session.cwd == cwd));
        assert_eq!(
            CWD_PROBE_COUNTS.with(|counts| counts.replace((0, 0))),
            (3, 1),
            "initial, enrichment and final lookups use distinct batches; document publication rechecks its session"
        );
    }

    #[test]
    fn branch_sharing_count_follows_archive_and_restore() {
        use crate::session_archive::SessionState;

        let dir = tempfile::tempdir().unwrap();
        let _repo = warning_repo(dir.path());
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let created = "2026-11-10T10:00:00Z";
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            for id in ["one", "two"] {
                let mut session = test_session_metadata(
                    id,
                    id,
                    dir.path().display().to_string(),
                    "ended",
                    created,
                    created,
                );
                session.cwd = dir.path().display().to_string();
                metadata.write_session(&session);
            }
        }
        let projection = SessionProjection::new(state.clone());
        for (one, two, expected) in [
            (SessionState::Closed, SessionState::Closed, 2),
            (SessionState::Closed, SessionState::Archived, 1),
            (SessionState::Archived, SessionState::Archived, 0),
            (SessionState::Closed, SessionState::Closed, 2),
        ] {
            {
                let workspace = state.workspace.lock().unwrap();
                let organization = &workspace.as_ref().unwrap().metadata.organization;
                organization.write("one", created, one).unwrap();
                organization.write("two", created, two).unwrap();
            }
            let rows = projection.list().unwrap();
            assert_eq!(rows.len(), 2);
            for row in &rows {
                let expected_state = if row.id == "one" { one } else { two };
                assert_eq!(row.organization.session_state, Some(expected_state));
                assert_eq!(
                    row.plan_documents.as_ref().unwrap().shared_sessions,
                    expected
                );
            }
        }
    }

    #[test]
    fn full_projections_reuse_initial_document_location_checks() {
        use crate::session_location::{WorktreeBinding, BINDING_VALIDATIONS};

        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        let linked = dir.path().join("linked");
        let repo = warning_repo(&main);
        repo.worktree("feature", &linked, None).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&main);
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            for (i, root) in [&main, &linked].into_iter().cycle().take(20).enumerate() {
                let mut session = test_session_metadata(
                    format!("history-{i}"),
                    "claude",
                    "history",
                    "ended",
                    "2026-11-10T10:00:00Z",
                    "2026-11-10T10:00:00Z",
                );
                session.cwd = main.display().to_string();
                session.worktree_binding =
                    Some(WorktreeBinding::resolve(&session.cwd, root.to_str().unwrap()).unwrap());
                metadata.write_session(&session);
            }
        }

        let projection = SessionProjection::new(state);
        for full_list in [true, false] {
            BINDING_VALIDATIONS.with(|count| count.set(0));
            let rows = if full_list {
                projection.list().unwrap()
            } else {
                projection.stream_projection(true).unwrap().infos
            };
            assert_eq!(rows.len(), 20);
            assert!(rows.iter().all(|row| row
                .plan_documents
                .as_ref()
                .is_some_and(|documents| documents.shared_sessions == 10)));
            assert_eq!(
                BINDING_VALIDATIONS.with(|count| count.get()),
                6,
                "each worktree needs an initial (shared with Git-status), pre-publication, and final check"
            );
        }
    }

    #[test]
    fn git_context_cache_shares_a_concurrent_cold_scan() {
        use super::GitContextCache;
        use crate::git;
        use std::path::Path;
        use std::sync::{mpsc, Mutex};
        use std::time::{Duration, Instant};

        let cache = Arc::new(Mutex::new(GitContextCache::default()));
        let cwd = Path::new("/tmp/shared-cold-worktree");
        let now = Instant::now();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (duplicate_tx, duplicate_rx) = mpsc::channel();
        let first_cache = cache.clone();
        let first = std::thread::spawn(move || {
            GitContextCache::get_or_detect_with_mutex(&first_cache, cwd, now, |_| {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                git::GitContext {
                    branch: Some("shared".into()),
                    ..git::GitContext::default()
                }
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let second_cache = cache.clone();
        let second = std::thread::spawn(move || {
            GitContextCache::get_or_detect_with_mutex(&second_cache, cwd, now, |_| {
                duplicate_tx.send(()).unwrap();
                git::GitContext::default()
            })
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let joined = loop {
            // Each caller holds one strong reference while awaiting this scan.
            if cache
                .lock()
                .unwrap()
                .in_flight
                .get(cwd)
                .is_some_and(|scan| scan.strong_count() == 2)
            {
                break true;
            }
            if Instant::now() >= deadline
                || duplicate_rx.recv_timeout(Duration::from_millis(10))
                    != Err(mpsc::RecvTimeoutError::Timeout)
            {
                break false;
            }
        };
        release_tx.send(()).unwrap();
        assert_eq!(first.join().unwrap().branch.as_deref(), Some("shared"));
        let second_context = second.join().unwrap();
        assert!(joined, "the second lookup did not join the paused scan");
        assert_eq!(second_context.branch.as_deref(), Some("shared"));
    }

    #[test]
    fn git_context_cache_does_not_block_concurrent_readers_during_detect() {
        use super::GitContextCache;
        use crate::git;
        use std::path::PathBuf;
        use std::time::Instant;

        let cache = std::sync::Arc::new(std::sync::Mutex::new(GitContextCache::default()));
        let now = Instant::now();
        let warm_path = PathBuf::from("/tmp/warm-repo");
        let cold_path = PathBuf::from("/tmp/cold-repo");
        {
            let mut guard = cache.lock().unwrap();
            guard.get_or_detect(&warm_path, now, |_| git::GitContext {
                branch: Some("main".into()),
                ..git::GitContext::default()
            });
        }

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_cache = cache.clone();
        let worker_cold = cold_path.clone();
        let worker = std::thread::spawn(move || {
            GitContextCache::get_or_detect_with_mutex(&worker_cache, &worker_cold, now, |_| {
                entered_tx.send(()).unwrap();
                release_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                git::GitContext {
                    branch: Some("stale-before-clear".into()),
                    ..git::GitContext::default()
                }
            })
        });

        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        // Concurrent cache lookup must proceed without waiting on the in-flight detect.
        let warm = GitContextCache::get_or_detect_with_mutex(&cache, &warm_path, now, |_| {
            panic!("warm cache hit should not re-detect")
        });
        assert_eq!(warm.branch.as_deref(), Some("main"));

        let unrelated = GitContextCache::get_or_detect_with_mutex(
            &cache,
            std::path::Path::new("/tmp/other-cold-repo"),
            now,
            |_| git::GitContext {
                branch: Some("other-worktree".into()),
                ..git::GitContext::default()
            },
        );
        assert_eq!(unrelated.branch.as_deref(), Some("other-worktree"));

        // The replacement must finish before the retired scan is released.
        cache.lock().unwrap().clear();
        let post_clear = GitContextCache::get_or_detect_with_mutex(&cache, &cold_path, now, |_| {
            git::GitContext {
                branch: Some("fresh-after-clear".into()),
                ..git::GitContext::default()
            }
        });
        assert_eq!(post_clear.branch.as_deref(), Some("fresh-after-clear"));
        release_tx.send(()).unwrap();
        let returned = worker.join().unwrap();
        assert_eq!(returned.branch.as_deref(), Some("stale-before-clear"));

        // An older scan finishing after a newer scan must not overwrite the newer entry.
        let newer_time = now + std::time::Duration::from_millis(50);
        let newer =
            GitContextCache::get_or_detect_with_mutex(&cache, &cold_path, newer_time, |_| {
                git::GitContext {
                    branch: Some("newer-scan".into()),
                    ..git::GitContext::default()
                }
            });
        assert_eq!(newer.branch.as_deref(), Some("fresh-after-clear"));
        cache.lock().unwrap().insert_entry(
            &cold_path,
            newer_time,
            git::GitContext {
                branch: Some("newer-scan".into()),
                ..git::GitContext::default()
            },
        );
        cache.lock().unwrap().insert_entry(
            &cold_path,
            now,
            git::GitContext {
                branch: Some("older-scan".into()),
                ..git::GitContext::default()
            },
        );
        let preserved =
            GitContextCache::get_or_detect_with_mutex(&cache, &cold_path, newer_time, |_| {
                panic!("newer cache entry should have been preserved")
            });
        assert_eq!(preserved.branch.as_deref(), Some("newer-scan"));
    }

    #[test]
    fn full_projection_minimizes_branch_document_repository_opens() {
        use crate::branch_documents::REPOSITORY_OPENS;
        use crate::session_location::{WorktreeBinding, BINDING_VALIDATIONS};

        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        let linked = dir.path().join("linked");
        let repo = warning_repo(&main);
        repo.worktree("feature", &linked, None).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(&main);
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;
            for (i, root) in [&main, &linked].into_iter().cycle().take(10).enumerate() {
                let mut bound = test_session_metadata(
                    format!("bound-{i}"),
                    "claude",
                    "bound",
                    "ended",
                    "2026-11-10T10:00:00Z",
                    "2026-11-10T10:00:00Z",
                );
                bound.cwd = main.display().to_string();
                bound.worktree_binding =
                    Some(WorktreeBinding::resolve(&bound.cwd, root.to_str().unwrap()).unwrap());
                metadata.write_session(&bound);

                let mut unbound = test_session_metadata(
                    format!("unbound-{i}"),
                    "claude",
                    "unbound",
                    "ended",
                    "2026-11-10T10:01:00Z",
                    "2026-11-10T10:01:00Z",
                );
                unbound.cwd = root.display().to_string();
                metadata.write_session(&unbound);
            }
        }

        let projection = SessionProjection::new(state);
        // Warm the branch-documents scan cache before counting steady-state opens.
        let warm = projection.list().unwrap();
        assert_eq!(warm.len(), 20);

        REPOSITORY_OPENS.with(|count| count.set(0));
        BINDING_VALIDATIONS.with(|count| count.set(0));
        let rows = projection.list().unwrap();
        assert_eq!(rows.len(), 20);
        assert!(rows.iter().all(|row| row
            .plan_documents
            .as_ref()
            .is_some_and(|documents| documents.shared_sessions == 10)));
        assert!(
            REPOSITORY_OPENS.with(|count| count.get()) <= 2,
            "steady-state warm projection should only open branch_documents repos during Store::scan (1 per worktree), got {}",
            REPOSITORY_OPENS.with(|count| count.get())
        );
        assert!(
            BINDING_VALIDATIONS.with(|count| count.get()) <= 6,
            "initial document location check should be reused for git-status enrichment (at most 3 checks per worktree), got {}",
            BINDING_VALIDATIONS.with(|count| count.get())
        );
    }

    #[test]
    fn codex_saved_session_lookup_runs_outside_projection_lock() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let metadata = &workspace.as_ref().unwrap().metadata;

            let mut closed_codex = test_session_metadata(
                "closed-codex",
                "Closed Codex",
                dir.path().to_string_lossy(),
                "ended",
                "2026-11-10T10:00:00Z",
                "2026-11-10T10:00:00Z",
            );
            closed_codex.harness = "codex".into();
            closed_codex.lifecycle = "dead".into();
            closed_codex.lifecycle_phase = "ended".into();
            closed_codex.resume = Some(crate::harness::ResumeMemory {
                harness_session_id: Some("native-closed-codex".into()),
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                latest_fallback: true,
                last_seen_at: Some("2026-11-10T10:00:00Z".into()),
            });
            metadata.write_session(&closed_codex);

            let mut archived_codex = test_session_metadata(
                "archived-codex",
                "Archived Codex",
                dir.path().to_string_lossy(),
                "ended",
                "2026-11-10T09:00:00Z",
                "2026-11-10T09:00:00Z",
            );
            archived_codex.harness = "codex".into();
            archived_codex.lifecycle = "dead".into();
            archived_codex.lifecycle_phase = "ended".into();
            archived_codex.resume = Some(crate::harness::ResumeMemory {
                harness_session_id: Some("native-archived-codex".into()),
                state: crate::harness::ResumeState::Available,
                preferred_strategy: crate::harness::ResumeStrategy::Exact,
                latest_fallback: true,
                last_seen_at: Some("2026-11-10T09:00:00Z".into()),
            });
            metadata.write_session(&archived_codex);
            metadata
                .organization
                .write(
                    "archived-codex",
                    "2026-11-10T09:00:00Z",
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }

        let probe_state = state.clone();
        let seen_ids = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_ids_hook = seen_ids.clone();
        let fence_was_free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fence_was_free_hook = fence_was_free.clone();
        crate::codex_session_store::BEFORE_SAVED_SESSIONS.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |ids: &[String]| {
                seen_ids_hook.lock().unwrap().extend(ids.iter().cloned());
                if probe_state.projection_lock.try_lock().is_ok() {
                    fence_was_free_hook.store(true, std::sync::atomic::Ordering::Release);
                }
            }));
        });
        struct ResetHook;
        impl Drop for ResetHook {
            fn drop(&mut self) {
                crate::codex_session_store::BEFORE_SAVED_SESSIONS.with(|hook| {
                    *hook.borrow_mut() = None;
                });
            }
        }
        let _reset = ResetHook;

        let prepared = SessionProjection::new(state)
            .stream_projection(false)
            .unwrap();
        assert!(
            fence_was_free.load(std::sync::atomic::Ordering::Acquire),
            "codex saved-session SQLite/stat lookup must run outside projection_lock"
        );
        let queried = seen_ids.lock().unwrap();
        assert!(queried.contains(&"native-closed-codex".to_string()));
        assert!(
            !queried.contains(&"native-archived-codex".to_string()),
            "archived Codex sessions should not trigger rollout stat checks: {queried:?}"
        );
        let archived = prepared
            .infos
            .iter()
            .find(|info| info.id == "archived-codex")
            .unwrap();
        assert_eq!(
            archived.organization.session_state,
            Some(crate::session_archive::SessionState::Archived)
        );
        assert_eq!(
            archived.memory_state,
            crate::session_types::MemoryState::Unsupported
        );
        assert_eq!(
            archived.resume_strategy,
            crate::harness::ResumeStrategy::None
        );
        assert_eq!(
            archived.resume.as_ref().map(|resume| &resume.state),
            Some(&crate::harness::ResumeState::Available),
            "deferred Codex lookup must not clobber persisted resume state on archived rows"
        );
    }

    #[tokio::test]
    async fn branch_change_during_document_discovery_rejects_session_list() {
        let (dir, state, _receiver) = input_fixture();
        let repo = git2::Repository::init(dir.path()).unwrap();
        repo.set_head("refs/heads/before").unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let root = dir.path().to_path_buf();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            git2::Repository::open(root)
                .unwrap()
                .set_head("refs/heads/after")
                .unwrap();
        }));
        let error = SessionProjection::new(state).list().unwrap_err();
        assert!(
            error.to_string().contains("location changed"),
            "final validation must inspect the branch afresh: {error}"
        );
    }

    #[tokio::test]
    async fn branch_document_discovery_does_not_hold_the_terminal_input_fence() {
        let (dir, state, _receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            let _ = entered_tx.send(());
            release_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }));
        let projection_state = state.clone();
        let projection =
            std::thread::spawn(move || SessionProjection::new(projection_state).list());
        tokio::time::timeout(std::time::Duration::from_secs(5), entered_rx)
            .await
            .unwrap()
            .unwrap();
        let input_can_enter = state.projection_lock.try_lock().is_ok();
        release_tx.send(()).unwrap();
        projection.join().unwrap().unwrap();
        assert!(
            input_can_enter,
            "document inspection must not block terminal input"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stalled_document_validation_does_not_block_real_input_delivery_or_bookkeeping() {
        use std::time::Duration;
        let (dir, state, mut receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *store.before_projection.lock().unwrap() = Some(Box::new(move || {
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(10));
        }));
        // Capture runtime identity before pausing: do not let the test itself
        // need a lock which the blocked inspector might retain.
        let (identity, sender) = {
            let sessions = state.sessions.lock().unwrap();
            let runtime = &sessions["lag-test"].runtime;
            (runtime.identity(), runtime.control_tx.clone())
        };
        let projection_state = state.clone();
        let projection =
            std::thread::spawn(move || SessionProjection::new(projection_state).list());
        let entered = tokio::time::timeout(Duration::from_secs(5), entered_rx).await;
        if !matches!(entered, Ok(Ok(()))) {
            let _ = release_tx.send(());
            let _ = projection.join();
            panic!("document validation hook was not reached");
        }
        let input_state = state.clone();
        let mut owner = tokio::spawn(async move {
            crate::runtime::terminal_runtime::submit_approved_input_to_runtime(
                &input_state,
                "lag-test",
                &identity,
                &sender,
                "x".into(),
            )
            .await
        });
        let command = tokio::time::timeout(Duration::from_secs(2), receiver.recv()).await;
        let delivered = if let Ok(Some(crate::runtime::session_runtime::RuntimeCommand::Input {
            accepted: Some(ack),
            ..
        })) = command
        {
            ack.send(Ok(())).unwrap();
            true
        } else {
            false
        };
        let completed = if delivered {
            matches!(
                tokio::time::timeout(Duration::from_secs(2), &mut owner).await,
                Ok(Ok(Ok(())))
            )
        } else {
            false
        };
        // Unblock and join before asserting, including on the red path.
        let _ = release_tx.send(());
        let projection_result = projection.join().unwrap();
        if !completed {
            owner.abort();
        }
        assert!(
            delivered,
            "document validation must not block terminal input delivery"
        );
        assert!(
            completed,
            "input bookkeeping must finish while document validation is paused"
        );
        projection_result.unwrap();
        assert!(
            state.sessions.lock().unwrap()["lag-test"]
                .capacity
                .control_revision()
                .unwrap()
                > 0
        );
        let fence_snapshot = state.input_fence_metrics.snapshot();
        assert_eq!(fence_snapshot.terminal_input.acquisitions, 2);
        let prepare = fence_snapshot
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_prepare")
            .unwrap();
        let bookkeeping = fence_snapshot
            .holders
            .iter()
            .find(|h| h.holder == "terminal_input_bookkeeping")
            .unwrap();
        assert_eq!(prepare.summary.acquisitions, 1);
        assert_eq!(bookkeeping.summary.acquisitions, 1);
    }

    #[tokio::test]
    async fn document_projection_rejects_changed_location_runtime_or_workspace_before_publication()
    {
        for change in ["binding", "runtime", "delete", "workspace", "branch"] {
            let (dir, state, _receiver) = input_fixture();
            git2::Repository::init(dir.path()).unwrap();
            std::fs::create_dir(dir.path().join("specs")).unwrap();
            std::fs::write(dir.path().join("specs/current.md"), "# Current\n").unwrap();
            let store = state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .branch_documents
                .clone();
            let identity = crate::branch_documents::identity(dir.path()).unwrap();
            let mutate = state.clone();
            let root = dir.path().to_owned();
            *store.before_projection.lock().unwrap() = Some(Box::new(move || {
                match change {
                    "binding" => {
                        mutate
                            .sessions
                            .lock()
                            .unwrap()
                            .get_mut("lag-test")
                            .unwrap()
                            .info
                            .worktree_binding = Some(crate::session_location::WorktreeBinding {
                            root: root.join("missing").display().to_string(),
                            common_dir: root.join(".git").display().to_string(),
                        })
                    }
                    "runtime" => {
                        mutate
                            .sessions
                            .lock()
                            .unwrap()
                            .get_mut("lag-test")
                            .unwrap()
                            .runtime =
                            crate::runtime::session_runtime::SessionRuntime::detached(24, 80)
                    }
                    "delete" => {
                        mutate.sessions.lock().unwrap().remove("lag-test");
                    }
                    "workspace" => {
                        // Same path is not the same workspace ownership instance.
                        let replacement = crate::test_support::test_app_state_with_workspace(&root);
                        *mutate.workspace.lock().unwrap() =
                            replacement.workspace.lock().unwrap().take();
                    }
                    "branch" => git2::Repository::open(&root)
                        .unwrap()
                        .set_head("refs/heads/replaced")
                        .unwrap(),
                    _ => unreachable!(),
                }
            }));
            assert!(SessionProjection::new(state).list().is_err(), "{change}");
            assert!(
                store.load(&identity).unwrap().is_empty(),
                "{change}: stale prepared work must not publish a branch selection"
            );
        }
    }

    #[tokio::test]
    async fn document_projection_withholds_prepared_slots_after_a_newer_pin() {
        let (dir, state, _receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        std::fs::create_dir(dir.path().join("specs")).unwrap();
        std::fs::write(dir.path().join("specs/current.md"), "# Current\n").unwrap();
        std::fs::write(dir.path().join("specs/pinned.md"), "# Pinned\n").unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let identity = crate::branch_documents::identity(dir.path()).unwrap();
        let pin = crate::branch_documents::document(
            dir.path(),
            "specs/pinned.md",
            crate::metadata::PlanSource::UserSelected,
            true,
        )
        .unwrap();
        let mutate = store.clone();
        let id = identity.clone();
        *store.before_projection.lock().unwrap() = Some(Box::new(move || {
            mutate.report(&id, pin).unwrap();
        }));
        let rows = SessionProjection::new(state).list().unwrap();
        let projection = rows[0].plan_documents.as_ref().unwrap();
        assert!(projection.steps.iter().all(|step| !step.available));
        assert!(projection
            .notice
            .as_deref()
            .unwrap()
            .contains("selection changed"));
        let current = store.load(&identity).unwrap();
        assert_eq!(current.len(), 1);
        assert!(current[0].pinned);
        assert_eq!(current[0].reference.relative_path, "specs/pinned.md");
    }

    #[tokio::test]
    async fn document_projection_allows_output_and_title_changes_during_inspection() {
        let (dir, state, _receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let mutate = state.clone();
        *store.before_projection.lock().unwrap() = Some(Box::new(move || {
            let mut sessions = mutate.sessions.lock().unwrap();
            let handle = sessions.get_mut("lag-test").unwrap();
            handle.info.label = "A newer title".into();
            handle.output_buffer.push("more output".into());
        }));
        let rows = SessionProjection::new(state).list().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "lag-test");
    }

    #[tokio::test]
    async fn branch_document_discovery_does_not_publish_after_workspace_replacement() {
        let (dir, state, _receiver) = input_fixture();
        git2::Repository::init(dir.path()).unwrap();
        std::fs::create_dir(dir.path().join("specs")).unwrap();
        std::fs::write(dir.path().join("specs/current.md"), "# Design\n").unwrap();
        let store = state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .branch_documents
            .clone();
        let identity = crate::branch_documents::identity(dir.path()).unwrap();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *store.before_scan.lock().unwrap() = Some(Box::new(move || {
            let _ = entered_tx.send(());
            release_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
        }));
        let projection_state = state.clone();
        let projection =
            std::thread::spawn(move || SessionProjection::new(projection_state).list());
        tokio::time::timeout(std::time::Duration::from_secs(5), entered_rx)
            .await
            .unwrap()
            .unwrap();
        let replacement_root = tempfile::tempdir().unwrap();
        let replacement =
            crate::test_support::test_app_state_with_workspace(replacement_root.path());
        *state.workspace.lock().unwrap() = replacement.workspace.lock().unwrap().take();
        release_tx.send(()).unwrap();
        assert!(projection.join().unwrap().is_err());
        assert!(
            store.load(&identity).unwrap().is_empty(),
            "revoked workspace must not receive scan publication"
        );
    }

    fn seed_plan_projection_benchmark_workspace(dir: &std::path::Path) -> Arc<crate::AppState> {
        git2::Repository::init(dir).unwrap();
        std::fs::create_dir(dir.join("specs")).unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir);
        let workspace = state.workspace.lock().unwrap();
        let store = &workspace.as_ref().unwrap().metadata;
        for i in 0..710 {
            let mut meta = test_session_metadata(
                format!("history-{i}"),
                "History",
                dir.display().to_string(),
                "ended",
                "2026-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
            );
            if i < 32 {
                let relative = format!("specs/plan-{i}.md");
                std::fs::write(dir.join(&relative), "# Plan").unwrap();
                meta.plan_path = Some(crate::metadata::PlanReference {
                    worktree_root: Some(dir.display().to_string()),
                    relative_path: relative,
                    source: crate::metadata::PlanSource::AgentReported,
                });
            }
            store.write_session(&meta);
        }
        drop(workspace);
        state
    }

    fn measure_plan_projection_sample(
        state: &crate::AppState,
        projection: &SessionProjection,
        cached: bool,
    ) -> f64 {
        let _gate = state.projection_lock.lock().unwrap();
        let start = std::time::Instant::now();
        let snapshot = if cached {
            projection.snapshot().unwrap()
        } else {
            projection
                .snapshot_with_plan_resolver(&mut super::resolve_openable_plan_reference)
                .unwrap()
        };
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(snapshot.infos.len(), 710);
        assert_eq!(
            snapshot
                .infos
                .iter()
                .filter(|row| row.has_openable_plan == Some(true))
                .count(),
            32
        );
        elapsed
    }

    #[test]
    #[ignore = "manual shared-state plan projection benchmark"]
    fn benchmark_plan_projection_repository_reuse() {
        let dir = tempfile::tempdir().unwrap();
        let state = seed_plan_projection_benchmark_workspace(dir.path());
        let projection = SessionProjection::new(state.clone());
        let mut uncached = Vec::new();
        let mut request_local = Vec::new();
        for i in 0..7 {
            // Alternate order to reduce a systematic warm-filesystem advantage.
            let order = if i % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            };
            for cached in order {
                let elapsed = measure_plan_projection_sample(&state, &projection, cached);
                if cached {
                    request_local.push(elapsed);
                } else {
                    uncached.push(elapsed);
                }
            }
        }
        uncached.sort_by(f64::total_cmp);
        request_local.sort_by(f64::total_cmp);
        eprintln!(
            "710-record shared-state snapshot, 32 anchored plans: uncached median {:.3} ms; request-local median {:.3} ms",
            uncached[3], request_local[3]
        );
    }

    // A plan validator stalled on filesystem/Git work must not stall the
    // same inference-map writer used by the PTY output driver.
    #[test]
    fn blocked_plan_validation_releases_inference_lock() {
        use std::sync::mpsc;
        use std::time::Duration;

        for live in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("plan.md"), "# Plan\n").unwrap();
            let state = crate::test_support::test_app_state_with_workspace(dir.path());
            let mut meta = test_session_metadata(
                "session",
                "Session",
                dir.path().display().to_string(),
                "ended",
                "2026-01-01T00:00:00Z",
                "2026-01-01T00:00:00Z",
            );
            meta.plan_path = Some(serde_json::from_str("\"plan.md\"").unwrap());
            state
                .workspace
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&meta);
            state
                .peon
                .last_inference
                .write()
                .unwrap()
                .insert("session".into(), "captured".into());
            if live {
                let (kill_tx, _) = tokio::sync::watch::channel(false);
                state.sessions.lock().unwrap().insert(
                    "session".into(),
                    crate::SessionHandle {
                        info: crate::test_support::test_session_info(
                            "session",
                            "Session",
                            dir.path().display().to_string(),
                            "running",
                            "now",
                        ),
                        kill_tx,
                        output_buffer: crate::peon::RingBuffer::new(200),
                        scan_buf: String::new(),
                        pending_work_signal: None,
                        runtime: crate::runtime::session_runtime::SessionRuntime::detached(24, 80),
                        terminal_attached: false,
                        resume_in_progress: false,
                        capacity: Default::default(),
                        active_work_hook: false,
                    },
                );
            }
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let projection_state = state.clone();
            let projection = std::thread::spawn(move || {
                SessionProjection::new(projection_state)
                    .snapshot_with_plan_resolver(&mut |root, reference| {
                        entered_tx.send(()).unwrap();
                        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                        super::resolve_openable_plan_reference(root, reference)
                    })
                    .unwrap()
            });
            entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            let (written_tx, written_rx) = mpsc::channel();
            let writer_state = state.clone();
            let writer = std::thread::spawn(move || {
                writer_state
                    .peon
                    .last_inference
                    .write()
                    .unwrap()
                    .insert("session".into(), "new output".into());
                written_tx.send(()).unwrap();
            });
            let written_while_blocked = written_rx.recv_timeout(Duration::from_secs(2)).is_ok();
            // Always unblock and join before asserting, including on regression.
            release_tx.send(()).unwrap();
            let snapshot = projection.join().unwrap();
            writer.join().unwrap();
            assert!(
                written_while_blocked,
                "plan validation retained inference lock (live={live})"
            );
            assert_eq!(snapshot.infos.len(), 1);
            assert_eq!(snapshot.infos[0].has_openable_plan, Some(true));
            assert_eq!(
                snapshot.infos[0].peon_last_inference.as_deref(),
                if live { Some("captured") } else { None }
            );
            std::fs::remove_file(dir.path().join("plan.md")).unwrap();
            let next = SessionProjection::new(state).snapshot().unwrap();
            assert_eq!(next.infos[0].has_openable_plan, Some(false));
            assert_eq!(
                next.infos[0].peon_last_inference.as_deref(),
                if live { Some("new output") } else { None }
            );
        }
    }

    #[test]
    fn legacy_closed_session_exposes_organization_and_action_precondition() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            workspace
                .as_ref()
                .unwrap()
                .metadata
                .write_session(&test_session_metadata(
                    "old",
                    "Old",
                    dir.path().display().to_string(),
                    "ended",
                    "2024-01-01T00:00:00Z",
                    "2024-01-01T00:00:00Z",
                ));
        }
        let sessions = SessionProjection::new(state).list().unwrap();
        let json = serde_json::to_value(&sessions[0]).unwrap();
        assert_eq!(json["sessionState"], "closed");
        assert!(json["sessionActionToken"]
            .as_str()
            .is_some_and(|token| !token.is_empty()));
    }

    #[test]
    fn organization_reads_release_application_state_locks() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut infos = vec![crate::test_support::test_session_info(
            "one",
            "One",
            dir.path().display().to_string(),
            "ended",
            "before",
        )];
        SessionProjection::new(state.clone()).project_organization_with(
            &mut infos,
            |store, _, info, closed, active, key| {
                assert!(
                    state.workspace.try_lock().is_ok(),
                    "workspace locked during archive read"
                );
                assert!(
                    state.sessions.try_lock().is_ok(),
                    "sessions locked during archive read"
                );
                assert!(
                    state.session_pids.try_lock().is_ok(),
                    "PIDs locked during archive read"
                );
                store.project(&info.id, &info.created_at, closed, active, &key)
            },
        );
        assert!(infos[0].organization.session_action_token.is_some());
    }

    #[test]
    fn archived_history_does_not_receive_live_workspace_guidance() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let tree_id = repo.index().unwrap().write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let signature = git2::Signature::now("Test", "test@example.com").unwrap();
        let commit_id = repo
            .commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();
        repo.branch("feature", &repo.find_commit(commit_id).unwrap(), false)
            .unwrap();
        repo.set_head("refs/heads/feature").unwrap();
        std::fs::write(dir.path().join("dirty.txt"), "uncommitted").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            for id in ["archived", "closed"] {
                let mut meta = test_session_metadata(
                    id,
                    id,
                    dir.path().display().to_string(),
                    "ended",
                    "before",
                    "before",
                );
                meta.cwd = dir.path().display().to_string();
                ws.metadata.write_session(&meta);
            }
            ws.metadata
                .organization
                .write(
                    "archived",
                    "before",
                    crate::session_archive::SessionState::Archived,
                )
                .unwrap();
        }
        {
            let workspace = state.workspace.lock().unwrap();
            let ws = workspace.as_ref().unwrap();
            let mut stale = ws.metadata.read_session("archived").unwrap();
            stale.status = "running".into();
            stale.lifecycle = "alive".into();
            stale.lifecycle_phase = "alive".into();
            ws.metadata.write_session(&stale);
            stale.id = "live".into();
            ws.metadata.write_session(&stale);
        }
        let infos = SessionProjection::new(state).list().unwrap();
        let live = infos.iter().find(|info| info.id == "live").unwrap();
        assert!(
            !live
                .recommendation
                .as_deref()
                .unwrap_or("")
                .contains("Multiple sessions"),
            "archived stale metadata must not count as a second current session"
        );
        assert!(live.conflict_warning.is_none());
        let archived = infos.iter().find(|info| info.id == "archived").unwrap();
        let closed = infos.iter().find(|info| info.id == "closed").unwrap();
        assert!(
            closed.recommendation.is_some(),
            "fixture must derive current guidance"
        );
        assert!(archived.recommendation.is_none());
        assert!(archived.conflict_warning.is_none());
        assert_eq!(
            archived.dirty,
            Some(true),
            "read-only Git context remains available"
        );
    }

    #[test]
    fn exposes_a_constructor_for_shared_app_state() {
        let _constructor: fn(Arc<AppState>) -> SessionProjection = SessionProjection::new;
    }

    fn warning_repo(path: &std::path::Path) -> git2::Repository {
        std::fs::create_dir_all(path).unwrap();
        let mut options = git2::RepositoryInitOptions::new();
        options.initial_head("main");
        let repo = git2::Repository::init_opts(path, &options).unwrap();
        let id = repo.index().unwrap().write_tree().unwrap();
        {
            let tree = repo.find_tree(id).unwrap();
            let sig = git2::Signature::now("test", "test@example.com").unwrap();
            repo.commit(Some("HEAD"), &sig, &sig, "base", &tree, &[])
                .unwrap();
        }
        repo
    }

    fn warning_session(
        id: &str,
        cwd: &std::path::Path,
        status: &str,
    ) -> crate::session_types::SessionInfo {
        std::fs::create_dir_all(cwd).unwrap();
        crate::test_support::test_session_info(id, id, cwd.display().to_string(), status, "now")
    }

    #[test]
    fn checkpoint_head_accepts_root_aliases_but_not_another_sessions_git_context() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("workspace");
        let repo = warning_repo(&root);
        let other = temp.path().join("other");
        warning_repo(&other);
        let child = root.join("child");
        std::fs::create_dir(&child).unwrap();
        let alias = child.join("..");
        let checkpoint = serde_json::json!({
            "text": "Tests passed",
            "kind": "automatic",
            "observedAt": "now",
            "headOid": repo.head().unwrap().target().unwrap().to_string()
        });
        let mut infos = ["alias", "different"].map(|id| {
            let mut info = warning_session(id, &alias, "running");
            info.at_usage_limit = Some(true);
            info.provenance.handover_checkpoint =
                Some(serde_json::from_value(checkpoint.clone()).unwrap());
            info
        });
        let effective = [("different".to_owned(), other.display().to_string())].into();
        super::enrich_sessions_with_git_context(&mut infos, &effective, |path| {
            crate::git::GitContext {
                repo_root: Some(path.canonicalize().unwrap().display().to_string()),
                ..Default::default()
            }
        });
        assert_eq!(
            infos.map(|info| info.provenance.handover_checkpoint.unwrap().head_changed),
            [Some(false), None]
        );
    }

    #[test]
    fn shared_worktree_subdirectories_warn_for_primary_and_linked_checkouts() {
        for linked in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let primary = temp.path().join("primary");
            let repo = warning_repo(&primary);
            let root = if linked {
                let path = temp.path().join("linked");
                repo.worktree("feature", &path, None).unwrap();
                path
            } else {
                primary
            };
            std::fs::write(root.join("dirty.txt"), "dirty\n").unwrap();
            let mut archived = warning_session("archived", &root, "running");
            archived.organization.session_state =
                Some(crate::session_archive::SessionState::Archived);
            let infos = vec![
                warning_session("one", &root.join("src"), "running"),
                warning_session("two", &root.join("tests"), "creating"),
                warning_session("ended", &root, "ended"),
                archived,
            ];
            let state = crate::test_support::test_app_state_with_workspace(temp.path());
            let projected = SessionProjection::new(state).enrich_workspace(infos);
            for info in &projected[..2] {
                assert!(
                    info.conflict_warning
                        .as_deref()
                        .is_some_and(|s| s.contains("2 sessions")),
                    "linked={linked}: {}",
                    info.id
                );
                assert!(
                    info.recommendation
                        .as_deref()
                        .is_some_and(|s| s.starts_with("Multiple sessions")),
                    "linked={linked}: {}",
                    info.id
                );
            }
            assert!(projected[2].conflict_warning.is_none());
            assert!(projected[3].conflict_warning.is_none());
            assert!(projected[3].recommendation.is_none());
        }
    }

    #[test]
    fn shared_worktree_domains_separate_worktrees_clones_nested_repos_and_submodules() {
        let temp = tempfile::tempdir().unwrap();
        let primary = temp.path().join("primary");
        let repo = warning_repo(&primary);
        let linked = temp.path().join("linked");
        repo.worktree("feature", &linked, None).unwrap();
        let cloned = temp.path().join("clone");
        git2::Repository::clone(primary.to_str().unwrap(), &cloned).unwrap();
        let nested = primary.join("nested");
        warning_repo(&nested);
        let upstream = temp.path().join("upstream");
        warning_repo(&upstream);
        let output = std::process::Command::new("git")
            .args([
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--quiet",
            ])
            .arg(&upstream)
            .arg("submodule")
            .current_dir(&primary)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let roots = [
            primary.clone(),
            linked,
            cloned,
            nested,
            primary.join("submodule"),
        ];
        let infos = roots
            .iter()
            .enumerate()
            .map(|(i, root)| {
                std::fs::write(root.join("dirty.txt"), "dirty\n").unwrap();
                warning_session(&format!("session-{i}"), &root.join("child"), "running")
            })
            .collect();
        let state = crate::test_support::test_app_state_with_workspace(temp.path());
        let projected = SessionProjection::new(state).enrich_workspace(infos);
        assert!(projected.iter().all(|info| info.dirty == Some(true)));
        assert!(projected.iter().all(|info| info.conflict_warning.is_none()));
        assert!(projected.iter().all(|info| !info
            .recommendation
            .as_deref()
            .is_some_and(|s| s.starts_with("Multiple sessions"))));
        let roots = projected
            .iter()
            .map(|info| info.repo_root.as_ref().unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(roots.len(), 5);
    }

    #[test]
    fn shared_worktree_grouping_uses_reported_and_bound_locations() {
        let temp = tempfile::tempdir().unwrap();
        let primary = temp.path().join("primary");
        let repo = warning_repo(&primary);
        let linked = temp.path().join("linked");
        repo.worktree("feature", &linked, None).unwrap();
        for root in [&primary, &linked] {
            std::fs::write(root.join("dirty.txt"), "dirty\n").unwrap();
        }
        let mut bound = warning_session("bound", &linked, "running");
        bound.worktree_binding = Some(
            crate::session_location::WorktreeBinding::resolve(
                linked.to_str().unwrap(),
                primary.to_str().unwrap(),
            )
            .unwrap(),
        );
        let infos = vec![
            warning_session("primary", &primary, "running"),
            warning_session("linked", &linked, "running"),
            warning_session("reported", &primary, "running"),
            bound,
        ];
        let state = crate::test_support::test_app_state_with_workspace(temp.path());
        state.peon.reported_cwd.write().unwrap().extend([
            (
                "reported".into(),
                linked.join("child").display().to_string(),
            ),
            ("bound".into(), linked.display().to_string()),
        ]);
        std::fs::create_dir(linked.join("child")).unwrap();
        let projected = SessionProjection::new(state).enrich_workspace(infos);
        for info in &projected {
            assert!(
                info.conflict_warning
                    .as_deref()
                    .is_some_and(|s| s.contains("2 sessions")),
                "{}",
                info.id
            );
            assert!(info
                .recommendation
                .as_deref()
                .is_some_and(|s| s.starts_with("Multiple sessions")));
        }
        assert_eq!(projected[0].repo_root, projected[3].repo_root);
        assert_eq!(projected[1].repo_root, projected[2].repo_root);
        assert_ne!(projected[0].repo_root, projected[1].repo_root);
        assert_eq!(
            projected[3].git_context_source,
            Some(crate::session_location::GitLocationSource::Agent)
        );
    }

    #[test]
    fn shared_worktree_counts_exclude_unavailable_bindings() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repo");
        warning_repo(&root);
        let foreign = warning_repo(&temp.path().join("foreign"));
        std::fs::write(root.join("dirty.txt"), "dirty\n").unwrap();
        let mut invalid = warning_session("unavailable", &root, "running");
        invalid.worktree_binding = Some(crate::session_location::WorktreeBinding {
            root: root.canonicalize().unwrap().display().to_string(),
            common_dir: foreign
                .commondir()
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
        });
        let infos = vec![warning_session("healthy", &root, "running"), invalid];
        let state = crate::test_support::test_app_state_with_workspace(temp.path());
        let projected = SessionProjection::new(state).enrich_workspace(infos);
        assert!(projected.iter().all(|info| info.conflict_warning.is_none()));
        assert!(projected[0].recommendation.is_none());
        assert_eq!(projected[1].dirty, None);
        assert!(projected[1]
            .recommendation
            .as_deref()
            .unwrap()
            .contains("unavailable"));
    }

    #[test]
    fn git_binding_validation_scales_with_distinct_identities_and_refreshes() {
        use std::{collections::HashMap, path::Path};
        let temp = tempfile::tempdir().unwrap();
        let primary = temp.path().join("primary");
        let other = temp.path().join("other");
        warning_repo(&primary);
        warning_repo(&other);
        let valid = crate::session_location::WorktreeBinding::resolve(
            primary.to_str().unwrap(),
            primary.to_str().unwrap(),
        )
        .unwrap();
        let second = crate::session_location::WorktreeBinding::resolve(
            other.to_str().unwrap(),
            other.to_str().unwrap(),
        )
        .unwrap();
        let invalid = crate::session_location::WorktreeBinding {
            root: valid.root.clone(),
            common_dir: second.common_dir.clone(),
        };
        let bindings = [valid, second, invalid];
        let mut infos = (0..300)
            .map(|i| {
                let binding = bindings[i % 3].clone();
                let mut info =
                    warning_session(&format!("session-{i}"), Path::new(&binding.root), "running");
                info.worktree_binding = Some(binding);
                info
            })
            .collect::<Vec<_>>();
        let mut validations = 0;
        super::enrich_sessions_with_git_context_using(
            &mut infos,
            &HashMap::new(),
            |binding| {
                validations += 1;
                binding.validate().is_ok()
            },
            crate::git::worktree_root,
            crate::git::detect,
        );
        for (i, info) in infos.iter().enumerate() {
            assert_eq!(
                info.dirty.is_some(),
                i % 3 != 2,
                "invalid identity must not inherit another binding's result"
            );
        }
        assert_eq!(
            validations, 3,
            "history must not multiply binding validation"
        );

        std::fs::remove_dir_all(&primary).unwrap();
        validations = 0;
        super::enrich_sessions_with_git_context_using(
            &mut infos,
            &HashMap::new(),
            |binding| {
                validations += 1;
                binding.validate().is_ok()
            },
            crate::git::worktree_root,
            crate::git::detect,
        );
        assert_eq!(validations, 3, "each invocation must revalidate");
        for (i, info) in infos.iter().enumerate() {
            assert_eq!(
                info.dirty.is_some(),
                i % 3 == 1,
                "removed repositories must become unavailable"
            );
        }
    }

    #[test]
    fn git_root_discovery_scales_with_distinct_effective_directories() {
        let repo = tempfile::tempdir().unwrap();
        let repo_root = git2::Repository::init(repo.path())
            .unwrap()
            .workdir()
            .unwrap()
            .to_path_buf();
        let child = repo.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let other_root = git2::Repository::init(other.path())
            .unwrap()
            .workdir()
            .unwrap()
            .to_path_buf();
        let paths = [repo.path(), child.as_path(), outside.path(), other.path()];
        let mut infos = (0..700)
            .map(|i| {
                crate::test_support::test_session_info(
                    &format!("session-{i}"),
                    "Session",
                    "/stale-launch-directory",
                    "running",
                    "now",
                )
            })
            .collect::<Vec<_>>();
        let effective_cwds = infos
            .iter()
            .enumerate()
            .map(|(i, info)| (info.id.clone(), paths[i % 4].display().to_string()))
            .collect();
        let mut root_reads = 0;
        let mut scans = 0;
        super::enrich_sessions_with_git_context_using(
            &mut infos,
            &effective_cwds,
            |binding| binding.validate().is_ok(),
            |cwd| {
                root_reads += 1;
                crate::git::worktree_root(cwd)
            },
            |cwd| {
                scans += 1;
                crate::git::GitContext {
                    repo_root: Some(cwd.display().to_string()),
                    ..Default::default()
                }
            },
        );
        assert_eq!(
            root_reads, 4,
            "history size must not multiply repository opens, including non-repositories"
        );
        assert_eq!(scans, 3, "subdirectories must still share their root scan");
        assert_eq!(
            infos[0].repo_root.as_deref().map(std::path::Path::new),
            Some(repo_root.as_path())
        );
        assert_eq!(infos[1].repo_root, infos[0].repo_root);
        assert_eq!(
            infos[3].repo_root.as_deref().map(std::path::Path::new),
            Some(other_root.as_path())
        );
    }

    #[test]
    fn git_root_discovery_refreshes_between_projections() {
        let parent = tempfile::tempdir().unwrap();
        let child = parent.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let mut infos = vec![crate::test_support::test_session_info(
            "one",
            "One",
            child.display().to_string(),
            "running",
            "now",
        )];
        let mut detected_paths = Vec::new();
        let mut expected_paths = vec![child];
        for initialize in [false, true] {
            if initialize {
                let repo = git2::Repository::init(parent.path()).unwrap();
                expected_paths.push(repo.workdir().unwrap().to_path_buf());
            }
            super::enrich_sessions_with_git_context(
                &mut infos,
                &std::collections::HashMap::new(),
                |cwd| {
                    detected_paths.push(cwd.to_path_buf());
                    crate::git::GitContext::default()
                },
            );
        }
        assert_eq!(detected_paths, expected_paths);
    }

    #[test]
    fn git_context_cache_survives_separate_projection_requests() {
        let workspace = tempfile::tempdir().unwrap();
        let repo_dir = tempfile::tempdir().unwrap();
        git2::Repository::init(repo_dir.path()).unwrap();
        let file = repo_dir.path().join("new.txt");
        std::fs::write(&file, "first\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(workspace.path());
        let infos = vec![crate::test_support::test_session_info(
            "one",
            "One",
            repo_dir.path().display().to_string(),
            "running",
            "now",
        )];
        let first = SessionProjection::new(state.clone()).enrich_workspace(infos.clone());
        assert_eq!(first[0].line_changes.unwrap().additions, 1);

        std::fs::write(&file, "first\nsecond\n").unwrap();
        let second = SessionProjection::new(state).enrich_workspace(infos);
        assert_eq!(
            second[0].line_changes.unwrap().additions,
            1,
            "a separate poll must reuse the Git result within its TTL"
        );
    }

    #[test]
    fn git_context_cache_reuses_scans_but_refreshes_at_expiry() {
        let dir = tempfile::tempdir().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        let file = dir.path().join("new.txt");
        std::fs::write(&file, "first\n").unwrap();
        let mut cache = super::GitContextCache::default();
        let now = std::time::Instant::now();
        let mut calls = 0;
        let mut detect = |cwd: &std::path::Path| {
            calls += 1;
            crate::git::detect(cwd)
        };
        let first = cache.get_or_detect(dir.path(), now, &mut detect);
        assert_eq!(first.line_changes.unwrap().additions, 1);
        std::fs::write(&file, "first\nsecond\n").unwrap();
        let reused = cache.get_or_detect(
            dir.path(),
            now + std::time::Duration::from_secs(4),
            &mut detect,
        );
        assert_eq!(reused.line_changes.unwrap().additions, 1);
        let refreshed = cache.get_or_detect(
            dir.path(),
            now + std::time::Duration::from_secs(5),
            &mut detect,
        );
        assert_eq!(refreshed.line_changes.unwrap().additions, 2);
        assert_eq!(refreshed.changed_files, 1);
        assert!(refreshed.dirty);
        assert_eq!(calls, 2, "a cache hit must skip the expensive detector");
    }

    #[test]
    fn git_context_cache_keeps_distinct_roots_and_evicts_oldest_when_full() {
        let mut cache = super::GitContextCache::default();
        let now = std::time::Instant::now();
        let context = crate::git::GitContext {
            repo_root: None,
            branch: None,
            dirty: false,
            changed_files: 0,
            line_changes: None,
            is_worktree: false,
            unavailable_reason: None,
        };
        for i in 0..513 {
            let path = std::path::PathBuf::from(format!("repo-{i}"));
            cache.get_or_detect(&path, now + std::time::Duration::from_millis(i), |_| {
                context.clone()
            });
        }
        assert_eq!(cache.entries.len(), 512);
        assert!(!cache.entries.contains_key(std::path::Path::new("repo-0")));
        assert!(cache.entries.contains_key(std::path::Path::new("repo-1")));
        assert!(cache.entries.contains_key(std::path::Path::new("repo-512")));
        cache.get_or_detect(
            std::path::Path::new("fresh"),
            now + std::time::Duration::from_secs(6),
            |_| context,
        );
        assert_eq!(
            cache.entries.len(),
            1,
            "unused expired roots must be removed"
        );
    }

    #[test]
    fn git_context_cache_shares_subdirectories_without_caching_session_recommendations() {
        let workspace = tempfile::tempdir().unwrap();
        let repo_dir = tempfile::tempdir().unwrap();
        git2::Repository::init(repo_dir.path()).unwrap();
        let child = repo_dir.path().join("child");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("new.txt"), "first\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(workspace.path());
        let mut infos = vec![crate::test_support::test_session_info(
            "one",
            "One",
            child.display().to_string(),
            "running",
            "now",
        )];
        let first = SessionProjection::new(state.clone()).enrich_workspace(infos.clone());
        assert!(first[0].recommendation.is_some());
        infos.push(crate::test_support::test_session_info(
            "two",
            "Two",
            child.display().to_string(),
            "running",
            "now",
        ));
        infos.push(crate::test_support::test_session_info(
            "three",
            "Three",
            repo_dir.path().display().to_string(),
            "running",
            "now",
        ));
        let projected = SessionProjection::new(state.clone()).enrich_workspace(infos);
        assert_eq!(state.git_context_cache.lock().unwrap().entries.len(), 1);
        assert_eq!(projected[0].line_changes.unwrap().additions, 1);
        assert_eq!(projected[2].line_changes.unwrap().additions, 1);
        assert_ne!(projected[0].recommendation, first[0].recommendation);
        // The root session shares the same checkout as both child-directory sessions.
        for info in &projected {
            assert!(info
                .conflict_warning
                .as_deref()
                .is_some_and(|s| s.contains("3 sessions")));
            assert_eq!(info.recommendation, projected[0].recommendation);
        }
    }

    #[test]
    fn git_context_cache_is_cleared_when_a_workspace_is_adopted() {
        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let next_workspace = tempfile::tempdir().unwrap();
        let repo_dir = tempfile::tempdir().unwrap();
        git2::Repository::init(repo_dir.path()).unwrap();
        let file = repo_dir.path().join("new.txt");
        std::fs::write(&file, "first\n").unwrap();
        {
            let state = crate::test_support::test_app_state_with_workspace(workspace.path());
            let infos = vec![crate::test_support::test_session_info(
                "one",
                "One",
                repo_dir.path().display().to_string(),
                "running",
                "now",
            )];
            SessionProjection::new(state.clone()).enrich_workspace(infos.clone());
            std::fs::write(&file, "first\nsecond\n").unwrap();
            crate::session_application::SessionApplication::new(state.clone())
                .open_workspace(next_workspace.path().to_path_buf(), home.path())
                .unwrap();
            let projected = SessionProjection::new(state).enrich_workspace(infos);
            assert_eq!(projected[0].line_changes.unwrap().additions, 2);
        }
    }

    #[test]
    fn git_context_cache_keeps_linked_worktrees_separate() {
        let workspace = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let main = root.path().join("main");
        let linked = root.path().join("linked");
        let repo = git2::Repository::init(&main).unwrap();
        let mut index = repo.index().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = git2::Signature::now("Test", "test@example.invalid").unwrap();
        repo.commit(Some("HEAD"), &signature, &signature, "initial", &tree, &[])
            .unwrap();
        repo.worktree("linked", &linked, None).unwrap();
        std::fs::write(main.join("new.txt"), "one\n").unwrap();
        std::fs::write(linked.join("new.txt"), "one\ntwo\n").unwrap();
        let state = crate::test_support::test_app_state_with_workspace(workspace.path());
        let infos = vec![
            crate::test_support::test_session_info(
                "one",
                "One",
                main.display().to_string(),
                "running",
                "now",
            ),
            crate::test_support::test_session_info(
                "two",
                "Two",
                linked.display().to_string(),
                "running",
                "now",
            ),
        ];
        let first = SessionProjection::new(state.clone()).enrich_workspace(infos.clone());
        assert_eq!(first[0].line_changes.unwrap().additions, 1);
        assert_eq!(first[1].line_changes.unwrap().additions, 2);
        assert_eq!(first[0].is_worktree, Some(false));
        assert_eq!(first[1].is_worktree, Some(true));
        std::fs::write(main.join("new.txt"), "three\nfour\nfive\n").unwrap();
        let cached = SessionProjection::new(state.clone()).enrich_workspace(infos);
        assert_eq!(cached[0].line_changes.unwrap().additions, 1);
        assert_eq!(cached[1].line_changes.unwrap().additions, 2);
        assert_eq!(state.git_context_cache.lock().unwrap().entries.len(), 2);
    }

    fn registry() -> crate::harness::registry::ResolvedHarnessRegistry {
        let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
        resolve_document(&builtins, &HarnessUserDocument::default()).unwrap()
    }

    /// A remembered session's `meta.last_activity` is a required, always-set
    /// field, so `remembered_session_info` must surface it directly rather
    /// than falling back to `created_at` — pins the deliberate decision
    /// documented on `session_view::project_session_info` (issue #399).
    #[test]
    fn remembered_session_info_uses_metas_last_activity_without_falling_back_to_created_at() {
        let meta = test_session_metadata(
            "remembered-1",
            "Remembered",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );

        let info = remembered_session_info(
            &meta,
            &registry(),
            None,
            &Default::default(),
            &mut super::resolve_openable_plan_reference,
        );

        assert_eq!(info.created_at, "2026-06-28T09:00:00Z");
        assert_eq!(
            info.last_activity_at.as_deref(),
            Some("2026-06-28T09:05:00Z")
        );
    }

    #[test]
    fn retired_aider_history_keeps_its_identity_without_resume_actions() {
        let mut meta = test_session_metadata(
            "old-session",
            "Original task",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        meta.harness = "aider".into();
        let info = remembered_session_info(
            &meta,
            &registry(),
            None,
            &Default::default(),
            &mut super::resolve_openable_plan_reference,
        );
        assert_eq!(info.harness_id.as_deref(), Some("aider"));
        assert_eq!(info.label, "Original task");
        assert!(info.resume_options.iter().all(|option| !option.available));
    }

    /// A remembered session has no live handle to fall back to; a field
    /// `meta` doesn't carry must come out `None`, not silently substituted
    /// from a stray baseline value (issue #399).
    #[test]
    fn remembered_session_info_leaves_unset_meta_fields_absent() {
        let meta = test_session_metadata(
            "remembered-2",
            "Remembered",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        assert!(meta.summary.is_none());
        assert!(meta.repo_root.is_none());

        let info = remembered_session_info(
            &meta,
            &registry(),
            None,
            &Default::default(),
            &mut super::resolve_openable_plan_reference,
        );

        assert_eq!(info.summary, None);
        assert_eq!(info.repo_root, None);
        assert_eq!(info.memory_state, MemoryState::Remembered);
    }

    /// `meta.attention` is normalized to `None` whenever `lifecycle != "alive"`
    /// (`metadata::reconcile`), which every remembered session satisfies —
    /// so routing through the shared alive-only attention rule in
    /// `project_session_info` is a no-op for this path, not a behavior
    /// change (issue #399).
    #[test]
    fn remembered_session_info_never_reports_attention_for_a_dead_session() {
        let mut meta = test_session_metadata(
            "remembered-3",
            "Remembered",
            "/tmp/project",
            "ended",
            "2026-06-28T09:00:00Z",
            "2026-06-28T09:05:00Z",
        );
        meta.lifecycle = "dead".into();

        let info = remembered_session_info(
            &meta,
            &registry(),
            None,
            &Default::default(),
            &mut super::resolve_openable_plan_reference,
        );

        assert_eq!(info.attention, None);
    }

    #[test]
    fn location_inputs_capture_batch_matches_per_row_capture_across_cases() {
        let (dir, state, _rx) = input_fixture();
        let ws_path = dir.path().display().to_string();
        let live_id = "lag-test".to_string();
        let vanished_live_id = "vanished-live".to_string();
        let remembered_id = "remembered-batch".to_string();
        let invalid_id = "../invalid".to_string();

        {
            let ws = state.workspace.lock().unwrap();
            let metadata = &ws.as_ref().unwrap().metadata;
            let mut vanished_meta = test_session_metadata(
                vanished_live_id.clone(),
                "Vanished",
                ws_path.clone(),
                "ended",
                "2026-11-10T10:00:00Z",
                "2026-11-10T10:05:00Z",
            );
            vanished_meta.cwd = format!("{ws_path}/vanished");
            metadata.write_session(&vanished_meta);
            let mut remembered_meta = test_session_metadata(
                remembered_id.clone(),
                "Remembered",
                ws_path.clone(),
                "ended",
                "2026-11-10T10:00:00Z",
                "2026-11-10T10:05:00Z",
            );
            remembered_meta.cwd = format!("{ws_path}/remembered");
            metadata.write_session(&remembered_meta);
        }
        state
            .peon
            .reported_cwd
            .write()
            .unwrap()
            .insert(live_id.clone(), format!("{ws_path}/reported"));
        state
            .session_pids
            .lock()
            .unwrap()
            .insert(live_id.clone(), 4242);

        let mut remembered_info = crate::test_support::test_session_info(
            &remembered_id,
            "Remembered",
            format!("{ws_path}/from-info"),
            "ended",
            "2026-11-10T10:00:00Z",
        );
        remembered_info.worktree_binding = Some(crate::session_location::WorktreeBinding {
            root: format!("{ws_path}/wt"),
            common_dir: format!("{ws_path}/.git"),
        });
        let infos = vec![
            crate::test_support::test_session_info(
                &live_id,
                "Live",
                ws_path.clone(),
                "running",
                "now",
            ),
            crate::test_support::test_session_info(
                &vanished_live_id,
                "Vanished",
                format!("{ws_path}/stale-live"),
                "running",
                "now",
            ),
            remembered_info,
            crate::test_support::test_session_info(
                &invalid_id,
                "Invalid",
                ws_path.clone(),
                "ended",
                "now",
            ),
        ];
        let live_ids: std::collections::HashSet<String> =
            [live_id.clone(), vanished_live_id.clone()]
                .into_iter()
                .collect();

        let expected: std::collections::HashMap<_, _> = infos
            .iter()
            .map(|info| {
                let remembered = (!live_ids.contains(&info.id)).then_some(info);
                (
                    info.id.clone(),
                    super::LocationInputs::capture_with_remembered(&state, &info.id, remembered),
                )
            })
            .collect();
        let actual = super::LocationInputs::capture_batch(&state, &infos, &live_ids);
        assert_eq!(actual, expected);
        assert_eq!(
            actual[&remembered_id].as_ref().unwrap().cwd,
            format!("{ws_path}/from-info")
        );
        assert_eq!(
            actual[&vanished_live_id].as_ref().unwrap().cwd,
            format!("{ws_path}/vanished")
        );
        assert_eq!(actual[&live_id].as_ref().unwrap().pid, Some(4242));
        assert_eq!(actual[&invalid_id], None);

        // Absent workspace must return None for every row, matching subject_info.
        *state.workspace.lock().unwrap() = None;
        let absent = super::LocationInputs::capture_batch(&state, &infos, &live_ids);
        assert_eq!(absent.len(), infos.len());
        assert!(absent.values().all(Option::is_none));
    }
}
