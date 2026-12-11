//! Bounded, read-only Git comparisons. Only private temporary repositories are written.
use git2::{Oid, Repository, Tree};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Component, Path},
    time::{Duration, Instant},
};
/// Ordinary calls retain the original five-second expression. Only a scoped
/// Windows capture owner can select a different admission clock.
#[inline]
pub(crate) fn capture_time_exceeded(start: Instant) -> bool {
    #[cfg(windows)]
    if let Some(exceeded) = capture_control::check(start) {
        return exceeded;
    }
    start.elapsed() > Duration::from_secs(5)
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureStop {
    Time,
    Cancelled,
}

#[cfg(all(test, windows))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProbeFsStop {
    Candidate,
    Clock,
}

#[cfg(windows)]
mod capture_control {
    #[cfg(test)]
    use super::ProbeFsStop;
    use super::{CaptureStop, Duration, ExactHead, Instant, EXTENDED_BUDGET};
    use std::{
        cell::RefCell,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };

    struct Control {
        longer: bool,
        admission: Instant,
        cancel: Arc<AtomicBool>,
        observed: Option<CaptureStop>,
        #[cfg(test)]
        fs_stop: Option<ProbeFsStop>,
        expected: Option<ExactHead>,
        initial_head: Option<ExactHead>,
        selected_hard_time: bool,
        selected_partial_time: bool,
        #[cfg(test)]
        scratch: Option<std::path::PathBuf>,
        #[cfg(test)]
        root_custody: Option<Duration>,
        #[cfg(test)]
        first_visit: Option<Box<dyn FnOnce()>>,
    }

    thread_local! {
        static CONTROL: RefCell<Option<Control>> = const { RefCell::new(None) };
    }

    fn reason(control: &Control) -> Option<CaptureStop> {
        if control.observed == Some(CaptureStop::Cancelled)
            || control.cancel.load(Ordering::Acquire)
        {
            Some(CaptureStop::Cancelled)
        } else if control.admission.elapsed() >= EXTENDED_BUDGET {
            Some(CaptureStop::Time)
        } else {
            None
        }
    }

    pub(super) fn run<T>(
        longer: bool,
        admission: Instant,
        cancel: Arc<AtomicBool>,
        expected: Option<ExactHead>,
        #[cfg(test)] first_visit: Option<Box<dyn FnOnce()>>,
        operation: impl FnOnce() -> T,
    ) -> T {
        CONTROL.with(|slot| {
            assert!(slot.borrow().is_none(), "nested capture probe");
            *slot.borrow_mut() = Some(Control {
                longer,
                admission,
                cancel,
                observed: None,
                #[cfg(test)]
                fs_stop: None,
                expected,
                initial_head: None,
                selected_hard_time: false,
                selected_partial_time: false,
                #[cfg(test)]
                scratch: None,
                #[cfg(test)]
                root_custody: None,
                #[cfg(test)]
                first_visit,
            });
        });
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                CONTROL.with(|slot| {
                    slot.borrow_mut().take();
                });
            }
        }
        let _reset = Reset;
        operation()
    }

    pub(super) fn check(local_start: Instant) -> Option<bool> {
        CONTROL.with(|slot| {
            let mut slot = slot.borrow_mut();
            let control = slot.as_mut()?;
            let stop = if control.longer {
                reason(control)
            } else {
                (local_start.elapsed() > Duration::from_secs(5)).then_some(CaptureStop::Time)
            };
            if stop.is_some() {
                control.observed = stop;
            }
            Some(stop.is_some())
        })
    }

    pub(super) fn current_stop() -> Option<CaptureStop> {
        CONTROL.with(|slot| {
            let mut slot = slot.borrow_mut();
            let control = slot.as_mut()?;
            if !control.longer {
                return None;
            }
            let stop = reason(control);
            if stop.is_some() {
                control.observed = stop;
            }
            stop
        })
    }

    pub(super) fn active() -> bool {
        CONTROL.with(|slot| slot.borrow().is_some())
    }

    pub(super) fn expected() -> Option<ExactHead> {
        CONTROL.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|control| control.expected.clone())
        })
    }

    pub(super) fn set_initial_head(head: Option<ExactHead>) {
        CONTROL.with(|slot| {
            if let Some(control) = slot.borrow_mut().as_mut() {
                control.initial_head = head;
            }
        });
    }

    pub(super) fn selected_time(hard: bool) {
        CONTROL.with(|slot| {
            if let Some(control) = slot.borrow_mut().as_mut() {
                if hard {
                    control.selected_hard_time = true;
                } else {
                    control.selected_partial_time = true;
                }
            }
        });
    }

    pub(super) fn outcome(result: &Result<super::Capture, String>) -> (Option<ExactHead>, bool) {
        CONTROL.with(|slot| {
            let slot = slot.borrow();
            let control = slot.as_ref().expect("active capture control");
            let time_stop = !control.longer
                && control.observed == Some(CaptureStop::Time)
                && match result {
                    Err(_) => control.selected_hard_time,
                    Ok(capture) => capture.partial && control.selected_partial_time,
                };
            (control.initial_head.clone(), time_stop)
        })
    }

    pub(super) fn longer_active() -> bool {
        CONTROL.with(|slot| slot.borrow().as_ref().is_some_and(|control| control.longer))
    }

    pub(super) fn observed() -> Option<CaptureStop> {
        CONTROL.with(|slot| slot.borrow().as_ref().and_then(|control| control.observed))
    }

    // probe_stop records an observed clock/cancel condition, not an
    // exclusive cause. Record traversal's actual selected limit separately.
    #[cfg(test)]
    pub(super) fn note_fs_stop(candidate: bool) {
        CONTROL.with(|slot| {
            if let Some(control) = slot.borrow_mut().as_mut() {
                control.fs_stop.get_or_insert(if candidate {
                    ProbeFsStop::Candidate
                } else {
                    ProbeFsStop::Clock
                });
            }
        });
    }

    #[cfg(test)]
    pub(super) fn note_scratch(path: &std::path::Path) {
        CONTROL.with(|slot| {
            if let Some(control) = slot.borrow_mut().as_mut() {
                control.scratch = Some(path.to_owned());
            }
        });
    }

    #[cfg(test)]
    pub(super) fn finish_evidence() -> (Option<ProbeFsStop>, Option<bool>, Option<Duration>) {
        CONTROL.with(|slot| {
            let slot = slot.borrow();
            let control = slot.as_ref().expect("active probe");
            (
                control.fs_stop,
                control
                    .scratch
                    .as_ref()
                    .map(|path| path.try_exists().is_ok_and(|exists| !exists)),
                control.root_custody,
            )
        })
    }

    #[cfg(test)]
    pub(super) fn custody_start() -> Option<Instant> {
        CONTROL.with(|slot| slot.borrow().is_some().then(Instant::now))
    }

    #[cfg(test)]
    pub(super) fn custody_finished(start: Instant) {
        CONTROL.with(|slot| {
            if let Some(control) = slot.borrow_mut().as_mut() {
                control.root_custody = Some(start.elapsed());
            }
        });
    }

    #[cfg(test)]
    pub(super) fn visit_checkpoint() {
        let hook = CONTROL.with(|slot| {
            slot.borrow_mut()
                .as_mut()
                .and_then(|control| control.first_visit.take())
        });
        if let Some(hook) = hook {
            hook();
        }
    }
}

#[cfg(windows)]
pub(crate) fn capture_control_checkpoint() -> Result<(), String> {
    match capture_control::current_stop() {
        Some(CaptureStop::Cancelled) => Err("Inspection cancelled.".into()),
        Some(CaptureStop::Time) => {
            Err("Inspection time budget exhausted; comparison unavailable.".into())
        }
        None => Ok(()),
    }
}

#[cfg(all(test, windows))]
pub(crate) fn extended_probe_note_fs_stop(candidate: bool) {
    capture_control::note_fs_stop(candidate);
}

/// The controlled path must surface a nested typed traversal stop rather than
/// losing it at the directory boundary. The extended mode also stops on any
/// nested error; the default ordinary path retains its existing behavior.
#[cfg(windows)]
pub(crate) fn preserve_controlled_walk_error(error: &std::io::Error) -> bool {
    capture_control::active()
        && (capture_control::longer_active()
            || error
                .get_ref()
                .is_some_and(|cause| cause.is::<crate::git_changes_fs::TraversalBudgetStop>()))
}

#[cfg(all(test, windows))]
pub(crate) struct ProbeRootCustody(Option<Instant>);

#[cfg(all(test, windows))]
impl Drop for ProbeRootCustody {
    fn drop(&mut self) {
        if let Some(start) = self.0 {
            capture_control::custody_finished(start);
        }
    }
}

#[cfg(all(test, windows))]
// Measured after all ancestor pins are acquired and before their release:
// a lower bound on the total root pin lifetime.
pub(crate) fn extended_probe_root_custody() -> ProbeRootCustody {
    ProbeRootCustody(capture_control::custody_start())
}

pub(crate) const EXTENDED_BUDGET: Duration = Duration::from_secs(60);
pub const INPUT_LIMIT: usize = 1024 * 1024;
const PATCH_LIMIT: usize = 256 * 1024;
const TOTAL_LIMIT: usize = 4 * 1024 * 1024;
const CANDIDATES: usize = 10_000;
pub const MAX_BRANCH_COMMITS: usize = 100;
const MAX_COMMIT_SUBJECT_CHARS: usize = 200;
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Comparison {
    Uncommitted,
    Branch,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CommitKind {
    Ordinary,
    Merge,
    Root,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BranchCommit {
    pub oid: String,
    pub short_oid: String,
    pub subject: String,
    pub kind: CommitKind,
    pub parent_count: usize,
    pub baseline_oid: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bases {
    pub refs: Vec<String>,
    pub default_ref: Option<String>,
    pub limited: bool,
    pub unavailable_reason: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub id: String,
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub additions: Option<usize>,
    pub deletions: Option<usize>,
    pub notice: Option<String>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    pub snapshot_id: String,
    pub session_id: String,
    pub worktree: String,
    pub git_context_source: Option<crate::session_location::GitLocationSource>,
    pub branch: String,
    pub comparison: Comparison,
    pub base_ref: Option<String>,
    pub base_oid: Option<String>,
    pub baseline_oid: Option<String>,
    pub head_oid: Option<String>,
    pub commit_oid: Option<String>,
    pub commit_kind: Option<CommitKind>,
    pub commit_subject: Option<String>,
    pub commit_parent_count: Option<usize>,
    pub commits: Vec<BranchCommit>,
    pub commits_limited: bool,
    pub captured_at: String,
    pub partial: bool,
    pub notice: Option<String>,
    pub files: Vec<ChangedFile>,
    #[serde(skip)]
    pub patches: HashMap<String, String>,
    #[serde(skip)]
    pub created: Option<Instant>,
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) diagnostics: CaptureDiagnostics,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureStage {
    Open,
    ResolveHead,
    SelectBaseline,
    EnumerateCommits,
    TreeFiles,
    ScratchInit,
    MirrorControls,
    CaptureSets,
    CompareBranch,
    InspectUncommitted,
    RenderChanges,
    VerifyRefs,
}
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BudgetReason {
    TreeWalkCandidateLimit,
    TreeWalkTimeBudget,
    CompareTimeBudget,
    CompareReadError,
    CompareConflict,
    CompareFileLimit,
    CompareInputBytesLimit,
    WalkCandidateLimit,
    WalkTimeBudget,
    WalkNonUtf8Path,
    PatchDisplayBudget,
    PatchEncodingOrLineLength,
    RenderFileLimit,
    RenderTimeBudget,
    FsWalkBudget,
}
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct CaptureDiagnostics {
    pub(crate) stages: Vec<(CaptureStage, Duration)>,
    pub(crate) partial_reasons: Vec<BudgetReason>,
    pub(crate) failure_stage: Option<CaptureStage>,
    pub(crate) failure_reason: Option<BudgetReason>,
    #[cfg(windows)]
    pub(crate) probe_stop: Option<CaptureStop>,
    #[cfg(windows)]
    pub(crate) probe_fs_stop: Option<ProbeFsStop>,
    #[cfg(windows)]
    pub(crate) probe_scratch_removed: Option<bool>,
    #[cfg(windows)]
    pub(crate) probe_root_custody: Option<Duration>,
}
#[cfg(test)]
impl CaptureDiagnostics {
    fn record_stage(&mut self, stage: CaptureStage, elapsed: Duration) {
        self.stages.push((stage, elapsed));
    }
    fn record_partial(&mut self, reason: BudgetReason) {
        if !self.partial_reasons.contains(&reason) {
            self.partial_reasons.push(reason);
        }
    }
    fn record_failure(&mut self, stage: CaptureStage, reason: Option<BudgetReason>) {
        self.failure_stage = Some(stage);
        self.failure_reason = reason;
    }
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
pub fn safe_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().len() > 4096
        || path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || path.components().any(|c| {
            c.as_os_str().to_str().is_none_or(|s| {
                s.eq_ignore_ascii_case(".git") || s.contains('\\') || s.contains(':')
            })
        })
    {
        Err("Unsafe or unsupported Git path.".into())
    } else {
        Ok(())
    }
}
fn open(cwd: &Path) -> Result<Repository, String> {
    let path = crate::session_location::canonical_git_path(cwd).map_err(err)?;
    let repo = Repository::discover(path).map_err(err)?;
    if repo.is_bare() {
        return Err("Bare repository has no worktree.".into());
    }
    Ok(repo)
}
pub fn bases(cwd: &Path) -> Result<Bases, String> {
    let repo = open(cwd)?;
    let start = Instant::now();
    let mut refs = Vec::new();
    let mut limited = false;
    for entry in repo.references().map_err(err)? {
        if refs.len() == 500 || capture_time_exceeded(start) {
            limited = true;
            break;
        }
        let entry = entry.map_err(err)?;
        if !(entry.is_branch() || entry.is_remote()) || entry.symbolic_target().is_some() {
            continue;
        }
        if let Some(name) = entry.name() {
            if name.len() <= 4096 && entry.peel_to_commit().is_ok() {
                refs.push(name.to_owned())
            }
        }
    }
    refs.sort();
    let current = repo.head().ok().and_then(|h| h.name().map(str::to_owned));
    let remote = repo
        .find_reference("refs/remotes/origin/HEAD")
        .ok()
        .and_then(|r| r.symbolic_target().map(str::to_owned));
    let default_ref = remote
        .into_iter()
        .chain(["refs/heads/main".into(), "refs/heads/master".into()])
        .find(|r| Some(r) != current.as_ref() && refs.contains(r));
    let unavailable_reason = if repo.head().is_err() {
        Some("No branch history before the first commit, or HEAD is unavailable.".into())
    } else if refs.is_empty() {
        Some("No base branches available locally; fetch history in your coding tool.".into())
    } else {
        None
    };
    Ok(Bases {
        refs,
        default_ref,
        limited,
        unavailable_reason,
    })
}
type TreeFiles = BTreeMap<String, (Oid, i32)>;
fn tree_files(
    repo: &Repository,
    tree: Option<&git2::Tree<'_>>,
    start: Instant,
    #[cfg(test)] diagnostics: &mut CaptureDiagnostics,
) -> Result<TreeFiles, String> {
    let mut out = BTreeMap::new();
    if let Some(tree) = tree {
        let mut failure = None;
        #[cfg(test)]
        let mut budget_reason = None;
        #[cfg(windows)]
        let mut selected_time = false;
        let walk_result = tree.walk(git2::TreeWalkMode::PreOrder, |prefix, e| {
            let over_count = out.len() >= CANDIDATES;
            let over_time = capture_time_exceeded(start);
            if over_count || over_time {
                failure = Some("Repository exceeds inspection traversal budget.");
                #[cfg(windows)]
                {
                    selected_time = !over_count && over_time;
                }
                #[cfg(test)]
                {
                    budget_reason = Some(if over_count {
                        BudgetReason::TreeWalkCandidateLimit
                    } else {
                        BudgetReason::TreeWalkTimeBudget
                    });
                }
                return git2::TreeWalkResult::Abort;
            }
            let Some(name) = e.name() else {
                failure = Some("Non-UTF-8 path; comparison unavailable.");
                return git2::TreeWalkResult::Abort;
            };
            if e.kind() != Some(git2::ObjectType::Tree) {
                let p = format!("{prefix}{name}");
                if safe_path(Path::new(&p)).is_err() {
                    failure = Some("Unsafe Git path; comparison unavailable.");
                    return git2::TreeWalkResult::Abort;
                }
                out.insert(p, (e.id(), e.filemode()));
            }
            git2::TreeWalkResult::Ok
        });
        if let Err(e) = walk_result {
            #[cfg(windows)]
            if selected_time {
                capture_control::selected_time(true);
            }
            #[cfg(test)]
            diagnostics.record_failure(CaptureStage::TreeFiles, budget_reason);
            return Err(failure.unwrap_or(e.message()).to_owned());
        }
    }
    let _ = repo;
    Ok(out)
}
fn blob(repo: &Repository, id: Oid, mode: i32) -> Result<Vec<u8>, String> {
    if mode == 0o160000 {
        return Ok(format!("Subproject commit {id}\n").into_bytes());
    }
    if repo.odb().map_err(err)?.read_header(id).map_err(err)?.0 > INPUT_LIMIT {
        return Err("File exceeds 1 MiB; patch unavailable.".into());
    }
    let b = repo.find_blob(id).map_err(err)?;
    if b.size() > INPUT_LIMIT {
        return Err("File exceeds 1 MiB; patch unavailable.".into());
    }
    Ok(b.content().to_vec())
}
fn put(
    repo: &Repository,
    index: &mut git2::Index,
    path: &str,
    data: &[u8],
    mode: i32,
) -> Result<(), String> {
    let id = repo.blob(data).map_err(err)?;
    index
        .add(&git2::IndexEntry {
            ctime: git2::IndexTime::new(0, 0),
            mtime: git2::IndexTime::new(0, 0),
            dev: 0,
            ino: 0,
            mode: mode as u32,
            uid: 0,
            gid: 0,
            file_size: data.len() as u32,
            id,
            flags: 0,
            flags_extended: 0,
            path: path.as_bytes().to_vec(),
        })
        .map_err(err)
}
fn resolve_head(repo: &Repository) -> Result<(Option<Oid>, Option<Tree<'_>>), String> {
    let head = match repo.head() {
        Ok(h) => Some(h.peel_to_commit().map_err(err)?),
        Err(e) if e.code() == git2::ErrorCode::UnbornBranch => None,
        Err(e) => return Err(err(e)),
    };
    let head_tree = head.as_ref().map(|h| h.tree()).transpose().map_err(err)?;
    Ok((head.map(|h| h.id()), head_tree))
}

/// Comparison start references: the baseline tree and resolved base/baseline ids.
type Baseline<'a> = (Option<Tree<'a>>, Option<Oid>, Option<Oid>);
/// Resolve the comparison baseline tree, merge base and baseline identifier.
fn select_baseline<'a>(
    repo: &'a Repository,
    cwd: &Path,
    comparison: Comparison,
    base_ref: Option<&str>,
    head_id: Option<Oid>,
    head_tree: Option<&Tree<'a>>,
) -> Result<Baseline<'a>, String> {
    if comparison != Comparison::Branch {
        return Ok((head_tree.cloned(), None, head_id));
    }
    let h = head_id.ok_or("No branch history before the first commit.")?;
    let name = base_ref.ok_or("Choose a base branch.")?;
    if !bases(cwd)?.refs.iter().any(|r| r == name) {
        return Err("Base branch is unavailable; choose an existing local ref.".into());
    }
    let base = repo
        .find_reference(name)
        .and_then(|r| r.peel_to_commit())
        .map_err(err)?
        .id();
    let common = repo.merge_bases(h, base).map_err(|_| {
        "No available common ancestor; fetch history in your coding tool.".to_owned()
    })?;
    if common.len() != 1 {
        return Err("Multiple merge bases; comparison unavailable.".into());
    }
    let baseline = repo
        .find_commit(common[0])
        .and_then(|c| c.tree())
        .map_err(err)?;
    Ok((Some(baseline), Some(base), Some(common[0])))
}

/// Directory holding the global attributes or excludes file; None when unset.
fn global_control_path(config: &git2::Config, key: &str) -> Option<std::path::PathBuf> {
    config.get_path(key).ok().or_else(|| {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .map(|d| {
                d.join("git").join(if key == "core.attributesfile" {
                    "attributes"
                } else {
                    "ignore"
                })
            })
    })
}

/// Copy the selected repository's attributes and excludes into the scratch
/// worktree. libgit2 resolves only sanitized control inputs in this private
/// worktree. Git administrative/global config remains the selected
/// repository's normal metadata authority, copied with bounded nonblocking
/// leaf reads.
fn mirror_control_inputs(
    repo: &Repository,
    scratch: &Repository,
    worktree: &Path,
    config: &git2::Config,
) -> Result<(), String> {
    // libgit2 resolves only sanitized control inputs in this private worktree.
    // Git administrative/global config remains the selected repository's normal
    // metadata authority, copied with bounded nonblocking leaf reads.
    for (key, name) in [
        ("core.attributesfile", "global-attributes"),
        ("core.excludesfile", "global-excludes"),
    ] {
        #[cfg(windows)]
        capture_control_checkpoint()?;
        let original = global_control_path(config, key);
        let data = if let Some(path) = original {
            crate::git_changes_fs::metadata_file(&if path.is_absolute() {
                path
            } else {
                worktree.join(path)
            })
            .map_err(err)?
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let destination = scratch.path().join(name);
        std::fs::write(&destination, data).map_err(err)?;
        scratch
            .config()
            .map_err(err)?
            .set_str(key, &destination.display().to_string())
            .map_err(err)?;
    }
    for name in ["attributes", "exclude"] {
        #[cfg(windows)]
        capture_control_checkpoint()?;
        if let Some(data) =
            crate::git_changes_fs::metadata_file(&repo.commondir().join("info").join(name))
                .map_err(err)?
        {
            std::fs::write(scratch.path().join("info").join(name), data).map_err(err)?;
        }
    }
    Ok(())
}

/// Immutable comparison inputs: the selected repository, its baseline tree
/// files and the index-derived membership sets used by every comparison path.
struct CaptureSets<'a> {
    repo: &'a Repository,
    scratch: &'a Repository,
    worktree: &'a Path,
    start: Instant,
    comparison: Comparison,
    old: BTreeMap<String, (Oid, i32)>,
    tracked: HashSet<String>,
    gitlinks: HashSet<String>,
    conflicts: HashSet<String>,
    stage0: HashMap<String, (Oid, i32, bool)>,
    trust_filemode: bool,
    literal_symlinks: bool,
}

impl<'a> CaptureSets<'a> {
    fn new(
        repo: &'a Repository,
        scratch: &'a Repository,
        worktree: &'a Path,
        comparison: Comparison,
        start: Instant,
        old: BTreeMap<String, (Oid, i32)>,
    ) -> Result<Self, String> {
        let index = if comparison == Comparison::Uncommitted {
            Some(repo.index().map_err(err)?)
        } else {
            None
        };
        if index.as_ref().is_some_and(|index| index.len() > CANDIDATES) {
            return Err("Git index exceeds inspection budget.".into());
        }
        let tracked: HashSet<String> = index
            .iter()
            .flat_map(|index| index.iter())
            .map(|e| {
                String::from_utf8(e.path)
                    .map_err(|_| "Non-UTF-8 index path; comparison unavailable.".to_owned())
            })
            .collect::<Result<_, _>>()?;
        let gitlinks: HashSet<String> = old
            .iter()
            .filter(|(_, (_, mode))| *mode == 0o160000)
            .map(|(p, _)| p.clone())
            .chain(
                index
                    .iter()
                    .flat_map(|index| index.iter())
                    .filter(|e| e.mode == 0o160000)
                    .filter_map(|e| String::from_utf8(e.path).ok()),
            )
            .collect();
        let conflicts: HashSet<String> = if comparison == Comparison::Uncommitted {
            repo.index()
                .map_err(err)?
                .iter()
                .filter(|e| e.flags & 0x3000 != 0)
                .filter_map(|e| String::from_utf8(e.path).ok())
                .collect()
        } else {
            HashSet::new()
        };
        let trust_filemode = repo
            .config()
            .ok()
            .and_then(|c| c.get_bool("core.filemode").ok())
            .unwrap_or(cfg!(unix));
        let literal_symlinks = repo
            .config()
            .ok()
            .and_then(|c| c.get_bool("core.symlinks").ok())
            == Some(false);
        // With core.symlinks=false the index defines which ordinary files are
        // link-text checkouts. HEAD must not hide a staged conversion or replacement.
        let stage0: HashMap<String, (Oid, i32, bool)> = index
            .iter()
            .flat_map(|index| index.iter())
            .filter(|e| e.flags & 0x3000 == 0)
            .filter_map(|e| {
                String::from_utf8(e.path)
                    .ok()
                    .map(|path| (path, (e.id, e.mode as i32, e.flags_extended & 0x4000 != 0)))
            })
            .collect();
        let mut controls = scratch.index().map_err(err)?;
        let mut control_size = 0usize;
        for (path, (id, mode, _)) in &stage0 {
            if matches!(
                std::path::Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str()),
                Some(".gitattributes" | ".gitignore")
            ) {
                if ![0o100644, 0o100755].contains(mode) {
                    return Err("Unsupported indexed Git control file.".into());
                }
                #[cfg(windows)]
                capture_control_checkpoint()?;
                let data = blob(repo, *id, *mode)?;
                control_size += data.len();
                if control_size > 4 * 1024 * 1024 {
                    return Err("Git control index budget exceeded.".into());
                }
                put(scratch, &mut controls, path, &data, *mode)?;
            }
        }
        controls.write().map_err(err)?;
        Ok(Self {
            repo,
            scratch,
            worktree,
            start,
            comparison,
            old,
            tracked,
            gitlinks,
            conflicts,
            stage0,
            trust_filemode,
            literal_symlinks,
        })
    }

    /// Resolve the effective file mode: uncommitted comparisons honor
    /// filemode trust and literal-symlink configuration from the index.
    pub fn effective_mode(&self, path: &str, mode: i32) -> i32 {
        if [0o100644, 0o100755].contains(&mode) {
            if let Some((_, indexed, _)) = self.stage0.get(path) {
                if (self.literal_symlinks && *indexed == 0o120000)
                    || (!self.trust_filemode && [0o100644, 0o100755].contains(indexed))
                {
                    return *indexed;
                }
            }
        }
        mode
    }
}

/// Mutable comparison accumulators: the staged before/after indices, budget
/// bookkeeping and the per-path notices and visit records.
struct Staging<'a> {
    sets: &'a CaptureSets<'a>,
    before: git2::Index,
    after: git2::Index,
    total: usize,
    partial: bool,
    notices: Vec<(String, String)>,
    visited: HashSet<String>,
    #[cfg(test)]
    partial_reasons: Vec<BudgetReason>,
    #[cfg(test)]
    failure_reason: Option<BudgetReason>,
}

impl Staging<'_> {
    fn new<'a>(sets: &'a CaptureSets<'a>) -> Result<Staging<'a>, String> {
        Ok(Staging {
            sets,
            before: git2::Index::new().map_err(err)?,
            after: git2::Index::new().map_err(err)?,
            total: 0,
            partial: false,
            notices: Vec::new(),
            visited: HashSet::new(),
            #[cfg(test)]
            partial_reasons: Vec::new(),
            #[cfg(test)]
            failure_reason: None,
        })
    }
    #[cfg(test)]
    fn record_partial(&mut self, reason: BudgetReason) {
        if !self.partial_reasons.contains(&reason) {
            self.partial_reasons.push(reason);
        }
    }

    /// Old/new content pair for a path with the uncommitted mode adjustment,
    /// or the read error that makes the path unavailable.
    fn compared_pair(
        &self,
        path: &str,
        new: Result<Option<(Vec<u8>, i32)>, String>,
    ) -> Result<(Option<(Vec<u8>, i32)>, Option<(Vec<u8>, i32)>), String> {
        let sets = self.sets;
        let old_content = sets
            .old
            .get(path)
            .map(|(id, m)| blob(sets.repo, *id, *m).map(|b| (b, *m)))
            .transpose();
        old_content.and_then(|old| {
            new.map(|mut new| {
                if sets.comparison == Comparison::Uncommitted {
                    if let Some((_, mode)) = &mut new {
                        *mode = sets.effective_mode(path, *mode);
                    }
                }
                (old, new)
            })
        })
    }

    /// Record one compared path: budget-checked staging of old/new blob pairs.
    fn compare(
        &mut self,
        path: &str,
        new: Result<Option<(Vec<u8>, i32)>, String>,
    ) -> Result<(), String> {
        let sets = self.sets;
        if capture_time_exceeded(sets.start) {
            #[cfg(windows)]
            capture_control::selected_time(true);
            #[cfg(test)]
            {
                self.failure_reason = Some(BudgetReason::CompareTimeBudget);
            }
            return Err("Capture budget exceeded; comparison unavailable.".into());
        }
        self.visited.insert(path.to_owned());
        let (old, new) = match self.compared_pair(path, new) {
            Ok(p) => p,
            Err(n) => {
                self.partial = true;
                #[cfg(test)]
                self.record_partial(BudgetReason::CompareReadError);
                self.notices.push((path.to_owned(), n));
                return Ok(());
            }
        };
        if sets.conflicts.contains(path) {
            self.partial = true;
            #[cfg(test)]
            self.record_partial(BudgetReason::CompareConflict);
            self.notices
                .push((path.into(), "Conflict; patch unavailable.".into()));
            return Ok(());
        }
        if old == new {
            return Ok(());
        }
        let over_files = self.before.len() + self.after.len() >= 1000;
        let over_bytes = self.total
            + old.as_ref().map_or(0, |x| x.0.len())
            + new.as_ref().map_or(0, |x| x.0.len())
            > TOTAL_LIMIT;
        if over_files || over_bytes {
            self.partial = true;
            #[cfg(test)]
            self.record_partial(if over_files {
                BudgetReason::CompareFileLimit
            } else {
                BudgetReason::CompareInputBytesLimit
            });
            return Ok(());
        }
        for (content, index) in [(old, &mut self.before), (new, &mut self.after)] {
            if let Some((data, mut mode)) = content {
                self.total += data.len();
                if mode == 0o160000 {
                    mode = 0o100644
                }
                put(sets.scratch, index, path, &data, mode)?;
            }
        }
        Ok(())
    }
}

/// Compare two resolved trees: every differing path enters the staging indices.
fn compare_branch(
    sets: &CaptureSets<'_>,
    staging: &mut Staging<'_>,
    target: &BTreeMap<String, (Oid, i32)>,
) -> Result<(), String> {
    let paths: HashSet<_> = sets.old.keys().chain(target.keys()).cloned().collect();
    for p in paths {
        if capture_time_exceeded(sets.start) {
            #[cfg(windows)]
            capture_control::selected_time(true);
            #[cfg(test)]
            {
                staging.failure_reason = Some(BudgetReason::CompareTimeBudget);
            }
            return Err("Capture budget exceeded; comparison unavailable.".into());
        }
        if sets.old.get(&p) == target.get(&p) {
            continue;
        }
        let new = target
            .get(&p)
            .map(|(id, m)| blob(sets.repo, *id, *m).map(|b| (b, *m)))
            .transpose();
        staging.compare(&p, new)?;
    }
    Ok(())
}

/// Per-walk budget cells: candidate counting, exceeded marking and the first
/// callback failure, shared across the walk callbacks.
struct WalkCells {
    count: std::cell::Cell<usize>,
    exceeded: std::cell::Cell<bool>,
    #[cfg(test)]
    exceeded_reason: std::cell::Cell<Option<BudgetReason>>,
    failure: std::cell::RefCell<Option<String>>,
}

impl WalkCells {
    fn new() -> Self {
        Self {
            count: std::cell::Cell::new(0usize),
            exceeded: std::cell::Cell::new(false),
            #[cfg(test)]
            exceeded_reason: std::cell::Cell::new(None),
            failure: std::cell::RefCell::new(None),
        }
    }

    /// Advance the candidate budget and mark it exceeded past its limits.
    fn over(&self, start: Instant) -> bool {
        self.count.set(self.count.get() + 1);
        let over_count = self.count.get() > CANDIDATES;
        let over_time = capture_time_exceeded(start);
        if !over_count && !over_time {
            return false;
        }
        #[cfg(windows)]
        if !self.exceeded.get() && !over_count && over_time {
            capture_control::selected_time(false);
        }
        self.exceeded.set(true);
        #[cfg(test)]
        if self.exceeded_reason.get().is_none() {
            self.exceeded_reason.set(Some(if over_count {
                BudgetReason::WalkCandidateLimit
            } else {
                BudgetReason::WalkTimeBudget
            }));
        }
        true
    }
}

/// Match filesystem walk entries to Git's slash-separated index paths.
fn git_relative_path(path: &Path) -> Option<String> {
    path.iter()
        .map(|part| part.to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

/// File-callback logic: budgeted comparisons of one worktree leaf.
fn visit_worktree_entry(
    sets: &CaptureSets<'_>,
    staging: &mut Staging<'_>,
    cells: &WalkCells,
    seen_modules: &mut HashSet<String>,
    entry: crate::git_changes_fs::Entry,
) -> bool {
    #[cfg(all(test, windows))]
    capture_control::visit_checkpoint();
    if cells.over(sets.start) {
        return false;
    }
    let Some(p) = git_relative_path(&entry.path) else {
        cells.exceeded.set(true);
        #[cfg(test)]
        if cells.exceeded_reason.get().is_none() {
            cells
                .exceeded_reason
                .set(Some(BudgetReason::WalkNonUtf8Path));
        }
        return true;
    };
    if sets.gitlinks.contains(&p) {
        seen_modules.insert(p.clone());
    }
    if !sets.old.contains_key(&p)
        && !sets.tracked.contains(&p)
        && sets
            .scratch
            .status_should_ignore(&entry.path)
            .unwrap_or(true)
    {
        return true;
    }
    if matches!(entry.content, Ok(None)) {
        staging.visited.insert(p);
        return true;
    }
    if let Err(e) = staging.compare(&p, entry.content.map(|b| b.map(|b| (b, entry.mode)))) {
        *cells.failure.borrow_mut() = Some(e);
        return false;
    }
    true
}

/// Directory-callback logic: budgeted descent decision with control mirroring.
fn descend_worktree(
    sets: &CaptureSets<'_>,
    cells: &WalkCells,
    temp: &tempfile::TempDir,
    path: &Path,
    is_dir: bool,
) -> bool {
    if cells.over(sets.start) {
        return false;
    }
    let Some(p) = git_relative_path(path) else {
        cells.exceeded.set(true);
        #[cfg(test)]
        if cells.exceeded_reason.get().is_none() {
            cells
                .exceeded_reason
                .set(Some(BudgetReason::WalkNonUtf8Path));
        }
        return false;
    };
    if is_dir && sets.gitlinks.contains(&p) {
        return false;
    }
    if is_dir {
        if let Err(e) = std::fs::create_dir_all(temp.path().join(path)) {
            *cells.failure.borrow_mut() = Some(e.to_string());
            return false;
        }
    }
    let prefix = format!("{p}/");
    sets.old.contains_key(&p)
        || sets.tracked.contains(&p)
        || sets.tracked.iter().any(|k| k.starts_with(&prefix))
        || sets.old.keys().any(|k| k.starts_with(&prefix))
        || !sets.scratch.status_should_ignore(path).unwrap_or(true)
}

/// Read-mode-callback logic: captured expected blob and line-end policy.
fn expect_worktree_mode(
    sets: &CaptureSets<'_>,
    path: &Path,
    mode: i32,
) -> Result<(Option<Oid>, crate::git_changes_eol::Eol), String> {
    let git_path = git_relative_path(path).ok_or("Unsupported path.")?;
    let path = git_path.as_str();
    let mode = sets.effective_mode(path, mode);
    let expected = sets
        .old
        .get(path)
        .filter(|(_, m)| !sets.conflicts.contains(path) && *m == mode)
        .map(|(id, _)| *id);
    let eol = crate::git_changes_eol::policy(
        sets.scratch,
        sets.repo,
        path,
        sets.stage0.get(path).map(|e| e.0),
        sets.old.get(path).map(|e| e.0),
    )?;
    Ok((expected, eol))
}

/// Control-callback logic: mirror directory attributes and ignore files.
fn prepare_worktree_controls(
    temp: &tempfile::TempDir,
    prefix: &Path,
    attrs: Option<Vec<u8>>,
    ignore: Option<Vec<u8>>,
) -> Result<(), String> {
    for (name, data) in [(".gitattributes", attrs), (".gitignore", ignore)] {
        if let Some(data) = data {
            let directory = temp.path().join(prefix);
            std::fs::create_dir_all(&directory).map_err(err)?;
            std::fs::write(directory.join(name), data).map_err(err)?;
        }
    }
    Ok(())
}

/// Compare gitlink worktree states, including absent or escaped modules.
fn compare_submodule_states(
    sets: &CaptureSets<'_>,
    staging: &mut Staging<'_>,
    seen_modules: &HashSet<String>,
) -> Result<(), String> {
    for path in &sets.gitlinks {
        #[cfg(windows)]
        capture_control_checkpoint()?;
        if seen_modules.contains(path) {
            continue;
        }
        let directory = sets.worktree.join(path);
        if !directory.exists() && sets.stage0.get(path).is_some_and(|e| e.2) {
            continue;
        }
        let new = if !directory.exists() {
            Ok(None)
        } else if directory
            .canonicalize()
            .is_ok_and(|p| p.starts_with(sets.worktree))
        {
            sets.repo
                .find_submodule(path)
                .and_then(|module| module.open())
                .and_then(|sub| sub.head().and_then(|h| h.peel_to_commit()).map(|c| c.id()))
                .map(|id| Some((format!("Subproject commit {id}\n").into_bytes(), 0o160000)))
                .map_err(|_| "Submodule commit unavailable; inspect its registered session.".into())
        } else {
            Err("Submodule directory outside this worktree; unavailable.".into())
        };
        staging.compare(path, new)?;
    }
    Ok(())
}

/// Compare baseline and tracked paths the walk could not show, including late
/// skip-worktree index entries.
fn compare_remaining_staged(
    sets: &CaptureSets<'_>,
    staging: &mut Staging<'_>,
) -> Result<(), String> {
    let remaining: Vec<String> = sets
        .old
        .keys()
        .chain(sets.tracked.iter())
        .filter(|p| !staging.visited.contains(*p))
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for path in remaining {
        #[cfg(windows)]
        capture_control_checkpoint()?;
        if let Some((id, mode, true)) = sets.stage0.get(&path) {
            if sets.old.get(&path) == Some(&(*id, *mode)) {
                continue;
            }
            staging.compare(
                &path,
                blob(sets.repo, *id, *mode).map(|data| Some((data, *mode))),
            )?;
        } else {
            staging.compare(&path, Ok(None))?;
        }
    }
    Ok(())
}

/// Inspect the live worktree against the baseline and staged index state,
/// including submodule pointers and late staged additions, honoring the
/// walk/existence budgets by marking the capture partial.
fn inspect_uncommitted(
    sets: &CaptureSets<'_>,
    staging: &mut Staging<'_>,
    temp: &tempfile::TempDir,
) -> Result<(), String> {
    let mut seen_modules: HashSet<String> = HashSet::new();
    let cells = WalkCells::new();
    if let Err(e) = crate::git_changes_fs::walk(
        sets.worktree,
        |entry| visit_worktree_entry(sets, staging, &cells, &mut seen_modules, entry),
        |path, is_dir| descend_worktree(sets, &cells, temp, path, is_dir),
        |path, mode| expect_worktree_mode(sets, path, mode),
        |prefix, attrs, ignore| prepare_worktree_controls(temp, prefix, attrs, ignore),
    ) {
        #[cfg(any(test, windows))]
        let traversal = e
            .get_ref()
            .and_then(|error| error.downcast_ref::<crate::git_changes_fs::TraversalBudgetStop>());
        #[cfg(windows)]
        if traversal == Some(&crate::git_changes_fs::TraversalBudgetStop::Time) {
            capture_control::selected_time(true);
        }
        #[cfg(test)]
        if traversal.is_some() {
            staging.failure_reason = Some(BudgetReason::FsWalkBudget);
        }
        return Err(err(e));
    }
    if let Some(e) = cells.failure.into_inner() {
        return Err(e);
    }
    compare_submodule_states(sets, staging, &seen_modules)?;
    if cells.exceeded.get() {
        staging.partial = true;
        #[cfg(test)]
        if let Some(reason) = cells.exceeded_reason.get() {
            staging.record_partial(reason);
        }
        return Ok(());
    }
    compare_remaining_staged(sets, staging)?;
    Ok(())
}

/// Pair of split-side delta indices for one type-change conversion path.
fn typechange_indices(split: &git2::Diff<'_>, path: &str) -> Result<Vec<usize>, String> {
    let indices: Vec<_> = split
        .deltas()
        .enumerate()
        .filter(|(_, d)| d.new_file().path().or(d.old_file().path()) == Some(Path::new(path)))
        .map(|(index, _)| index)
        .collect();
    if indices.len() != 2 {
        return Err("Type change patch unavailable.".into());
    }
    Ok(indices)
}

/// Net line change totals of a type conversion, as Git reports them.
fn typechange_net_lines(
    scratch: &Repository,
    delta: &git2::DiffDelta,
    path: &str,
) -> Result<(usize, usize), String> {
    let old_blob = scratch.find_blob(delta.old_file().id()).map_err(err)?;
    let new_blob = scratch.find_blob(delta.new_file().id()).map_err(err)?;
    let mut opts = git2::DiffOptions::new();
    // Classification already used the captured attributes above.
    opts.force_text(true);
    let net = git2::Patch::from_blobs(
        &old_blob,
        Some(Path::new(path)),
        &new_blob,
        Some(Path::new(path)),
        Some(&mut opts),
    )
    .map_err(err)?;
    let (_, a, d) = net.line_stats().map_err(err)?;
    Ok((a, d))
}

/// One rendered patch side with its line totals, or the display notice that
/// blocks it (budget or encoding failure, not a fetch failure).
type SidePatch = Result<(usize, usize, String), String>;

/// Budget and encoding check for one rendered patch side.
fn side_patch_bytes(
    patch: &mut git2::Patch<'_>,
    text_size: usize,
    output_size: usize,
) -> Result<SidePatch, String> {
    let bytes = patch.to_buf().map_err(err)?;
    if text_size + bytes.len() > PATCH_LIMIT || output_size + text_size + bytes.len() > TOTAL_LIMIT
    {
        return Ok(Err("Patch exceeds display budget.".into()));
    }
    if std::str::from_utf8(&bytes).is_err() || bytes.split(|b| *b == b'\n').any(|l| l.len() > 65536)
    {
        return Ok(Err("Unsupported text encoding or line too long.".into()));
    }
    let (_, a, d) = patch.line_stats().map_err(err)?;
    Ok(Ok((
        a,
        d,
        std::str::from_utf8(&bytes).map_err(err)?.to_owned(),
    )))
}

/// Text and recorded line totals for one delta's non-binary patch sides,
/// or the display notice that empties them.
fn delta_patch_content(
    staging: &mut Staging<'_>,
    file_patches: Vec<Option<git2::Patch<'_>>>,
    delta: &git2::DiffDelta,
    path: &str,
    output: &mut usize,
) -> Result<(Option<(usize, usize)>, Option<String>, String), String> {
    let mut added = 0usize;
    let mut deleted = 0usize;
    let mut text = String::new();
    let mut notice = None;
    if file_patches.iter().any(Option::is_none) {
        notice = Some("Binary file; no text patch.".into());
    } else {
        for mut patch in file_patches.into_iter().flatten() {
            let text_size = text.len();
            match side_patch_bytes(&mut patch, text_size, *output)? {
                Ok((a, d, chunk)) => {
                    added += a;
                    deleted += d;
                    text.push_str(&chunk);
                }
                Err(n) => {
                    #[cfg(test)]
                    staging.record_partial(if n.contains("display budget") {
                        BudgetReason::PatchDisplayBudget
                    } else {
                        BudgetReason::PatchEncodingOrLineLength
                    });
                    notice = Some(n);
                    staging.partial = true;
                    break;
                }
            }
        }
        if notice.is_none() {
            if delta.status() == git2::Delta::Typechange {
                // Git displays replacement hunks for a type conversion, but
                // its line totals describe the net blob-content change.
                let (a, d) = typechange_net_lines(staging.sets.scratch, delta, path)?;
                added = a;
                deleted = d;
            }
            *output += text.len();
        } else {
            // Never retain or expose one half of a conversion as a complete patch.
            text = String::new();
        }
    }
    Ok((notice.is_none().then_some((added, deleted)), notice, text))
}

/// One diff delta's summary, patch text and budget outcome.
#[allow(clippy::too_many_arguments)]
fn render_delta(
    staging: &mut Staging<'_>,
    diff: &git2::Diff<'_>,
    typechange_diff: Option<&git2::Diff<'_>>,
    delta_index: usize,
    delta: &git2::DiffDelta,
    files: &mut Vec<ChangedFile>,
    patches: &mut HashMap<String, String>,
    output: &mut usize,
) -> Result<(), String> {
    let path = delta
        .new_file()
        .path()
        .or(delta.old_file().path())
        .and_then(Path::to_str)
        .ok_or("Unsupported path.")?
        .to_owned();
    let old_path = delta
        .old_file()
        .path()
        .and_then(Path::to_str)
        .filter(|p| *p != path)
        .map(str::to_owned);
    let (patch_diff, indices) = if delta.status() == git2::Delta::Typechange {
        let split = typechange_diff.ok_or("Type change patch unavailable.")?;
        (split, typechange_indices(split, &path)?)
    } else {
        (diff, vec![delta_index])
    };
    let file_patches = indices
        .into_iter()
        .map(|index| git2::Patch::from_diff(patch_diff, index).map_err(err))
        .collect::<Result<Vec<_>, _>>()?;
    if file_patches
        .iter()
        .flatten()
        .any(|patch| patch.delta().old_file().is_binary() || patch.delta().new_file().is_binary())
    {
        let id = uuid::Uuid::new_v4().to_string();
        files.push(ChangedFile {
            id,
            path,
            old_path,
            status: "Binary".into(),
            additions: None,
            deletions: None,
            notice: Some("Binary file; no text patch.".into()),
        });
        return Ok(());
    }
    let (totals, notice, text) = delta_patch_content(staging, file_patches, delta, &path, output)?;
    let (additions, deletions) = match totals {
        Some((a, d)) => (Some(a), Some(d)),
        None => (None, None),
    };
    let id = uuid::Uuid::new_v4().to_string();
    patches.insert(id.clone(), text);
    let status = match delta.status() {
        git2::Delta::Added => "New",
        git2::Delta::Deleted => "Deleted",
        git2::Delta::Renamed => "Renamed",
        git2::Delta::Typechange => "Type changed",
        _ => "Modified",
    }
    .into();
    files.push(ChangedFile {
        id,
        path,
        old_path,
        status,
        additions,
        deletions,
        notice,
    });
    Ok(())
}

/// Write the captured trees and render patch text and per-file summaries,
/// honoring the file-count, patch-size and aggregate output budgets.
fn render_changes(
    staging: &mut Staging<'_>,
) -> Result<(Vec<ChangedFile>, HashMap<String, String>), String> {
    let start = staging.sets.start;
    let scratch = staging.sets.scratch;
    let before = staging.before.write_tree_to(scratch).map_err(err)?;
    let after = staging.after.write_tree_to(scratch).map_err(err)?;
    let mut opts = git2::DiffOptions::new();
    opts.context_lines(3)
        .skip_binary_check(false)
        .include_typechange(true);
    let mut diff = scratch
        .diff_tree_to_tree(
            Some(&scratch.find_tree(before).map_err(err)?),
            Some(&scratch.find_tree(after).map_err(err)?),
            Some(&mut opts),
        )
        .map_err(err)?;
    let mut find = git2::DiffFindOptions::new();
    find.renames(true).rename_limit(500);
    diff.find_similar(Some(&mut find)).map_err(err)?;
    // libgit2 omits content from combined Typechange deltas. Keep those deltas
    // for file identity/rename detection, but render their deletion and addition
    // from the same captured trees, without another source-file read.
    let typechange_diff = if diff.deltas().any(|d| d.status() == git2::Delta::Typechange) {
        let mut opts = git2::DiffOptions::new();
        opts.context_lines(3).include_typechange(false);
        Some(
            scratch
                .diff_tree_to_tree(
                    Some(&scratch.find_tree(before).map_err(err)?),
                    Some(&scratch.find_tree(after).map_err(err)?),
                    Some(&mut opts),
                )
                .map_err(err)?,
        )
    } else {
        None
    };
    let mut files = Vec::new();
    let mut patches = HashMap::new();
    let mut output = 0;
    for (i, delta) in diff.deltas().enumerate() {
        let over_files = files.len() >= 500;
        let over_time = capture_time_exceeded(start);
        if over_files || over_time {
            #[cfg(windows)]
            if !over_files && over_time {
                capture_control::selected_time(false);
            }
            staging.partial = true;
            #[cfg(test)]
            staging.record_partial(if over_files {
                BudgetReason::RenderFileLimit
            } else {
                BudgetReason::RenderTimeBudget
            });
            break;
        }
        render_delta(
            staging,
            &diff,
            typechange_diff.as_ref(),
            i,
            &delta,
            &mut files,
            &mut patches,
            &mut output,
        )?;
    }
    for (path, n) in std::mem::take(&mut staging.notices)
        .into_iter()
        .take(500usize.saturating_sub(files.len()))
    {
        files.push(ChangedFile {
            id: uuid::Uuid::new_v4().to_string(),
            path,
            old_path: None,
            status: "Unavailable".into(),
            additions: None,
            deletions: None,
            notice: Some(n),
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((files, patches))
}

/// Exact HEAD authority, not a display branch name or only a matching OID.
/// Used only for the separately requested operation; the ordinary comparison
/// retains its existing ref behavior.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExactHead {
    pub(crate) symbolic: Option<String>,
    pub(crate) oid: Option<Oid>,
}

#[cfg(windows)]
fn read_exact_head(repo: &Repository) -> Result<ExactHead, String> {
    let head = repo.find_reference("HEAD").map_err(err)?;
    let symbolic = match head.kind() {
        Some(git2::ReferenceType::Symbolic) => Some(
            head.symbolic_target()
                .ok_or("Unsupported HEAD ref; comparison unavailable.")?
                .to_owned(),
        ),
        Some(git2::ReferenceType::Direct) => None,
        None => return Err("HEAD identity unavailable.".into()),
    };
    // Resolve the captured reference, not a second independent HEAD lookup.
    let oid = match head.resolve() {
        Ok(resolved) => Some(resolved.peel_to_commit().map_err(err)?.id()),
        Err(error)
            if symbolic.is_some()
                && matches!(
                    error.code(),
                    git2::ErrorCode::NotFound | git2::ErrorCode::UnbornBranch
                )
                && repo.head().is_err_and(|head_error| {
                    head_error.code() == git2::ErrorCode::UnbornBranch
                }) =>
        {
            None
        }
        Err(error) => return Err(err(error)),
    };
    if symbolic.is_none() && head.target() != oid {
        return Err("Git baseline changed during capture; refresh.".into());
    }
    Ok(ExactHead { symbolic, oid })
}

#[cfg(windows)]
fn exact_head(repo: &Repository) -> Result<ExactHead, String> {
    let witnessed = read_exact_head(repo)?;
    if read_exact_head(repo)? != witnessed {
        return Err("Git baseline changed during capture; refresh.".into());
    }
    Ok(witnessed)
}
/// Revalidate the registered canonical worktree and exact current HEAD
/// without retrieving comparison content.
#[cfg(windows)]
pub(crate) fn current_exact_head(root: &Path) -> Result<ExactHead, String> {
    let repo = open(root)?;
    let resolved = repo
        .workdir()
        .ok_or("No worktree.")?
        .canonicalize()
        .map_err(err)?;
    if resolved != root {
        return Err("Inspection source changed; refresh.".into());
    }
    exact_head(&repo)
}
/// Detect any reference churn under the capture and fail fast.
fn verify_refs_unchanged(
    repo: &Repository,
    head_id: Option<Oid>,
    base_ref: Option<&str>,
    base_oid: Option<Oid>,
) -> Result<(), String> {
    if repo
        .head()
        .ok()
        .and_then(|h| h.peel_to_commit().ok())
        .map(|h| h.id())
        != head_id
        || base_ref.is_some_and(|r| {
            repo.find_reference(r)
                .and_then(|r| r.peel_to_commit())
                .ok()
                .map(|c| c.id())
                != base_oid
        })
    {
        return Err("Git baseline changed during capture; refresh.".into());
    }
    Ok(())
}

/// Branch name for the capture header; detached and unborn heads are labeled.
fn branch_label(repo: &Repository, head_id: Option<Oid>) -> String {
    repo.head()
        .ok()
        .and_then(|h| {
            if h.is_branch() {
                h.shorthand().map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            head_id
                .map(|h| format!("Detached HEAD {}", &h.to_string()[..8]))
                .unwrap_or("Unborn branch".into())
        })
}

fn is_valid_commit_oid(oid: &str) -> bool {
    oid.len() == 40
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sanitize_commit_subject(raw: Option<&str>) -> String {
    let mut cleaned = String::new();
    let mut last_space = true;
    for ch in raw.unwrap_or("").chars() {
        if cleaned.chars().count() >= MAX_COMMIT_SUBJECT_CHARS {
            break;
        }
        if ch.is_whitespace() {
            if !last_space {
                cleaned.push(' ');
                last_space = true;
            }
        } else if !ch.is_control() {
            cleaned.push(ch);
            last_space = false;
        }
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "(no subject)".into()
    } else {
        trimmed.to_owned()
    }
}

/// Enumerates local commits in `merge_base..head_id` in topological
/// reverse-chronological order, bounded to `MAX_BRANCH_COMMITS` and the shared
/// 5-second cooperative inspection budget.
fn enumerate_branch_commits(
    repo: &Repository,
    head_id: Oid,
    merge_base: Oid,
    start: Instant,
) -> Result<(Vec<BranchCommit>, bool), String> {
    if head_id == merge_base {
        return Ok((Vec::new(), false));
    }
    let mut walk = repo.revwalk().map_err(err)?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)
        .map_err(err)?;
    walk.push(head_id).map_err(err)?;
    walk.hide(merge_base).map_err(err)?;

    let mut commits = Vec::new();
    let mut limited = false;
    for item in walk {
        if capture_time_exceeded(start) {
            limited = true;
            break;
        }
        let oid = item.map_err(err)?;
        if commits.len() == MAX_BRANCH_COMMITS {
            limited = true;
            break;
        }
        let commit = repo.find_commit(oid).map_err(err)?;
        let parent_count = commit.parent_count();
        let kind = match parent_count {
            0 => CommitKind::Root,
            1 => CommitKind::Ordinary,
            _ => CommitKind::Merge,
        };
        let baseline_oid = if parent_count > 0 {
            Some(commit.parent_id(0).map_err(err)?.to_string())
        } else {
            None
        };
        let oid_str = oid.to_string();
        let short_oid = oid_str.chars().take(8).collect();
        commits.push(BranchCommit {
            oid: oid_str,
            short_oid,
            subject: sanitize_commit_subject(commit.summary()),
            kind,
            parent_count,
            baseline_oid,
        });
    }
    Ok((commits, limited))
}

#[cfg(test)]
pub fn capture(
    cwd: &Path,
    comparison: Comparison,
    base_ref: Option<&str>,
) -> Result<Capture, String> {
    capture_commit(cwd, comparison, base_ref, None)
}

#[cfg(test)]
fn capture_commit_with_start(
    cwd: &Path,
    comparison: Comparison,
    base_ref: Option<&str>,
    commit_oid: Option<&str>,
    start: Instant,
) -> (Result<Capture, String>, CaptureDiagnostics) {
    let mut diagnostics = CaptureDiagnostics::default();
    let result = capture_commit_inner(
        cwd,
        comparison,
        base_ref,
        commit_oid,
        start,
        &mut diagnostics,
    );
    (result, diagnostics)
}

#[cfg(all(test, windows))]
fn capture_probe(
    cwd: &Path,
    admission: Instant,
    longer: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    first_visit: Option<Box<dyn FnOnce()>>,
) -> (Result<Capture, String>, CaptureDiagnostics) {
    capture_control::run(longer, admission, cancel, None, first_visit, || {
        let (mut result, mut diagnostics) = match capture_control_checkpoint() {
            Ok(()) => {
                capture_commit_with_start(cwd, Comparison::Uncommitted, None, None, admission)
            }
            Err(error) => (Err(error), CaptureDiagnostics::default()),
        };
        // The inner capture has returned, including scratch/handle cleanup.
        // Verify private scratch removal before the final admission check.
        (
            diagnostics.probe_fs_stop,
            diagnostics.probe_scratch_removed,
            diagnostics.probe_root_custody,
        ) = capture_control::finish_evidence();
        // Cancellation must never publish a result. A complete result that
        // missed the admission deadline is not a qualifying complete result.
        if longer {
            match capture_control::current_stop() {
                Some(CaptureStop::Cancelled) => result = Err("Inspection cancelled.".into()),
                Some(CaptureStop::Time)
                    if result.as_ref().is_ok_and(|capture| !capture.partial) =>
                {
                    result =
                        Err("Inspection time budget exhausted; comparison unavailable.".into());
                }
                _ => {}
            }
        }
        diagnostics.probe_stop = capture_control::observed();
        if let Ok(capture) = &mut result {
            capture.diagnostics = diagnostics.clone();
        }
        (result, diagnostics)
    })
}

#[cfg(all(test, windows))]
fn capture_extended_probe(
    cwd: &Path,
    admission: Instant,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> (Result<Capture, String>, CaptureDiagnostics) {
    capture_probe(cwd, admission, true, cancel.clone(), None)
}

/// Dormant operation-owner entry. The caller resolves the registered canonical
/// root; an extended capture must match its previously established exact HEAD.
/// An ordinary call chooses its existing capture start time. Extended admission
/// is supplied by the owner before dispatch and never reset.
#[cfg(windows)]
pub(crate) enum CaptureMode {
    Ordinary,
    Extended {
        expected: ExactHead,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
}

#[cfg(windows)]
pub(crate) struct ControlledCapture {
    pub(crate) result: Result<Capture, String>,
    pub(crate) head: Option<ExactHead>,
    pub(crate) time_stop: bool,
    pub(crate) stop: Option<CaptureStop>,
    #[cfg(test)]
    pub(crate) diagnostics: CaptureDiagnostics,
}

#[cfg(windows)]
pub(crate) fn capture_controlled(
    root: &Path,
    admission: Instant,
    mode: CaptureMode,
) -> ControlledCapture {
    capture_controlled_inner(
        root,
        admission,
        mode,
        #[cfg(test)]
        None,
    )
}

#[cfg(all(test, windows))]
pub(crate) fn capture_controlled_with_visit(
    root: &Path,
    admission: Instant,
    mode: CaptureMode,
    visit: Option<Box<dyn FnOnce() + Send>>,
) -> ControlledCapture {
    capture_controlled_inner(
        root,
        admission,
        mode,
        visit.map(|visit| visit as Box<dyn FnOnce()>),
    )
}

#[cfg(windows)]
fn capture_controlled_inner(
    root: &Path,
    admission: Instant,
    mode: CaptureMode,
    #[cfg(test)] first_visit: Option<Box<dyn FnOnce()>>,
) -> ControlledCapture {
    use std::sync::{atomic::AtomicBool, Arc};
    let (longer, expected, cancel) = match mode {
        CaptureMode::Ordinary => (false, None, Arc::new(AtomicBool::new(false))),
        CaptureMode::Extended { expected, cancel } => (true, Some(expected), cancel),
    };
    capture_control::run(
        longer,
        admission,
        cancel,
        expected,
        #[cfg(test)]
        first_visit,
        || {
            #[cfg(test)]
            let mut diagnostics = CaptureDiagnostics::default();
            let mut result = capture_control_checkpoint().and_then(|_| {
                capture_commit_inner(
                    root,
                    Comparison::Uncommitted,
                    None,
                    None,
                    admission,
                    #[cfg(test)]
                    &mut diagnostics,
                )
            });
            // Inner capture returned: scratch and native handles have dropped.
            #[cfg(test)]
            {
                (
                    diagnostics.probe_fs_stop,
                    diagnostics.probe_scratch_removed,
                    diagnostics.probe_root_custody,
                ) = capture_control::finish_evidence();
            }
            match capture_control::current_stop() {
                Some(CaptureStop::Cancelled) => result = Err("Inspection cancelled.".into()),
                Some(CaptureStop::Time)
                    if result.as_ref().is_ok_and(|capture| !capture.partial) =>
                {
                    result =
                        Err("Inspection time budget exhausted; comparison unavailable.".into());
                }
                _ => {}
            }
            let (head, time_stop) = capture_control::outcome(&result);
            #[cfg(test)]
            {
                diagnostics.probe_stop = capture_control::observed();
            }
            ControlledCapture {
                result,
                head,
                time_stop,
                stop: capture_control::observed(),
                #[cfg(test)]
                diagnostics,
            }
        },
    )
}

pub fn capture_commit(
    cwd: &Path,
    comparison: Comparison,
    base_ref: Option<&str>,
    commit_oid: Option<&str>,
) -> Result<Capture, String> {
    #[cfg(test)]
    {
        let mut diagnostics = CaptureDiagnostics::default();
        capture_commit_inner(
            cwd,
            comparison,
            base_ref,
            commit_oid,
            Instant::now(),
            &mut diagnostics,
        )
    }
    #[cfg(not(test))]
    capture_commit_inner(cwd, comparison, base_ref, commit_oid, Instant::now())
}

fn capture_commit_inner(
    cwd: &Path,
    comparison: Comparison,
    base_ref: Option<&str>,
    commit_oid: Option<&str>,
    start: Instant,
    #[cfg(test)] diagnostics: &mut CaptureDiagnostics,
) -> Result<Capture, String> {
    if let Some(raw) = commit_oid {
        if comparison != Comparison::Branch {
            return Err("Single-commit inspection requires Branch changes.".into());
        }
        if !is_valid_commit_oid(raw) {
            return Err("Invalid commit ID.".into());
        }
    }
    #[cfg(test)]
    let stage_start = Instant::now();
    let repo = match open(cwd) {
        Ok(repo) => repo,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::Open, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::Open, None);
            }
            return Err(error);
        }
    };
    let worktree = match repo
        .workdir()
        .ok_or_else(|| "No worktree.".to_owned())
        .and_then(|dir| dir.canonicalize().map_err(err))
    {
        Ok(worktree) => worktree,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::Open, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::Open, None);
            }
            return Err(error);
        }
    };
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::Open, stage_start.elapsed());
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    #[cfg(windows)]
    let mut exact_start_head = if comparison == Comparison::Uncommitted && capture_control::active()
    {
        let identity = exact_head(&repo);
        if capture_control::longer_active() {
            let identity = identity?;
            if let Some(expected) = capture_control::expected() {
                if expected != identity || worktree != cwd {
                    return Err("Inspection source changed; refresh.".into());
                }
            }
            Some(identity)
        } else if worktree == cwd {
            identity.ok()
        } else {
            None
        }
    } else {
        None
    };
    let (head_id, head_tree) = match resolve_head(&repo) {
        Ok(head) => head,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::ResolveHead, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::ResolveHead, None);
            }
            return Err(error);
        }
    };
    #[cfg(windows)]
    if exact_start_head
        .as_ref()
        .is_some_and(|head| head.oid != head_id)
    {
        if capture_control::longer_active() {
            return Err("Git baseline changed during capture; refresh.".into());
        }
        exact_start_head = None;
    }
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::ResolveHead, stage_start.elapsed());
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let (baseline, base_oid, baseline_id) = match select_baseline(
        &repo,
        cwd,
        comparison,
        base_ref,
        head_id,
        head_tree.as_ref(),
    ) {
        Ok(resolved) => resolved,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::SelectBaseline, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::SelectBaseline, None);
            }
            return Err(error);
        }
    };
    #[cfg(windows)]
    capture_control::set_initial_head(exact_start_head.clone());
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::SelectBaseline, stage_start.elapsed());
    #[cfg(test)]
    let stage_start = Instant::now();
    let (commits, commits_limited) = match (comparison, head_id, baseline_id) {
        (Comparison::Branch, Some(head), Some(merge_base)) => {
            match enumerate_branch_commits(&repo, head, merge_base, start) {
                Ok(enumerated) => enumerated,
                Err(error) => {
                    #[cfg(test)]
                    {
                        diagnostics
                            .record_stage(CaptureStage::EnumerateCommits, stage_start.elapsed());
                        diagnostics.record_failure(CaptureStage::EnumerateCommits, None);
                    }
                    return Err(error);
                }
            }
        }
        _ => (Vec::new(), false),
    };
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::EnumerateCommits, stage_start.elapsed());
    let selected_commit = match commit_oid {
        Some(raw) => Some(
            commits
                .iter()
                .find(|commit| commit.oid == raw)
                .cloned()
                .ok_or_else(|| {
                    "Selected commit is not in the current branch comparison; refresh.".to_owned()
                })?,
        ),
        None => None,
    };
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let tree_result = (|| -> Result<(Option<String>, TreeFiles, TreeFiles), String> {
        if let Some(ref chosen) = selected_commit {
            let oid = Oid::from_str(&chosen.oid).map_err(err)?;
            let commit = repo.find_commit(oid).map_err(err)?;
            let parent_tree = if commit.parent_count() > 0 {
                Some(commit.parent(0).and_then(|p| p.tree()).map_err(err)?)
            } else {
                None
            };
            let target_tree = commit.tree().map_err(err)?;
            let old = tree_files(
                &repo,
                parent_tree.as_ref(),
                start,
                #[cfg(test)]
                diagnostics,
            )?;
            let target = tree_files(
                &repo,
                Some(&target_tree),
                start,
                #[cfg(test)]
                diagnostics,
            )?;
            Ok((chosen.baseline_oid.clone(), old, target))
        } else {
            let old = tree_files(
                &repo,
                baseline.as_ref(),
                start,
                #[cfg(test)]
                diagnostics,
            )?;
            let target = if comparison == Comparison::Branch {
                tree_files(
                    &repo,
                    head_tree.as_ref(),
                    start,
                    #[cfg(test)]
                    diagnostics,
                )?
            } else {
                BTreeMap::new()
            };
            Ok((baseline_id.map(|x| x.to_string()), old, target))
        }
    })();
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::TreeFiles, stage_start.elapsed());
    let (effective_baseline_id, old, target) = match tree_result {
        Ok(trees) => trees,
        Err(error) => {
            #[cfg(test)]
            if diagnostics.failure_stage.is_none() {
                diagnostics.record_failure(CaptureStage::TreeFiles, None);
            }
            return Err(error);
        }
    };
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let temp = tempfile::tempdir().map_err(err)?;
    #[cfg(all(test, windows))]
    capture_control::note_scratch(temp.path());
    let scratch = match Repository::init(temp.path()).map_err(err) {
        Ok(scratch) => scratch,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::ScratchInit, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::ScratchInit, None);
            }
            return Err(error);
        }
    };
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::ScratchInit, stage_start.elapsed());
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    if let Err(error) =
        mirror_control_inputs(&repo, &scratch, &worktree, &repo.config().map_err(err)?)
    {
        #[cfg(test)]
        {
            diagnostics.record_stage(CaptureStage::MirrorControls, stage_start.elapsed());
            diagnostics.record_failure(CaptureStage::MirrorControls, None);
        }
        return Err(error);
    }
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::MirrorControls, stage_start.elapsed());
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let sets = match CaptureSets::new(&repo, &scratch, &worktree, comparison, start, old) {
        Ok(sets) => sets,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::CaptureSets, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::CaptureSets, None);
            }
            return Err(error);
        }
    };
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::CaptureSets, stage_start.elapsed());
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let mut staging = Staging::new(&sets)?;
    #[cfg(test)]
    let stage_start = Instant::now();
    if comparison == Comparison::Branch {
        if let Err(error) = compare_branch(&sets, &mut staging, &target) {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::CompareBranch, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::CompareBranch, staging.failure_reason);
            }
            return Err(error);
        }
        #[cfg(test)]
        diagnostics.record_stage(CaptureStage::CompareBranch, stage_start.elapsed());
    } else {
        if let Err(error) = inspect_uncommitted(&sets, &mut staging, &temp) {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::InspectUncommitted, stage_start.elapsed());
                diagnostics
                    .record_failure(CaptureStage::InspectUncommitted, staging.failure_reason);
            }
            return Err(error);
        }
        #[cfg(test)]
        diagnostics.record_stage(CaptureStage::InspectUncommitted, stage_start.elapsed());
    }
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    capture_control_checkpoint()?;
    let (files, patches) = match render_changes(&mut staging) {
        Ok(rendered) => rendered,
        Err(error) => {
            #[cfg(test)]
            {
                diagnostics.record_stage(CaptureStage::RenderChanges, stage_start.elapsed());
                diagnostics.record_failure(CaptureStage::RenderChanges, staging.failure_reason);
            }
            return Err(error);
        }
    };
    #[cfg(test)]
    {
        diagnostics.record_stage(CaptureStage::RenderChanges, stage_start.elapsed());
        for reason in staging.partial_reasons {
            diagnostics.record_partial(reason);
        }
    }
    #[cfg(test)]
    let stage_start = Instant::now();
    #[cfg(windows)]
    if let Some(expected) = exact_start_head {
        if exact_head(&repo).ok().as_ref() != Some(&expected) {
            capture_control::set_initial_head(None);
            if capture_control::longer_active() {
                #[cfg(test)]
                diagnostics.record_failure(CaptureStage::VerifyRefs, None);
                return Err("Git baseline changed during capture; refresh.".into());
            }
        }
    }
    if let Err(error) = verify_refs_unchanged(&repo, head_id, base_ref, base_oid) {
        #[cfg(test)]
        {
            diagnostics.record_stage(CaptureStage::VerifyRefs, stage_start.elapsed());
            diagnostics.record_failure(CaptureStage::VerifyRefs, None);
        }
        return Err(error);
    }
    #[cfg(test)]
    diagnostics.record_stage(CaptureStage::VerifyRefs, stage_start.elapsed());
    Ok(Capture {
        snapshot_id: uuid::Uuid::new_v4().to_string(),
        session_id: String::new(),
        git_context_source: None,
        worktree: worktree.display().to_string(),
        branch: branch_label(&repo, head_id),
        comparison,
        base_ref: base_ref.map(str::to_owned),
        base_oid: base_oid.map(|x| x.to_string()),
        baseline_oid: effective_baseline_id,
        head_oid: head_id.map(|x| x.to_string()),
        commit_oid: selected_commit.as_ref().map(|c| c.oid.clone()),
        commit_kind: selected_commit.as_ref().map(|c| c.kind),
        commit_subject: selected_commit.as_ref().map(|c| c.subject.clone()),
        commit_parent_count: selected_commit.as_ref().map(|c| c.parent_count),
        commits,
        commits_limited,
        captured_at: chrono::Utc::now().to_rfc3339(),
        partial: staging.partial,
        notice: staging
            .partial
            .then(|| "Partial comparison; some content or totals are unavailable.".into()),
        files,
        patches,
        created: Some(Instant::now()),
        #[cfg(test)]
        diagnostics: diagnostics.clone(),
    })
}

#[derive(Default)]
pub struct CaptureStore {
    captures: Vec<Capture>,
}
impl CaptureStore {
    pub(crate) fn contains_id_at(&self, id: &str, now: Instant) -> bool {
        self.captures.iter().any(|capture| {
            capture.snapshot_id == id
                && capture
                    .created
                    .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(300))
        })
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&Capture) -> bool) {
        self.captures.retain(keep);
    }

    pub fn insert(&mut self, capture: Capture) {
        self.insert_at(capture, Instant::now());
    }

    pub(crate) fn insert_at(&mut self, capture: Capture, now: Instant) {
        self.captures.retain(|c| {
            c.created
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(300))
        });
        while self.captures.len() >= 2 {
            self.captures.remove(0);
        }
        self.captures.push(capture);
    }

    pub fn find(&self, session: &str, root: &Path, id: &str) -> Result<&Capture, String> {
        self.find_at(session, root, id, Instant::now())
    }

    pub(crate) fn find_at(
        &self,
        session: &str,
        root: &Path,
        id: &str,
        now: Instant,
    ) -> Result<&Capture, String> {
        self.captures
            .iter()
            .find(|c| {
                c.session_id == session
                    && Path::new(&c.worktree) == root
                    && c.snapshot_id == id
                    && c.created.is_some_and(|t| {
                        now.saturating_duration_since(t) < Duration::from_secs(300)
                    })
            })
            .ok_or("Inspection expired or source changed; refresh.".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    fn init() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-qb", "main"]);
        std::fs::write(d.path().join("a.txt"), "one\ntwo\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "base"]);
        d
    }
    fn complete_uncommitted_capture(dir: &Path, phase: &str) -> Capture {
        let start = Instant::now();
        let (result, diagnostics) =
            capture_commit_with_start(dir, Comparison::Uncommitted, None, None, start);
        let capture = result.unwrap_or_else(|error| {
            panic!(
                "{phase}: capture error after {:?}; failure_stage={:?}; failure_reason={:?}; stages={:?}; err={error}",
                start.elapsed(),
                diagnostics.failure_stage,
                diagnostics.failure_reason,
                diagnostics.stages
            )
        });
        assert!(
            !capture.partial,
            "{phase}: partial capture after {:?}; files={}; partial_reasons={:?}; stages={:?}; notice={:?}",
            start.elapsed(),
            capture.files.len(),
            capture.diagnostics.partial_reasons,
            capture.diagnostics.stages,
            capture.notice
        );
        capture
    }

    #[cfg(windows)]
    #[test]
    fn explicit_extended_capture_accepts_aged_admission_without_changing_normal_budget() {
        let d = init();
        std::fs::write(d.path().join("a.txt"), "changed\n").unwrap();
        let admission = Instant::now().checked_sub(Duration::from_secs(6)).unwrap();
        let (ordinary, diagnostics) =
            capture_commit_with_start(d.path(), Comparison::Uncommitted, None, None, admission);
        assert!(ordinary.is_err(), "ordinary aged capture must stop");
        assert_eq!(
            diagnostics.failure_reason,
            Some(BudgetReason::TreeWalkTimeBudget)
        );

        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (extended, diag) = capture_extended_probe(d.path(), admission, &cancel);
        let extended =
            extended.unwrap_or_else(|err| panic!("extended capture failed: {err}; {diag:?}"));
        assert!(!extended.partial);
        assert_eq!(extended.files.len(), 1);
        assert_eq!(extended.files[0].path, "a.txt");
        assert_eq!(extended.files[0].status, "Modified");
    }

    #[cfg(windows)]
    #[test]
    fn extended_capture_keeps_one_admission_clock_and_explicit_stop_type() {
        use std::sync::{atomic::AtomicBool, Arc};
        let d = init();
        let cancel = Arc::new(AtomicBool::new(false));
        let expired = Instant::now().checked_sub(Duration::from_secs(61)).unwrap();
        capture_control::run(true, expired, cancel.clone(), None, None, || {
            assert!(
                capture_time_exceeded(Instant::now()),
                "fresh local stopwatch cannot reset admission"
            );
            assert_eq!(capture_control::observed(), Some(CaptureStop::Time));
        });
        let (result, diag) = capture_extended_probe(d.path(), expired, &cancel);
        assert!(result.is_err());
        assert_eq!(diag.probe_stop, Some(CaptureStop::Time));
        assert!(
            diag.stages.is_empty(),
            "already expired operation must not begin a scan"
        );

        // A non-time limit is still governed by its own source counter.
        capture_control::run(true, Instant::now(), cancel.clone(), None, None, || {
            let cells = WalkCells::new();
            cells.count.set(CANDIDATES);
            assert!(cells.over(Instant::now()));
            assert_eq!(
                cells.exceeded_reason.get(),
                Some(BudgetReason::WalkCandidateLimit)
            );
            assert_eq!(capture_control::observed(), None);
        });
        std::fs::write(d.path().join("large.txt"), vec![b'x'; INPUT_LIMIT + 1]).unwrap();
        let (result, diag) = capture_extended_probe(d.path(), Instant::now(), &cancel);
        let capture = result.unwrap();
        assert!(capture.partial, "oversized input must stay incomplete");
        assert_eq!(diag.probe_stop, None);
        assert!(capture
            .files
            .iter()
            .any(|f| f.path == "large.txt" && f.notice.is_some()));
        assert!(
            !capture_time_exceeded(Instant::now()),
            "probe state must be removed"
        );
        let non_time = CaptureDiagnostics {
            probe_stop: Some(CaptureStop::Time),
            failure_reason: Some(BudgetReason::TreeWalkCandidateLimit),
            ..Default::default()
        };
        assert!(!normal_time_stop(&non_time));
        let traversal_limit = CaptureDiagnostics {
            probe_stop: Some(CaptureStop::Time),
            probe_fs_stop: Some(ProbeFsStop::Candidate),
            failure_reason: Some(BudgetReason::FsWalkBudget),
            ..Default::default()
        };
        assert!(!normal_time_stop(&traversal_limit));
    }

    #[cfg(windows)]
    #[test]
    fn extended_capture_cancel_during_actual_visit_releases_custody() {
        use std::{
            sync::{
                atomic::{AtomicBool, Ordering},
                mpsc, Arc,
            },
            thread,
        };
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-qb", "main"]);
        std::fs::create_dir(d.path().join("nested")).unwrap();
        std::fs::write(d.path().join("nested/leaf.txt"), "old\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "base"]);
        std::fs::write(d.path().join("nested/leaf.txt"), "new\n").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (resume_tx, resume_rx) = mpsc::sync_channel(1);
        thread::scope(|scope| {
            let path = d.path().to_owned();
            let worker_cancel = cancel.clone();
            let worker = scope.spawn(move || {
                capture_probe(
                    &path,
                    Instant::now(),
                    true,
                    worker_cancel,
                    Some(Box::new(move || {
                        ready_tx.send(()).unwrap();
                        resume_rx.recv().unwrap();
                    })),
                )
            });
            let reached = ready_rx.recv_timeout(Duration::from_secs(20));
            let rename_while_held = if reached.is_ok() {
                Some(std::fs::rename(
                    d.path().join("nested"),
                    d.path().join("renamed"),
                ))
            } else {
                None
            };
            cancel.store(true, Ordering::Release);
            let _ = resume_tx.send(());
            let (result, diag) = worker.join().unwrap();
            reached.expect("capture must reach a native leaf visit");
            assert!(result.is_err(), "cancelled capture must not publish");
            assert_eq!(diag.probe_stop, Some(CaptureStop::Cancelled));
            assert!(
                rename_while_held.unwrap().is_err(),
                "pinned fixture directory must reject rename while held"
            );
            assert_eq!(diag.probe_scratch_removed, Some(true));
            assert!(diag.probe_root_custody.is_some());
            assert!(diag
                .stages
                .iter()
                .any(|(stage, _)| *stage == CaptureStage::InspectUncommitted));
        });
        std::fs::rename(d.path().join("nested"), d.path().join("renamed")).unwrap();
        std::fs::rename(
            d.path().join("renamed/leaf.txt"),
            d.path().join("renamed/after.txt"),
        )
        .unwrap();
        let (result, diagnostics) = capture_commit_with_start(
            d.path(),
            Comparison::Uncommitted,
            None,
            None,
            Instant::now(),
        );
        assert!(
            result.is_ok(),
            "ordinary capture should still work: {diagnostics:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn extended_capture_rejects_same_oid_branch_switch_during_visit() {
        use std::sync::{atomic::AtomicBool, Arc};
        let d = init();
        std::fs::write(d.path().join("a.txt"), "changed\n").unwrap();
        git(d.path(), &["branch", "alternate"]);
        let root = d.path().to_owned();
        let (result, diagnostics) = capture_probe(
            d.path(),
            Instant::now(),
            true,
            Arc::new(AtomicBool::new(false)),
            Some(Box::new(move || {
                Repository::open(root)
                    .unwrap()
                    .set_head("refs/heads/alternate")
                    .unwrap();
            })),
        );
        assert!(
            result.is_err(),
            "an extended capture must not publish under a different symbolic branch even when HEAD OID matches: {diagnostics:?}"
        );
        assert_eq!(diagnostics.probe_scratch_removed, Some(true));
    }
    #[cfg(windows)]
    #[test]
    fn controlled_capture_eligibility_is_typed_and_bound_to_exact_head() {
        use std::sync::{atomic::AtomicBool, Arc};
        let d = init();
        std::fs::write(d.path().join("a.txt"), "changed\n").unwrap();
        let head = exact_head(&Repository::open(d.path()).unwrap()).unwrap();
        let admission = Instant::now().checked_sub(Duration::from_secs(6)).unwrap();
        let root = d.path().canonicalize().unwrap();
        let normal = capture_controlled(&root, admission, CaptureMode::Ordinary);
        assert!(normal.result.is_err());
        assert!(normal.time_stop);
        assert_eq!(normal.head, Some(head.clone()));

        let extended = capture_controlled(
            &root,
            admission,
            CaptureMode::Extended {
                expected: head.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        let capture = extended.result.unwrap();
        assert!(!capture.partial);
        assert_eq!(capture.files.len(), 1);
        assert!(!extended.time_stop);

        std::fs::write(d.path().join("large.txt"), vec![b'x'; INPUT_LIMIT + 1]).unwrap();
        let ordinary = capture_controlled(&root, Instant::now(), CaptureMode::Ordinary);
        assert!(ordinary.result.unwrap().partial);
        assert!(
            !ordinary.time_stop,
            "non-time limits do not create eligibility"
        );

        git(d.path(), &["branch", "alternate"]);
        Repository::open(d.path())
            .unwrap()
            .set_head("refs/heads/alternate")
            .unwrap();
        let stale = capture_controlled(
            &root,
            Instant::now(),
            CaptureMode::Extended {
                expected: head,
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        assert!(stale.result.is_err());
        assert!(!stale.time_stop);
        assert!(stale.head.is_none());
    }
    #[cfg(windows)]
    #[test]
    fn controlled_nested_traversal_propagates_selected_candidate_stop() {
        use std::sync::{atomic::AtomicBool, Arc};
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("nested")).unwrap();
        std::fs::write(d.path().join("nested/file.txt"), "content").unwrap();
        capture_control::run(
            false,
            Instant::now(),
            Arc::new(AtomicBool::new(false)),
            None,
            None,
            || {
                let error = crate::git_changes_fs::nested_candidate_stop(d.path()).unwrap_err();
                assert_eq!(
                    error
                        .get_ref()
                        .and_then(|cause| cause
                            .downcast_ref::<crate::git_changes_fs::TraversalBudgetStop>()),
                    Some(&crate::git_changes_fs::TraversalBudgetStop::Candidate),
                );
            },
        );
    }

    #[cfg(windows)]
    #[test]
    fn exact_head_distinguishes_unborn_symbolic_and_detached_authority() {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-qb", "main"]);
        let repo = Repository::open(d.path()).unwrap();
        let unborn = exact_head(&repo).unwrap();
        assert_eq!(unborn.symbolic.as_deref(), Some("refs/heads/main"));
        assert_eq!(unborn.oid, None);
        std::fs::write(d.path().join("a.txt"), "content").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "base"]);
        let symbolic = exact_head(&repo).unwrap();
        assert_eq!(symbolic.symbolic.as_deref(), Some("refs/heads/main"));
        assert!(symbolic.oid.is_some());
        repo.set_head_detached(symbolic.oid.unwrap()).unwrap();
        let detached = exact_head(&repo).unwrap();
        assert_eq!(detached.oid, symbolic.oid);
        assert_eq!(detached.symbolic, None);
        assert_ne!(detached, symbolic);
    }

    #[cfg(windows)]
    fn normal_time_stop(diagnostics: &CaptureDiagnostics) -> bool {
        if diagnostics.probe_stop != Some(CaptureStop::Time) {
            return false;
        }
        match diagnostics.failure_reason {
            Some(BudgetReason::TreeWalkTimeBudget | BudgetReason::CompareTimeBudget) => true,
            Some(BudgetReason::FsWalkBudget) => {
                diagnostics.probe_fs_stop == Some(ProbeFsStop::Clock)
            }
            Some(_) => false,
            None => diagnostics.partial_reasons.iter().any(|reason| {
                matches!(
                    reason,
                    BudgetReason::WalkTimeBudget | BudgetReason::RenderTimeBudget
                )
            }),
        }
    }

    #[cfg(windows)]
    fn fixture_git(dir: &Path, args: &[&str]) {
        let mut command = vec![
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.hooksPath=NUL",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
        ];
        command.extend_from_slice(args);
        git(dir, &command);
    }

    #[cfg(windows)]
    fn qualification_seed(count: usize) -> tempfile::TempDir {
        let seed = tempfile::tempdir().unwrap();
        fixture_git(seed.path(), &["init", "-qb", "main"]);
        std::fs::write(seed.path().join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(seed.path().join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(seed.path().join(".gitattributes"), "*.txt text eol=lf\n").unwrap();
        for n in 0..count - 3 {
            let directory = seed.path().join(format!("dir{:03}", n / 80));
            if n % 80 == 0 {
                std::fs::create_dir(&directory).unwrap();
            }
            let text = format!("generated line {n}\n").repeat(1 + n % 64);
            std::fs::write(directory.join(format!("file{n:05}.txt")), text).unwrap();
        }
        fixture_git(seed.path(), &["add", "."]);
        fixture_git(seed.path(), &["commit", "-qm", "disposable fixture"]);

        seed
    }

    #[cfg(windows)]
    fn qualification_clone(
        seed: &Path,
        count: usize,
        packed: bool,
        dirty: bool,
    ) -> tempfile::TempDir {
        let fixture = tempfile::tempdir().unwrap();
        let clone_mode = if packed {
            "--no-local"
        } else {
            "--no-hardlinks"
        };
        fixture_git(
            fixture.path(),
            &["clone", "-q", clone_mode, seed.to_str().unwrap(), "."],
        );
        let packs = std::fs::read_dir(fixture.path().join(".git/objects/pack"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "pack"))
            .count();
        assert_eq!(packed, packs > 0);
        assert_eq!(
            Repository::open(fixture.path())
                .unwrap()
                .index()
                .unwrap()
                .len(),
            count
        );
        if dirty {
            std::fs::write(fixture.path().join("a.txt"), "stage\n").unwrap();
            fixture_git(fixture.path(), &["add", "a.txt"]);
            std::fs::write(fixture.path().join("a.txt"), "final\n").unwrap();
            std::fs::write(fixture.path().join("dir000/file00000.txt"), "changed\n").unwrap();
            std::fs::write(fixture.path().join("new.txt"), "new\n").unwrap();
        }
        std::fs::write(fixture.path().join("ignored.txt"), "ignored\n").unwrap();
        fixture
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "explicit Phase A native Windows qualification on generated disposable clones"]
    fn windows_explicit_extended_native_qualification() {
        use std::sync::{atomic::AtomicBool, Arc};

        let case = std::env::var("ORKWORKS_EXTENDED_QUALIFY_CASE")
            .unwrap_or_else(|_| "4403,loose,dirty,0".into());
        let parts: Vec<_> = case.split(',').collect();
        assert_eq!(parts.len(), 4);
        let count: usize = parts[0].parse().unwrap();
        assert!([2995, 4403].contains(&count));
        let packed = match parts[1] {
            "loose" => false,
            "packed" => true,
            _ => panic!("invalid layout"),
        };
        let dirty = match parts[2] {
            "dirty" => true,
            "clean" => false,
            _ => panic!("invalid fixture state"),
        };
        let round: usize = parts[3].parse().unwrap();
        assert!(round < 3);

        let seed = qualification_seed(count);
        let make_fixture = || qualification_clone(seed.path(), count, packed, dirty);

        let mut reference = None;
        let mut observe = |dir: &Path, phase: &str, longer: bool| {
            let admission = Instant::now();
            let (result, diagnostics) = capture_probe(
                dir,
                admission,
                longer,
                Arc::new(AtomicBool::new(false)),
                None,
            );
            let elapsed = admission.elapsed();
            let status = match &result {
                Ok(capture) if capture.partial => "partial",
                Ok(_) => "complete",
                Err(_) => "unavailable",
            };
            println!(
                "extended-qualification case={case} phase={phase} longer={longer} status={status} elapsed_ms={:.3} changed={} error={:?} diagnostics={:?}",
                elapsed.as_secs_f64()*1000.0, result.as_ref().map(|capture|capture.files.len()).unwrap_or(0),
                result.as_ref().err(), diagnostics,
            );
            if let Ok(capture) = &result {
                if !capture.partial {
                    let expected = if dirty {
                        vec![
                            ("a.txt", "Modified", Some(1), Some(2)),
                            ("dir000/file00000.txt", "Modified", Some(1), Some(1)),
                            ("new.txt", "New", Some(1), Some(0)),
                        ]
                    } else {
                        vec![]
                    };
                    let summary: Vec<_> = capture
                        .files
                        .iter()
                        .map(|file| {
                            (
                                file.path.as_str(),
                                file.status.as_str(),
                                file.additions,
                                file.deletions,
                            )
                        })
                        .collect();
                    assert_eq!(summary, expected);
                    assert!(capture.files.iter().all(|file| file.notice.is_none()));
                    let normalized: Vec<_> = capture
                        .files
                        .iter()
                        .map(|file| {
                            (
                                file.path.clone(),
                                file.status.clone(),
                                file.additions,
                                file.deletions,
                                file.notice.clone(),
                                capture.patches.get(&file.id).cloned(),
                            )
                        })
                        .collect();
                    if let Some(expected) = &reference {
                        assert_eq!(&normalized, expected);
                    } else {
                        reference = Some(normalized);
                    }
                    if dirty {
                        for (path, lines) in [
                            ("a.txt", vec!["+final", "-one", "-two"]),
                            (
                                "dir000/file00000.txt",
                                vec!["+changed", "-generated line 0"],
                            ),
                            ("new.txt", vec!["+new"]),
                        ] {
                            let file = capture.files.iter().find(|file| file.path == path).unwrap();
                            let patch = capture.patches.get(&file.id).unwrap();
                            for line in lines {
                                assert!(
                                    patch.lines().any(|candidate| candidate == line),
                                    "missing fixture patch line"
                                );
                            }
                        }
                    }
                }
            }
            if longer {
                assert!(
                    elapsed < Duration::from_secs(60)
                        && result.as_ref().is_ok_and(|capture| !capture.partial)
                        && diagnostics.probe_stop.is_none()
                        && diagnostics.probe_scratch_removed == Some(true)
                        && diagnostics.probe_root_custody.is_some(),
                    "extended known-result/60-second gate failed for {case} {phase}; stop qualification"
                );
            }
            (result, diagnostics)
        };

        // Pair independent ordinary and longer fixtures, including each
        // strategy's subsequent pass. A third, independent clone supplies
        // the product sequence after the ordinary typed time stop.
        for longer_first in if round % 2 == 0 {
            [true, false]
        } else {
            [false, true]
        } {
            let fixture = make_fixture();
            if longer_first {
                let _ = observe(fixture.path(), "independent-extended-first", true);
                let _ = observe(fixture.path(), "independent-extended-subsequent", true);
            } else {
                let (ordinary, diag) = observe(fixture.path(), "independent-ordinary-first", false);
                let _ = observe(fixture.path(), "independent-ordinary-subsequent", false);
                assert!(
                    normal_time_stop(&diag)
                        && !ordinary.as_ref().is_ok_and(|capture| !capture.partial),
                    "normal time stop not reproduced for {case}; qualification inconclusive"
                );
            }
            std::fs::rename(
                fixture.path().join("ignored.txt"),
                fixture.path().join("ignored-renamed.txt"),
            )
            .unwrap();
        }
        let fixture = make_fixture();
        let (ordinary, diag) = observe(fixture.path(), "sequence-ordinary-first", false);
        assert!(
            normal_time_stop(&diag) && !ordinary.as_ref().is_ok_and(|capture| !capture.partial),
            "same-subject normal time stop not reproduced for {case}; qualification inconclusive"
        );
        let _ = observe(fixture.path(), "sequence-extended", true);
        std::fs::rename(
            fixture.path().join("ignored.txt"),
            fixture.path().join("ignored-renamed.txt"),
        )
        .unwrap();
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "explicit Phase B Windows qualification with isolated authenticated router and Electron"]
    async fn windows_explicit_extended_desktop_qualification() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };

        let case = std::env::var("ORKWORKS_EXTENDED_QUALIFY_CASE")
            .expect("explicit qualification case required");
        let parts: Vec<_> = case.split(',').collect();
        assert_eq!(parts.len(), 4);
        let count: usize = parts[0].parse().unwrap();
        assert!([2995, 4403].contains(&count));
        let packed = match parts[1] {
            "loose" => false,
            "packed" => true,
            _ => panic!("invalid layout"),
        };
        let dirty = match parts[2] {
            "dirty" => true,
            "clean" => false,
            _ => panic!("invalid fixture state"),
        };
        assert!(parts[3].parse::<usize>().unwrap() < 3);
        let node = std::path::PathBuf::from(
            std::env::var_os("ORKWORKS_EXTENDED_QUALIFY_NODE")
                .expect("explicit pinned Node executable required"),
        );
        assert!(node.is_absolute() && node.is_file());
        let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop");
        let seed = qualification_seed(count);
        let fixture = qualification_clone(seed.path(), count, packed, dirty);
        let root = fixture.path().to_owned();
        let head_before = std::fs::read(root.join(".git/HEAD")).unwrap();
        let index_before = std::fs::read(root.join(".git/index")).unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let state = crate::test_support::test_app_state_with_workspace(workspace.path());
        let mut meta = crate::test_support::test_session_metadata(
            "created",
            "Synthetic Changes subject",
            &root.display().to_string(),
            "ended",
            "2026-10-13T10:00:00Z",
            "2026-10-13T10:00:00Z",
        );
        meta.cwd = root.display().to_string();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let owner = state.git_changes_owner();
        let rename_blocked = Arc::new(AtomicBool::new(false));
        let rename_target = root.with_extension("qualification-renamed");
        assert!(!rename_target.exists());
        {
            let mut owner = owner.lock().unwrap();
            owner.enable_extended_fixture(Duration::ZERO);
            let rename_blocked = rename_blocked.clone();
            let root = root.clone();
            let rename_target = rename_target.clone();
            owner.set_fixture_visit(Box::new(move || {
                // Real Windows directory rename against the disposable repository
                // while the native traversal owns its pinned root handle.
                match std::fs::rename(&root, &rename_target) {
                    Err(_) => rename_blocked.store(true, Ordering::Release),
                    Ok(()) => std::fs::rename(&rename_target, &root).unwrap(),
                }
            }));
        }

        let token = uuid::Uuid::new_v4().to_string();
        let _token = crate::test_support::open_plan_token::set(&token).await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = crate::build_router(state.clone());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        struct Server(tokio::task::JoinHandle<()>);
        impl Drop for Server {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _server = Server(server);
        let shell_root = root.clone();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(node)
                .current_dir(desktop)
                .args([
                    "--experimental-strip-types",
                    "--test",
                    "--test-name-pattern=^fixed shell: app-review-extended-native$",
                    "tests/applicationShell.test.mjs",
                ])
                .env("ORKWORKS_EXTENDED_NATIVE_BASE", format!("http://{addr}"))
                .env("ORKWORKS_EXTENDED_NATIVE_TOKEN", token)
                .env("ORKWORKS_EXTENDED_NATIVE_ROOT", shell_root)
                .env(
                    "ORKWORKS_EXTENDED_NATIVE_DIRTY",
                    if dirty { "1" } else { "0" },
                )
                .output()
                .expect("run isolated Electron qualification shell")
        })
        .await
        .unwrap();
        println!("extended-native case={case}");
        println!("{}", String::from_utf8_lossy(&output.stdout));
        if !output.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        }
        assert!(
            output.status.success(),
            "actual desktop qualification failed; stop on first case failure"
        );

        let owner = owner.lock().unwrap();
        let normal = owner
            .fixture_normal_diagnostics
            .as_ref()
            .expect("actual ordinary capture");
        let extended = owner
            .fixture_extended_diagnostics
            .as_ref()
            .expect("actual extended capture");
        println!("extended-native normal={normal:?} extended={extended:?}");
        assert!(
            normal_time_stop(normal),
            "ordinary native typed time stop not reproduced"
        );
        assert_eq!(normal.probe_scratch_removed, Some(true));
        assert_eq!(extended.probe_stop, None);
        assert_eq!(extended.probe_scratch_removed, Some(true));
        assert!(extended.probe_root_custody.is_some());
        drop(owner);
        assert!(
            rename_blocked.load(Ordering::Acquire),
            "native root rename was not blocked while held"
        );
        assert_eq!(std::fs::read(root.join(".git/HEAD")).unwrap(), head_before);
        assert_eq!(
            std::fs::read(root.join(".git/index")).unwrap(),
            index_before
        );
        std::fs::rename(&root, &rename_target).unwrap();
        std::fs::rename(&rename_target, &root).unwrap();
        println!("extended-native editing: native rename held=rejected after=accepted; HEAD/index unchanged");
    }

    #[test]
    fn comparisons_separate_commits_from_dirty_worktree_and_use_merge_base() {
        let d = init();
        git(d.path(), &["checkout", "-qb", "feature"]);
        std::fs::write(d.path().join("committed.txt"), "branch\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "feature"]);
        git(d.path(), &["checkout", "main"]);
        std::fs::write(d.path().join("base-only.txt"), "base advanced\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "advance"]);
        git(d.path(), &["checkout", "feature"]);
        std::fs::write(d.path().join("a.txt"), "staged\n").unwrap();
        git(d.path(), &["add", "."]);
        std::fs::write(d.path().join("a.txt"), "final\n").unwrap();
        std::fs::write(d.path().join("new.txt"), "new\n").unwrap();
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert_eq!(
            a.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["a.txt", "new.txt"]
        );
        assert!(a.patches.values().any(|p| p.contains("+final")));
        assert!(!a.patches.values().any(|p| p.contains("+staged")));
        let b = capture(d.path(), Comparison::Branch, Some("refs/heads/main")).unwrap();
        assert_eq!(b.files.len(), 1);
        assert_eq!(b.files[0].path, "committed.txt");
        assert_ne!(b.baseline_oid, b.base_oid);
    }
    #[test]
    fn unborn_ignored_binary_rename_and_no_repository_are_truthful() {
        let d = tempfile::tempdir().unwrap();
        assert!(capture(d.path(), Comparison::Uncommitted, None).is_err());
        git(d.path(), &["init", "-qb", "main"]);
        std::fs::write(d.path().join(".gitignore"), "ignored\n").unwrap();
        std::fs::write(d.path().join("ignored"), "secret").unwrap();
        std::fs::write(d.path().join("binary"), b"a\0b").unwrap();
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert_eq!(a.files.len(), 2);
        assert!(a
            .files
            .iter()
            .any(|f| f.notice.as_deref() == Some("Binary file; no text patch.")));
        assert!(capture(d.path(), Comparison::Branch, Some("refs/heads/main")).is_err());
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "base"]);
        std::fs::rename(d.path().join(".gitignore"), d.path().join("renamed")).unwrap();
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(a
            .files
            .iter()
            .any(|f| f.status == "Renamed" && f.additions == Some(0)));
    }
    #[test]
    fn conflicts_and_large_inputs_remain_explicitly_unavailable() {
        let d = init();
        std::fs::write(d.path().join("huge.txt"), vec![b'x'; INPUT_LIMIT + 1]).unwrap();
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(a.partial);
        assert!(a
            .files
            .iter()
            .any(|f| f.path == "huge.txt" && f.additions.is_none() && f.notice.is_some()));
        std::fs::remove_file(d.path().join("huge.txt")).unwrap();
        git(d.path(), &["checkout", "-qb", "feature"]);
        std::fs::write(d.path().join("a.txt"), "feature\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "feature"]);
        git(d.path(), &["checkout", "main"]);
        std::fs::write(d.path().join("a.txt"), "main\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "main"]);
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "merge",
                "feature",
            ])
            .current_dir(d.path())
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            Repository::open(d.path())
                .unwrap()
                .index()
                .unwrap()
                .has_conflicts(),
            "Expected an actual merge conflict, got stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        // Even a file that currently matches HEAD remains an unmerged index entry.
        std::fs::write(d.path().join("a.txt"), "main\n").unwrap();
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(a
            .files
            .iter()
            .any(|f| f.path == "a.txt"
                && f.notice.as_deref() == Some("Conflict; patch unavailable.")));
    }
    #[cfg(unix)]
    #[test]
    fn fifo_and_nested_symlink_do_not_read_targets_or_block() {
        use std::{ffi::CString, os::unix::fs::symlink};
        let d = init();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "OUTSIDE SECRET").unwrap();
        symlink(outside.path(), d.path().join("escape")).unwrap();
        let fifo = CString::new(d.path().join("pipe").as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(a
            .files
            .iter()
            .any(|f| f.path == "pipe" && f.notice.is_some()));
        assert!(!a.files.iter().any(|f| f.path.contains("secret")));
    }
    #[cfg(unix)]
    #[test]
    fn leaf_replaced_with_symlink_during_read_fails_closed() {
        use std::os::unix::fs::symlink;
        let d = init();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret");
        std::fs::write(&secret, "OUTSIDE SECRET").unwrap();
        let mut results = Vec::new();
        crate::git_changes_fs::walk(
            &d.path().canonicalize().unwrap(),
            |entry| {
                results.push(entry);
                true
            },
            |path, _| {
                if path == Path::new("a.txt") {
                    std::fs::remove_file(d.path().join(path)).unwrap();
                    symlink(&secret, d.path().join(path)).unwrap();
                }
                true
            },
            |_, _| Ok((None, crate::git_changes_eol::Eol::Raw)),
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert!(results
            .iter()
            .any(|r| r.path == Path::new("a.txt") && r.content.is_err()));
    }
    #[test]
    fn forced_staged_additions_are_included_even_when_ignored() {
        let d = init();
        std::fs::create_dir(d.path().join("ignored")).unwrap();
        std::fs::write(d.path().join(".gitignore"), "ignored/\n").unwrap();
        std::fs::write(d.path().join("ignored/new.txt"), "staged content\n").unwrap();
        git(d.path(), &["add", "-f", "ignored/new.txt"]);
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(
            c.files.iter().any(|f| f.path == "ignored/new.txt"),
            "captured paths: {:?}",
            c.files.iter().map(|f| &f.path).collect::<Vec<_>>()
        );
    }
    #[test]
    fn deleted_binary_files_obey_the_aggregate_capture_budget() {
        let d = init();
        for i in 0..6 {
            std::fs::write(d.path().join(format!("{i}.bin")), vec![0; 900_000]).unwrap();
        }
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "binary baseline"]);
        for i in 0..6 {
            std::fs::remove_file(d.path().join(format!("{i}.bin"))).unwrap();
        }
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(
            c.partial,
            "deletion inputs over the capture budget must be partial"
        );
    }
    #[test]
    fn unchanged_oversized_files_are_not_reported_as_deltas() {
        let d = init();
        std::fs::write(d.path().join("large.bin"), vec![0; INPUT_LIMIT + 1]).unwrap();
        std::fs::create_dir(d.path().join("nested")).unwrap();
        std::fs::write(d.path().join("nested/large.bin"), vec![0; INPUT_LIMIT + 1]).unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "large baseline"]);
        let a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!a.partial);
        assert!(a.files.is_empty());
        let b = capture(d.path(), Comparison::Branch, Some("refs/heads/main")).unwrap();
        assert!(!b.partial);
        assert!(b.files.is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn unsupported_untracked_names_cannot_be_reported_as_clean() {
        #[cfg(target_os = "linux")]
        use std::os::unix::ffi::OsStringExt;
        let d = init();
        std::fs::write(d.path().join("bad:path"), "content").unwrap();
        assert!(capture(d.path(), Comparison::Uncommitted, None).is_err());
        std::fs::remove_file(d.path().join("bad:path")).unwrap();
        #[cfg(target_os = "linux")]
        {
            std::fs::write(
                d.path().join(std::ffi::OsString::from_vec(vec![0xff])),
                "content",
            )
            .unwrap();
            assert!(capture(d.path(), Comparison::Uncommitted, None).is_err());
        }
    }
    fn stage_file_mode(dir: &Path, mode: &str, content: &[u8]) {
        let repo = Repository::open(dir).unwrap();
        let id = repo.blob(content).unwrap();
        git(
            dir,
            &["update-index", "--cacheinfo", &format!("{mode},{id},a.txt")],
        );
        std::fs::write(dir.join("a.txt"), content).unwrap();
    }

    #[test]
    fn file_symlink_conversions_include_content_in_both_comparisons() {
        for reverse in [false, true] {
            for comparison in [Comparison::Uncommitted, Comparison::Branch] {
                let d = init();
                git(d.path(), &["config", "core.symlinks", "false"]);
                if reverse {
                    stage_file_mode(d.path(), "120000", b"somewhere");
                    git(d.path(), &["commit", "-qm", "link baseline"]);
                }
                git(d.path(), &["checkout", "-qb", "feature"]);
                let (mode, content): (&str, &[u8]) = if reverse {
                    ("100644", b"one\ntwo\n")
                } else {
                    ("120000", b"somewhere")
                };
                stage_file_mode(d.path(), mode, content);
                let base = if comparison == Comparison::Branch {
                    git(d.path(), &["commit", "-qm", "convert type"]);
                    Some("refs/heads/main")
                } else {
                    None
                };
                let c = capture(d.path(), comparison, base).unwrap();
                assert!(!c.partial);
                assert_eq!(c.files.len(), 1);
                let file = &c.files[0];
                assert_eq!(file.status, "Type changed");
                assert_eq!(
                    (file.additions, file.deletions),
                    if reverse {
                        (Some(2), Some(1))
                    } else {
                        (Some(1), Some(2))
                    }
                );
                assert!(file.notice.is_none());
                let patch = &c.patches[&file.id];
                for line in if reverse {
                    ["-somewhere", "+one", "+two"]
                } else {
                    ["+somewhere", "-one", "-two"]
                } {
                    assert!(patch.lines().any(|l| l == line), "missing {line}: {patch}");
                }
                assert!(patch.contains(if reverse {
                    "deleted file mode 120000"
                } else {
                    "deleted file mode 100644"
                }));
                assert!(patch.contains(if reverse {
                    "new file mode 100644"
                } else {
                    "new file mode 120000"
                }));
            }
        }
    }

    #[test]
    fn type_conversion_with_identical_bytes_keeps_zero_net_totals_and_full_patch() {
        let d = init();
        git(d.path(), &["config", "core.symlinks", "false"]);
        stage_file_mode(d.path(), "100644", b"somewhere");
        git(d.path(), &["commit", "-qm", "same content baseline"]);
        stage_file_mode(d.path(), "120000", b"somewhere");
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!c.partial);
        assert_eq!(c.files.len(), 1);
        let file = &c.files[0];
        assert_eq!((file.additions, file.deletions), (Some(0), Some(0)));
        let patch = &c.patches[&file.id];
        assert!(patch.lines().any(|line| line == "-somewhere"));
        assert!(patch.lines().any(|line| line == "+somewhere"));
    }

    #[test]
    fn type_conversion_counts_only_net_changed_lines() {
        let d = init();
        git(d.path(), &["config", "core.symlinks", "false"]);
        stage_file_mode(d.path(), "120000", b"one\n");
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!c.partial);
        assert_eq!(c.files.len(), 1);
        let file = &c.files[0];
        assert_eq!((file.additions, file.deletions), (Some(0), Some(1)));
        let patch = &c.patches[&file.id];
        for line in ["-one", "-two", "+one"] {
            assert!(patch.lines().any(|l| l == line));
        }
    }

    #[test]
    fn binary_type_conversion_keeps_content_and_totals_unavailable() {
        let d = init();
        git(d.path(), &["config", "core.symlinks", "false"]);
        stage_file_mode(d.path(), "100644", b"binary\0content");
        git(d.path(), &["commit", "-qm", "binary baseline"]);
        stage_file_mode(d.path(), "120000", b"somewhere");
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert_eq!(c.files.len(), 1);
        let file = &c.files[0];
        assert_eq!((file.additions, file.deletions), (None, None));
        assert_eq!(file.notice.as_deref(), Some("Binary file; no text patch."));
        assert!(c.patches.get(&file.id).is_none_or(String::is_empty));
    }

    #[test]
    fn type_conversion_applies_patch_budget_to_both_sides_together() {
        let d = init();
        git(d.path(), &["config", "core.symlinks", "false"]);
        // Each rendered side is below 256 KiB; their combined patch is above it.
        stage_file_mode(d.path(), "100644", "old\n".repeat(28_000).as_bytes());
        git(d.path(), &["commit", "-qm", "large text baseline"]);
        stage_file_mode(d.path(), "120000", "new\n".repeat(28_000).as_bytes());
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(c.partial);
        assert_eq!(c.files.len(), 1);
        let file = &c.files[0];
        assert_eq!((file.additions, file.deletions), (None, None));
        assert_eq!(
            file.notice.as_deref(),
            Some("Patch exceeds display budget.")
        );
        assert!(c.patches[&file.id].is_empty());
    }

    #[test]
    fn branch_mode_changes_ignore_worktree_filemode_configuration() {
        let d = init();
        git(d.path(), &["checkout", "-qb", "feature"]);
        git(d.path(), &["update-index", "--chmod=+x", "a.txt"]);
        git(d.path(), &["commit", "-qm", "executable"]);
        git(d.path(), &["config", "core.filemode", "false"]);
        let c = capture(d.path(), Comparison::Branch, Some("refs/heads/main")).unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].path, "a.txt");
        assert_eq!(
            (c.files[0].additions, c.files[0].deletions),
            (Some(0), Some(0))
        );
        let patch = &c.patches[&c.files[0].id];
        assert!(patch.contains("old mode 100644"));
        assert!(patch.contains("new mode 100755"));
    }
    #[test]
    fn non_symlink_checkouts_preserve_git_link_semantics() {
        let d = init();
        let repo = Repository::open(d.path()).unwrap();
        let id = repo.blob(b"target.txt").unwrap();
        git(
            d.path(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{id},link"),
            ],
        );
        git(d.path(), &["commit", "-qm", "link"]);
        git(d.path(), &["config", "core.symlinks", "false"]);
        std::fs::write(d.path().join("link"), "target.txt").unwrap();
        let c = complete_uncommitted_capture(d.path(), "link-text checkout");
        assert!(c.files.is_empty());
        git(d.path(), &["rm", "--cached", "link"]);
        git(d.path(), &["add", "link"]);
        let converted = complete_uncommitted_capture(d.path(), "link converted to regular file");
        assert_eq!(converted.files.len(), 1);
        assert_eq!(converted.files[0].path, "link");
        git(d.path(), &["rm", "--cached", "link"]);
        let untracked = complete_uncommitted_capture(d.path(), "untracked link-text file");
        assert_eq!(untracked.files.len(), 1);
        assert_eq!(untracked.files[0].path, "link");
    }
    #[test]
    fn crlf_checkout_normalization_matches_git_for_config_and_attributes() {
        for attributes in [None, Some("*.txt text eol=crlf\n"), Some("*.txt -text\n")] {
            let d = init();
            if let Some(attrs) = attributes {
                std::fs::write(d.path().join(".gitattributes"), attrs).unwrap();
                git(d.path(), &["add", "."]);
                git(d.path(), &["commit", "-qm", "attributes"]);
            }
            git(d.path(), &["config", "core.autocrlf", "true"]);
            std::fs::write(d.path().join("a.txt"), "one\r\ntwo\r\n").unwrap();
            let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
            if attributes.is_some_and(|a| a.contains("-text")) {
                assert_eq!(c.files.len(), 1);
            } else {
                assert!(!c.partial);
                assert!(
                    c.files.is_empty(),
                    "{:?}",
                    c.files.iter().map(|f| &f.path).collect::<Vec<_>>()
                );
            }
        }
        let d = init();
        let text = "x\n".repeat(INPUT_LIMIT / 2 + 1);
        std::fs::write(d.path().join("large.txt"), &text).unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "large"]);
        git(d.path(), &["config", "core.autocrlf", "true"]);
        std::fs::write(d.path().join("large.txt"), text.replace('\n', "\r\n")).unwrap();
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!c.partial);
        assert!(c.files.is_empty());
    }
    #[test]
    fn sparse_index_files_preserve_clean_and_staged_content() {
        let d = init();
        git(d.path(), &["update-index", "--skip-worktree", "a.txt"]);
        std::fs::remove_file(d.path().join("a.txt")).unwrap();
        let c = complete_uncommitted_capture(d.path(), "sparse clean checkout");
        assert!(c.files.is_empty());
        let repo = Repository::open(d.path()).unwrap();
        let id = repo.blob(b"staged\n").unwrap();
        git(
            d.path(),
            &["update-index", "--cacheinfo", &format!("100644,{id},a.txt")],
        );
        git(d.path(), &["update-index", "--skip-worktree", "a.txt"]);
        let c = complete_uncommitted_capture(d.path(), "sparse staged content");
        assert_eq!(c.files.len(), 1);
        assert!(c.patches.values().any(|p| p.contains("+staged")));
    }
    #[test]
    fn staged_executable_modes_are_taken_from_index_when_filemode_is_untrusted() {
        let d = init();
        git(d.path(), &["config", "core.filemode", "false"]);
        git(d.path(), &["update-index", "--chmod=+x", "a.txt"]);
        let c = complete_uncommitted_capture(d.path(), "staged executable mode");
        assert_eq!(c.files.len(), 1);
        assert!(c.patches.values().any(|p| p.contains("new mode 100755")));
        std::fs::write(d.path().join("new.txt"), "new\n").unwrap();
        git(d.path(), &["add", "new.txt"]);
        git(d.path(), &["update-index", "--chmod=+x", "new.txt"]);
        let c = complete_uncommitted_capture(d.path(), "new staged executable");
        assert!(c
            .patches
            .values()
            .any(|p| p.contains("new file mode 100755")));
    }
    #[test]
    fn forced_text_normalization_cannot_hide_large_raw_equal_changes() {
        let d = init();
        git(d.path(), &["config", "core.autocrlf", "false"]);
        std::fs::write(d.path().join("large.txt"), "abc\r\n".repeat(230000)).unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "raw CRLF"]);
        std::fs::write(d.path().join(".gitattributes"), "*.txt text\n").unwrap();
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(
            c.partial,
            "captured paths: {:?}",
            c.files.iter().map(|f| &f.path).collect::<Vec<_>>()
        );
        assert!(c.files.iter().any(|f| f.path == "large.txt"));
    }
    #[cfg(unix)]
    #[test]
    fn git_control_fifo_gitattributes_fails_closed_without_hanging() {
        assert_git_control_fifo_fails_closed(
            ".gitattributes",
            "git_changes::tests::git_control_fifo_gitattributes_fails_closed_without_hanging",
        );
    }

    #[cfg(unix)]
    #[test]
    fn git_control_fifo_gitignore_fails_closed_without_hanging() {
        assert_git_control_fifo_fails_closed(
            ".gitignore",
            "git_changes::tests::git_control_fifo_gitignore_fails_closed_without_hanging",
        );
    }

    #[cfg(unix)]
    fn assert_git_control_fifo_fails_closed(name: &str, test_name: &str) {
        const CHILD: &str = "ORKWORKS_CONTROL_FIFO_TEST";
        if let Some(repo) = std::env::var_os(CHILD) {
            use std::ffi::CString;
            let repo = std::path::PathBuf::from(repo);
            let start = Instant::now();
            eprintln!("FIFO child: {name} setup started");
            let path = repo.join(name);
            let c = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: c is a valid NUL-terminated path in the owned fixture repo.
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
            eprintln!(
                "FIFO child: {name} capture started after {:?}",
                start.elapsed()
            );
            let outcome = capture(&repo, Comparison::Uncommitted, None);
            match &outcome {
                Err(error) => eprintln!(
                    "FIFO child: {name} capture finished after {:?}; err={error}",
                    start.elapsed()
                ),
                Ok(captured) => panic!(
                    "{name}: expected fail-closed error after {:?}, got Ok(partial={}, files={}, notice={:?})",
                    start.elapsed(),
                    captured.partial,
                    captured.files.len(),
                    captured.notice
                ),
            }
            std::fs::remove_file(path).unwrap();
            return;
        }
        // Each control file gets its own repo, child and unchanged 3-second
        // hang watchdog: another capture must not consume its budget. Prepare
        // the repo first so Git subprocess setup is not billed as a capture hang.
        let d = init();
        let log_dir = tempfile::tempdir().unwrap();
        let child_stderr_path = log_dir.path().join("fifo-child.stderr");
        let child_stderr = std::fs::File::create(&child_stderr_path).unwrap();
        let start = Instant::now();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test_name, "--nocapture"])
            .env(CHILD, d.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::from(child_stderr))
            .spawn()
            .unwrap();
        let deadline = start + Duration::from_secs(3);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                let diagnostics = std::fs::read_to_string(&child_stderr_path).unwrap_or_default();
                assert!(
                    status.success(),
                    "{name}: Git control FIFO child exited with {status} after {:?}; child diagnostics:\n{}",
                    start.elapsed(),
                    diagnostics.trim()
                );
                // libtest can exit successfully after matching zero tests.
                assert!(
                    diagnostics.contains(&format!("FIFO child: {name} capture finished after ")),
                    "{name}: Git control FIFO child did not report capture completion; child diagnostics:\n{}",
                    diagnostics.trim()
                );
                break;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                let diagnostics = std::fs::read_to_string(&child_stderr_path).unwrap_or_default();
                panic!(
                    "{name}: Git control FIFO fixture parent deadline exceeded after {:?}; child diagnostics:\n{}",
                    start.elapsed(),
                    diagnostics.trim()
                );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn index_attributes_survive_missing_worktree_control_and_large_auto_preserves_crlf() {
        let d = init();
        std::fs::write(d.path().join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "attrs"]);
        std::fs::write(d.path().join("a.txt"), "one\r\ntwo\r\n").unwrap();
        std::fs::remove_file(d.path().join(".gitattributes")).unwrap();
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert_eq!(c.files.len(), 1);
        assert_eq!(c.files[0].path, ".gitattributes");
        let d = init();
        std::fs::write(d.path().join("large.txt"), "abc\r\n".repeat(230000)).unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "raw"]);
        git(d.path(), &["config", "core.autocrlf", "true"]);
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!c.partial);
        assert!(c.files.is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn ignored_directories_are_skipped_before_reading_control_files() {
        use std::ffi::CString;
        let d = init();
        std::fs::write(d.path().join(".gitignore"), "ignored/\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "ignore"]);
        std::fs::create_dir(d.path().join("ignored")).unwrap();
        let path = CString::new(
            d.path()
                .join("ignored/.gitattributes")
                .as_os_str()
                .as_encoded_bytes(),
        )
        .unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let c = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        assert!(!c.partial);
        assert!(c.files.is_empty());
    }
    #[test]
    fn snapshots_reject_foreign_subjects_and_expired_handles() {
        let d = init();
        let mut a = capture(d.path(), Comparison::Uncommitted, None).unwrap();
        a.session_id = "one".into();
        let id = a.snapshot_id.clone();
        let mut store = CaptureStore::default();
        store.insert(a);
        assert!(store
            .find("two", &d.path().canonicalize().unwrap(), &id)
            .is_err());
        assert!(store
            .find("one", &d.path().canonicalize().unwrap(), &id)
            .is_ok());
        store.captures[0].created = Some(Instant::now() - Duration::from_secs(301));
        assert!(store
            .find("one", &d.path().canonicalize().unwrap(), &id)
            .is_err());
    }
    #[test]
    fn base_enumeration_prefers_main_and_rejects_revision_expressions() {
        let d = init();
        git(d.path(), &["checkout", "-qb", "feature"]);
        let b = bases(d.path()).unwrap();
        assert_eq!(b.default_ref.as_deref(), Some("refs/heads/main"));
        assert!(capture(d.path(), Comparison::Branch, Some("main~1")).is_err());
        git(d.path(), &["checkout", "--detach"]);
        assert!(capture(d.path(), Comparison::Branch, Some("refs/heads/main")).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn symlinks_are_link_text_and_special_files_are_never_opened() {
        use std::os::unix::fs::symlink;
        let d = init();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "MUST NOT APPEAR").unwrap();
        symlink(outside.path(), d.path().join("escape")).unwrap();
        let a = complete_uncommitted_capture(d.path(), "untracked directory symlink");
        assert!(a.files.iter().any(|f| f.path == "escape"));
        assert!(!a.patches.values().any(|p| p.contains("MUST NOT APPEAR")));
        assert!(safe_path(Path::new("../escape")).is_err());
        assert!(safe_path(Path::new(".git/config")).is_err());
    }

    #[test]
    fn single_commit_inspection_covers_ordinary_merge_root_empty_and_excludes_uncommitted() {
        let d = init();
        // Capture the main commit OID before branching so we can verify out-of-range rejection.
        let main_oid = Repository::open(d.path())
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();

        // Create an unrelated orphan branch with a single root commit so merging it
        // brings a real root commit (parent_count == 0) into the branch comparison.
        git(d.path(), &["checkout", "--orphan", "orphan-side"]);
        git(d.path(), &["rm", "-rfq", "."]);
        std::fs::write(d.path().join("orphan.txt"), "root-commit-content\n").unwrap();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "orphan root commit"]);
        let orphan_root_oid = Repository::open(d.path())
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();

        // Switch back to main and create feature branch.
        git(d.path(), &["checkout", "-q", "main"]);
        git(d.path(), &["checkout", "-qb", "feature"]);

        // Empty comparison: feature == main -> 0 commits.
        let empty = capture(d.path(), Comparison::Branch, Some("refs/heads/main")).unwrap();
        assert!(empty.commits.is_empty());
        assert!(!empty.commits_limited);
        assert!(empty.files.is_empty());

        // Commit 1 and Commit 2 both modify shared.txt.
        std::fs::write(d.path().join("shared.txt"), "line-from-commit-1\n").unwrap();
        git(d.path(), &["add", "shared.txt"]);
        git(d.path(), &["commit", "-qm", "first change to shared"]);
        let commit1_oid = Repository::open(d.path())
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();

        std::fs::write(
            d.path().join("shared.txt"),
            "line-from-commit-1\nline-from-commit-2\n",
        )
        .unwrap();
        git(d.path(), &["add", "shared.txt"]);
        git(d.path(), &["commit", "-qm", "second change to shared"]);
        let commit2_oid = Repository::open(d.path())
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();

        // Merge the unrelated orphan branch into feature so we have a merge commit + root commit.
        git(
            d.path(),
            &[
                "merge",
                "--no-ff",
                "--allow-unrelated-histories",
                "-qm",
                "merge orphan history",
                "orphan-side",
            ],
        );
        let merge_oid = Repository::open(d.path())
            .unwrap()
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .id()
            .to_string();

        // Add dirty uncommitted edits (staged, unstaged, untracked) — must NEVER appear in commit diffs.
        std::fs::write(d.path().join("shared.txt"), "DIRTY UNCOMMITTED EDIT\n").unwrap();
        std::fs::write(d.path().join("untracked-dirty.txt"), "DIRTY UNTRACKED\n").unwrap();

        // Full branch capture lists all 4 commits in topological reverse-chronological order.
        let branch = capture(d.path(), Comparison::Branch, Some("refs/heads/main")).unwrap();
        assert!(!branch.commits_limited);
        assert_eq!(branch.commits.len(), 4);
        assert_eq!(branch.commits[0].oid, merge_oid);
        assert_eq!(branch.commits[0].kind, CommitKind::Merge);
        assert_eq!(branch.commits[0].parent_count, 2);
        assert_eq!(
            branch.commits[0].baseline_oid.as_deref(),
            Some(commit2_oid.as_str())
        );

        // Ordinary Commit 1: only line-from-commit-1, no commit-2 or uncommitted edits.
        let c1 = capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&commit1_oid),
        )
        .unwrap();
        assert_eq!(c1.commit_oid.as_deref(), Some(commit1_oid.as_str()));
        assert_eq!(c1.commit_kind, Some(CommitKind::Ordinary));
        assert_eq!(c1.commit_parent_count, Some(1));
        assert_eq!(c1.baseline_oid.as_deref(), Some(main_oid.as_str()));
        assert_eq!(c1.files.len(), 1);
        assert_eq!(c1.files[0].path, "shared.txt");
        let c1_patch = &c1.patches[&c1.files[0].id];
        assert!(c1_patch.contains("+line-from-commit-1"));
        assert!(!c1_patch.contains("line-from-commit-2"));
        assert!(!c1_patch.contains("DIRTY"));

        // Ordinary Commit 2: parent is commit1, adds only line-from-commit-2, excludes uncommitted edits.
        let c2 = capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&commit2_oid),
        )
        .unwrap();
        assert_eq!(c2.commit_oid.as_deref(), Some(commit2_oid.as_str()));
        assert_eq!(c2.commit_kind, Some(CommitKind::Ordinary));
        assert_eq!(c2.baseline_oid.as_deref(), Some(commit1_oid.as_str()));
        assert_eq!(c2.files.len(), 1);
        assert_eq!(c2.files[0].path, "shared.txt");
        let c2_patch = &c2.patches[&c2.files[0].id];
        assert!(c2_patch.contains("+line-from-commit-2"));
        assert!(!c2_patch.contains("DIRTY"));

        // Merge commit: first-parent diff (commit2 -> merge) brings in orphan.txt only.
        let cm = capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&merge_oid),
        )
        .unwrap();
        assert_eq!(cm.commit_kind, Some(CommitKind::Merge));
        assert_eq!(cm.commit_parent_count, Some(2));
        assert_eq!(cm.baseline_oid.as_deref(), Some(commit2_oid.as_str()));
        assert_eq!(cm.files.len(), 1);
        assert_eq!(cm.files[0].path, "orphan.txt");
        assert!(cm.patches[&cm.files[0].id].contains("+root-commit-content"));

        // Root commit: empty-tree baseline (baseline_oid == None) -> orphan.txt.
        let cr = capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&orphan_root_oid),
        )
        .unwrap();
        assert_eq!(cr.commit_kind, Some(CommitKind::Root));
        assert_eq!(cr.commit_parent_count, Some(0));
        assert_eq!(cr.baseline_oid, None);
        assert_eq!(cr.files.len(), 1);
        assert_eq!(cr.files[0].path, "orphan.txt");
        assert!(cr.patches[&cr.files[0].id].contains("+root-commit-content"));

        // Security & validation: reject out-of-range main commit, non-hex revisions, and uncommitted+commitOid.
        assert!(capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&main_oid),
        )
        .is_err());
        assert!(capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some("HEAD~1"),
        )
        .is_err());
        assert!(
            capture_commit(d.path(), Comparison::Uncommitted, None, Some(&commit1_oid)).is_err()
        );

        // Switching branches invalidates the previous branch's commit OID.
        git(d.path(), &["checkout", "-qf", "main"]);
        assert!(capture_commit(
            d.path(),
            Comparison::Branch,
            Some("refs/heads/main"),
            Some(&commit1_oid),
        )
        .is_err());
    }

    #[test]
    fn aged_budget_classifies_tree_walk_and_worktree_walk_stages_distinctly() {
        let d = init();
        std::fs::write(d.path().join("a.txt"), "changed\n").unwrap();
        let aged = Instant::now()
            .checked_sub(Duration::from_secs(6))
            .expect("system monotonic clock must exceed 6 seconds");

        // Pre-aged start fails inside tree_files with typed TreeWalkTimeBudget,
        // reproducing the sparse-index traversal-budget error signature.
        let (tree_result, tree_diag) =
            capture_commit_with_start(d.path(), Comparison::Uncommitted, None, None, aged);
        assert_eq!(
            tree_result.err().as_deref(),
            Some("Repository exceeds inspection traversal budget.")
        );
        assert_eq!(tree_diag.failure_stage, Some(CaptureStage::TreeFiles));
        assert_eq!(
            tree_diag.failure_reason,
            Some(BudgetReason::TreeWalkTimeBudget)
        );
        assert!(tree_diag
            .stages
            .iter()
            .any(|(stage, _)| *stage == CaptureStage::Open));
        assert!(tree_diag
            .stages
            .iter()
            .any(|(stage, _)| *stage == CaptureStage::TreeFiles));

        // When tree_files succeeds on time and the 5-second budget expires before
        // worktree traversal visits entries, inspect_uncommitted returns a partial
        // capture with zero files and typed WalkTimeBudget — reproducing the zero-file
        // symptom recorded across the other three Git-change fixtures.
        let repo = open(d.path()).unwrap();
        let worktree = repo.workdir().unwrap().canonicalize().unwrap();
        let (_, head_tree) = resolve_head(&repo).unwrap();
        let mut walk_diag = CaptureDiagnostics::default();
        let old = tree_files(&repo, head_tree.as_ref(), Instant::now(), &mut walk_diag).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let scratch = Repository::init(temp.path()).unwrap();
        mirror_control_inputs(&repo, &scratch, &worktree, &repo.config().unwrap()).unwrap();
        let sets = CaptureSets::new(
            &repo,
            &scratch,
            &worktree,
            Comparison::Uncommitted,
            aged,
            old,
        )
        .unwrap();
        let mut staging = Staging::new(&sets).unwrap();
        inspect_uncommitted(&sets, &mut staging, &temp).unwrap();
        let (files, _) = render_changes(&mut staging).unwrap();
        assert!(staging.partial);
        assert!(files.is_empty());
        assert_eq!(staging.partial_reasons, vec![BudgetReason::WalkTimeBudget]);
    }

    #[test]
    fn render_and_budget_limits_record_typed_partial_reasons() {
        let d = init();
        std::fs::write(d.path().join("a.txt"), "changed\n").unwrap();
        let repo = open(d.path()).unwrap();
        let worktree = repo.workdir().unwrap().canonicalize().unwrap();
        let (_, head_tree) = resolve_head(&repo).unwrap();
        let mut diag = CaptureDiagnostics::default();
        let old = tree_files(&repo, head_tree.as_ref(), Instant::now(), &mut diag).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let scratch = Repository::init(temp.path()).unwrap();
        mirror_control_inputs(&repo, &scratch, &worktree, &repo.config().unwrap()).unwrap();
        let mut sets = CaptureSets::new(
            &repo,
            &scratch,
            &worktree,
            Comparison::Uncommitted,
            Instant::now(),
            old,
        )
        .unwrap();
        let mut staging = Staging::new(&sets).unwrap();
        inspect_uncommitted(&sets, &mut staging, &temp).unwrap();
        assert!(!staging.partial);
        // Age only the render stage to verify RenderTimeBudget classification.
        let aged = Instant::now()
            .checked_sub(Duration::from_secs(6))
            .expect("system monotonic clock must exceed 6 seconds");
        let Staging {
            before,
            after,
            total,
            visited,
            ..
        } = staging;
        sets.start = aged;
        let mut render_staging = Staging {
            sets: &sets,
            before,
            after,
            total,
            partial: false,
            notices: Vec::new(),
            visited,
            partial_reasons: Vec::new(),
            failure_reason: None,
        };
        let (files, _) = render_changes(&mut render_staging).unwrap();
        assert!(render_staging.partial);
        assert!(files.is_empty());
        assert_eq!(
            render_staging.partial_reasons,
            vec![BudgetReason::RenderTimeBudget]
        );

        // Input-byte budget and patch-display budget carry distinct typed reasons.
        let d_bin = init();
        for i in 0..6 {
            std::fs::write(d_bin.path().join(format!("{i}.bin")), vec![0; 900_000]).unwrap();
        }
        git(d_bin.path(), &["add", "."]);
        git(d_bin.path(), &["commit", "-qm", "binary baseline"]);
        for i in 0..6 {
            std::fs::remove_file(d_bin.path().join(format!("{i}.bin"))).unwrap();
        }
        let bin_cap = capture(d_bin.path(), Comparison::Uncommitted, None).unwrap();
        assert!(bin_cap.partial);
        assert!(bin_cap
            .diagnostics
            .partial_reasons
            .contains(&BudgetReason::CompareInputBytesLimit));

        let d_patch = init();
        git(d_patch.path(), &["config", "core.symlinks", "false"]);
        stage_file_mode(d_patch.path(), "100644", "old\n".repeat(28_000).as_bytes());
        git(d_patch.path(), &["commit", "-qm", "large text baseline"]);
        stage_file_mode(d_patch.path(), "120000", "new\n".repeat(28_000).as_bytes());
        let patch_cap = capture(d_patch.path(), Comparison::Uncommitted, None).unwrap();
        assert!(patch_cap.partial);
        assert!(patch_cap
            .diagnostics
            .partial_reasons
            .contains(&BudgetReason::PatchDisplayBudget));
    }
}
