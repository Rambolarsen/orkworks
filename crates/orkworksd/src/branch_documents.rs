//! Branch-scoped document identity and bounded, read-only discovery.
use crate::metadata::{PlanReference, PlanSource};
use git2::{Oid, Repository};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

const ROOTS: [&str; 3] = ["docs/superpowers/specs", "docs/superpowers/plans", "specs"];
const ENTRY_LIMIT: usize = 10_000;
const DOCUMENT_LIMIT: usize = 500;
const TEXT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DocumentKind {
    Design,
    Implementation,
}
impl DocumentKind {
    pub(crate) const ALL: [Self; 2] = [Self::Design, Self::Implementation];
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Identity {
    pub common_dir: String,
    pub branch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Document {
    pub kind: DocumentKind,
    pub reference: PlanReference,
    pub title: String,
    pub establishing_head: Option<String>,
    pub pinned: bool,
    pub observed_at: String,
    #[serde(default)]
    pub content_hash: String,
}

impl Document {
    pub(crate) fn selection_id(&self, branch: Option<&Identity>) -> String {
        let encoded = serde_json::to_vec(&(
            branch,
            &self.reference.worktree_root,
            &self.reference.relative_path,
            &self.content_hash,
        ))
        .unwrap_or_default();
        hex::encode(Sha256::digest(encoded))
    }
    pub(crate) fn current_selection_id(&self, branch: Option<&Identity>) -> String {
        let mut current = self.clone();
        if let Some(content) = self
            .reference
            .worktree_root
            .as_deref()
            .and_then(|root| read_document(Path::new(root), &self.reference.relative_path).ok())
        {
            current.content_hash = content_hash(&content);
        }
        current.selection_id(branch)
    }
}

pub(crate) fn content_hash(content: &str) -> String {
    hex::encode(Sha256::digest(content.replace("\r\n", "\n").as_bytes()))
}

#[derive(Clone, Debug)]
pub(crate) struct Scan {
    pub identity: Identity,
    pub documents: Vec<Document>,
    pub notice: Option<String>,
    pub generation: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub kind: DocumentKind,
    pub available: bool,
    pub title: Option<String>,
    pub file_name: Option<String>,
    pub source: Option<PlanSource>,
    pub pinned: bool,
    pub selection_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Projection {
    pub branch: Option<String>,
    pub shared_sessions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_id: Option<String>,
    pub steps: Vec<Step>,
    pub notice: Option<String>,
}

pub(crate) fn validate_document(id: &Identity, doc: &Document) -> Result<(), String> {
    let root = doc
        .reference
        .worktree_root
        .as_deref()
        .ok_or("Document anchor unavailable.")?;
    if identity(Path::new(root))? != *id {
        return Err("Document belongs to another branch.".into());
    }
    if !doc.pinned {
        if let Some(head) = &doc.establishing_head {
            let repo = Repository::open(root).map_err(|e| e.to_string())?;
            let old = Oid::from_str(head).map_err(|_| "Invalid document history.")?;
            let now = repo
                .head()
                .ok()
                .and_then(|h| h.target())
                .ok_or("Branch history unavailable.")?;
            if now != old && !repo.graph_descendant_of(now, old).unwrap_or(false) {
                return Err("Document history changed; rediscovery required.".into());
            }
        }
    }
    let content = read_document(Path::new(root), &doc.reference.relative_path)?;
    if !doc.pinned && !doc.content_hash.is_empty() && doc.content_hash != content_hash(&content) {
        return Err("Document content no longer matches its establishing evidence.".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn resolve(
    store: &crate::branch_documents_store::Store,
    root: &Path,
    fresh: bool,
) -> Result<(Identity, Vec<Document>, Option<String>), String> {
    resolve_from_scan(store, root, store.scan(root, fresh))
}

pub(crate) fn resolve_from_scan(
    store: &crate::branch_documents_store::Store,
    root: &Path,
    scan: Result<Scan, String>,
) -> Result<(Identity, Vec<Document>, Option<String>), String> {
    let id = identity(root)?;
    let (documents, notice) = match scan {
        Ok(scan) => {
            if scan.identity != id {
                return Err("Branch changed during document inspection.".into());
            }
            (store.reconcile(&scan)?, scan.notice)
        }
        Err(error) => (store.load(&id)?, Some(error)),
    };
    let documents = documents
        .into_iter()
        .filter(|doc| doc.pinned || validate_document(&id, doc).is_ok())
        .collect();
    Ok((id, documents, notice))
}

#[cfg(test)]
fn projection(store: &crate::branch_documents_store::Store, root: &Path) -> Projection {
    projection_from_resolved(
        store,
        resolve_from_scan(store, root, store.scan(root, false)),
    )
}

pub(crate) fn unavailable_projection(notice: String) -> Projection {
    Projection {
        branch: None,
        shared_sessions: 1,
        recovery_id: None,
        steps: DocumentKind::ALL
            .into_iter()
            .map(|kind| Step {
                kind,
                available: false,
                title: None,
                file_name: None,
                source: None,
                pinned: false,
                selection_id: None,
            })
            .collect(),
        notice: Some(notice),
    }
}

/// Prepared outside the input fence; no paths or raw record bytes are exposed.
pub(crate) fn recovery_projection(
    store: &crate::branch_documents_store::Store,
    root: &Path,
    error: String,
) -> Projection {
    let mut projection = unavailable_projection(error);
    if let Ok(id) = identity(root) {
        projection.branch = Some(id.branch.trim_start_matches("refs/heads/").into());
        projection.recovery_id = store.recovery_id(root);
        projection.notice = Some(if projection.recovery_id.is_some() {
            "Saved document choices could not be read by this app. A newer app may support them. Reset saved document choices to restore discovery; the previous record will be preserved.".into()
        } else {
            "Saved document choices are unavailable and could not be preserved safely. Check storage access and size, then try again.".into()
        });
    }
    projection
}

pub(crate) struct PreparedProjection {
    pub(crate) identity: Identity,
    pub(crate) projection: Projection,
    pub(crate) reconciliation: crate::branch_documents_store::PreparedReconciliation,
}

/// All Git and document reads happen before the caller enters the input fence.
pub(crate) fn prepare_projection(
    store: &crate::branch_documents_store::Store,
    root: &Path,
    scan: Result<Scan, String>,
) -> Result<PreparedProjection, String> {
    let id = match &scan {
        Ok(scan) => scan.identity.clone(),
        Err(_) => identity(root)?,
    };
    let reconciliation = store.prepare_reconciliation(&id, scan.as_ref().ok())?;
    let notice = match scan {
        Ok(scan) => scan.notice,
        Err(error) => Some(error),
    };
    let documents = reconciliation
        .documents
        .iter()
        .filter(|doc| doc.pinned || validate_document(&id, doc).is_ok())
        .cloned()
        .collect();
    let projection = projection_from_resolved(store, Ok((id.clone(), documents, notice)));
    Ok(PreparedProjection {
        identity: id,
        projection,
        reconciliation,
    })
}

fn projection_from_resolved(
    _store: &crate::branch_documents_store::Store,
    resolved: Result<(Identity, Vec<Document>, Option<String>), String>,
) -> Projection {
    #[cfg(test)]
    {
        let hook = _store.before_projection.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
    }
    let (id, documents, notice) = match resolved {
        Ok(result) => (Some(result.0), result.1, result.2),
        Err(error) => (None, Vec::new(), Some(error)),
    };
    let steps = DocumentKind::ALL
        .into_iter()
        .map(|kind| {
            let selected = documents.iter().find(|d| d.kind == kind);
            Step {
                kind,
                available: selected.is_some_and(|d| {
                    id.as_ref()
                        .is_some_and(|id| validate_document(id, d).is_ok())
                }),
                title: selected.map(|d| d.title.clone()),
                file_name: selected.and_then(|d| {
                    Path::new(&d.reference.relative_path)
                        .file_name()?
                        .to_str()
                        .map(str::to_owned)
                }),
                source: selected.map(|d| d.reference.source),
                pinned: selected.is_some_and(|d| d.pinned),
                selection_id: selected.map(|d| d.current_selection_id(id.as_ref())),
            }
        })
        .collect();
    Projection {
        branch: id.map(|id| id.branch.trim_start_matches("refs/heads/").into()),
        shared_sessions: 1,
        recovery_id: None,
        steps,
        notice,
    }
}

/// Bind fresh accepted reporting evidence to the reference's actual branch,
/// never to a session's launch directory or an unrelated sibling checkout.
pub(crate) fn publish(
    store: &crate::branch_documents_store::Store,
    reference: &PlanReference,
) -> Result<(), String> {
    if kind_for_path(&reference.relative_path).is_none() {
        return Ok(());
    }
    let root = Path::new(
        reference
            .worktree_root
            .as_deref()
            .ok_or("Document anchor unavailable.")?,
    );
    // Detached/non-Git legacy references retain their session-local behavior.
    let Ok(id) = identity(root) else {
        return Ok(());
    };
    let doc = document(
        root,
        &reference.relative_path,
        reference.source,
        reference.source == PlanSource::UserSelected,
    )?;
    store.report(&id, doc)
}

#[cfg(test)]
thread_local! {
    // Counts branch-document repository opens on this test's thread, excluding
    // independent content/base helpers and private scratch repositories.
    pub(crate) static REPOSITORY_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn open_repository(cwd: &Path) -> Result<Repository, git2::Error> {
    #[cfg(test)]
    REPOSITORY_OPENS.with(|count| count.set(count.get() + 1));
    Repository::discover(cwd)
}

pub(crate) fn identity(cwd: &Path) -> Result<Identity, String> {
    let repo = open_repository(cwd).map_err(|_| "Git worktree unavailable.")?;
    identity_in_repository(&repo)
}

pub(crate) fn identity_in_repository(repo: &Repository) -> Result<Identity, String> {
    if repo.is_bare() || repo.head_detached().unwrap_or(false) {
        return Err("No shared branch at detached HEAD.".into());
    }
    let branch = repo
        .find_reference("HEAD")
        .ok()
        .and_then(|r| r.symbolic_target().map(str::to_owned))
        .filter(|r| r.starts_with("refs/heads/"))
        .ok_or("Local branch unavailable.")?;
    let common =
        crate::session_location::canonical_git_path(repo.commondir()).map_err(str::to_owned)?;
    Ok(Identity {
        common_dir: common
            .to_str()
            .ok_or("Unsupported repository path.")?
            .into(),
        branch,
    })
}

pub(crate) fn kind_for_path(path: &str) -> Option<DocumentKind> {
    let path = Path::new(path);
    if crate::git_changes::safe_path(path).is_err()
        || path.to_str()?.chars().any(char::is_control)
        || !path.extension()?.eq_ignore_ascii_case("md")
    {
        return None;
    }
    if path.starts_with(ROOTS[1]) {
        Some(DocumentKind::Implementation)
    } else if path.starts_with(ROOTS[0]) || path.starts_with(ROOTS[2]) {
        Some(DocumentKind::Design)
    } else {
        None
    }
}
fn eligible(path: &Path) -> bool {
    path.to_str().and_then(kind_for_path).is_some()
        && !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            n.eq_ignore_ascii_case("readme.md") || n.eq_ignore_ascii_case("index.md")
        })
}

// Git's index stat cache avoids opening every inherited document just to
// discover that it is unchanged. A mismatched/unknown stat always gets read.
fn index_matches(root: &Path, path: &Path, index: &git2::Index, head: Option<Oid>) -> bool {
    let Some(entry) = index.get_path(path, 0) else {
        return false;
    };
    if Some(entry.id) != head || ![0o100644, 0o100755].contains(&entry.mode) {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(root.join(path)) else {
        return false;
    };
    if !meta.is_file() || meta.len() != u64::from(entry.file_size) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.mtime() == i64::from(entry.mtime.seconds())
            && meta.mtime_nsec() == i64::from(entry.mtime.nanoseconds())
            && meta.ctime() == i64::from(entry.ctime.seconds())
            && meta.ctime_nsec() == i64::from(entry.ctime.nanoseconds())
    }
    #[cfg(not(unix))]
    {
        let matches = |time: std::io::Result<SystemTime>, expected: git2::IndexTime| {
            time.ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .is_some_and(|t| {
                    t.as_secs() == expected.seconds() as u64
                        && t.subsec_nanos() == expected.nanoseconds()
                })
        };
        matches(meta.modified(), entry.mtime) && matches(meta.created(), entry.ctime)
    }
}

pub(crate) fn read_document(root: &Path, relative: &str) -> Result<String, String> {
    kind_for_path(relative).ok_or("Unsupported document path.")?;
    read_markdown(root, relative)
}

/// Shared safe access for branch documents and historical session-local paths.
pub(crate) fn read_markdown(root: &Path, relative: &str) -> Result<String, String> {
    crate::git_changes::safe_path(Path::new(relative)).map_err(|_| "Invalid document path.")?;
    if relative.chars().any(char::is_control)
        || !Path::new(relative)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        return Err("Unsupported Markdown path.".into());
    }
    if nested_or_unsafe_directory(
        root,
        Path::new(relative)
            .parent()
            .ok_or("Invalid document path.")?,
    ) {
        return Err("Document crosses a repository boundary.".into());
    }
    if let Ok(repo) = Repository::discover(root) {
        let index_path = repo.workdir().and_then(|workdir| {
            let workdir = workdir.canonicalize().ok()?;
            root.canonicalize()
                .ok()?
                .join(relative)
                .strip_prefix(workdir)
                .ok()
                .map(Path::to_path_buf)
        });
        if let Some(index_path) = index_path {
            let index = repo
                .index()
                .map_err(|_| "Git document index unavailable.")?;
            let config = repo
                .config()
                .map_err(|_| "Git document configuration unavailable.")?;
            let symlinks = match config.get_bool("core.symlinks") {
                Ok(value) => value,
                Err(error) if error.code() == git2::ErrorCode::NotFound => true,
                Err(_) => return Err("Git symlink policy unavailable.".into()),
            };
            if !symlinks
                && index
                    .get_path(&index_path, 0)
                    .is_some_and(|entry| entry.mode == 0o120000)
            {
                return Err("Document is a Git symlink.".into());
            }
            if index_path
                .ancestors()
                .skip(1)
                .filter(|path| !path.as_os_str().is_empty())
                .any(|path| {
                    index
                        .get_path(path, 0)
                        .is_some_and(|entry| entry.mode == 0o160000)
                })
            {
                return Err("Document crosses a submodule boundary.".into());
            }
        }
    }
    let bytes = crate::git_changes_fs::read_regular(root, Path::new(relative))
        .map_err(|_| "Document is unavailable or exceeds 1 MiB.")?;
    String::from_utf8(bytes).map_err(|_| "Document is not UTF-8.".into())
}

fn nested_or_unsafe_directory(root: &Path, relative: &Path) -> bool {
    let mut directory = root.to_path_buf();
    for component in relative.components() {
        directory.push(component);
        if !std::fs::symlink_metadata(&directory)
            .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
            || std::fs::symlink_metadata(directory.join(".git")).is_ok()
        {
            return true;
        }
    }
    false
}

pub(crate) fn document(
    root: &Path,
    relative: &str,
    source: PlanSource,
    pinned: bool,
) -> Result<Document, String> {
    let kind = kind_for_path(relative).ok_or("Unsupported document path.")?;
    let content = read_document(root, relative)?;
    let repo = Repository::discover(root).map_err(|_| "Repository unavailable.")?;
    Ok(from_content(
        root,
        relative,
        kind,
        source,
        pinned,
        repo.head().ok().and_then(|h| h.target()),
        &content,
    ))
}

fn from_content(
    root: &Path,
    relative: &str,
    kind: DocumentKind,
    source: PlanSource,
    pinned: bool,
    head: Option<Oid>,
    content: &str,
) -> Document {
    let title = content
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or_else(|| {
            Path::new(relative)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Document")
        })
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    Document {
        kind,
        title,
        reference: PlanReference {
            worktree_root: Some(root.to_string_lossy().into_owned()),
            relative_path: relative.into(),
            source,
        },
        establishing_head: head.map(|id| id.to_string()),
        pinned,
        observed_at: chrono::Utc::now().to_rfc3339(),
        content_hash: content_hash(content),
    }
}

struct Budget {
    start: Instant,
    entries: usize,
}
impl Budget {
    fn visit(&mut self) -> Result<(), String> {
        self.entries += 1;
        if self.entries > ENTRY_LIMIT || self.start.elapsed() > Duration::from_secs(5) {
            Err("Document discovery limit reached; latest documents unavailable.".into())
        } else {
            Ok(())
        }
    }
}

fn tree_documents(
    repo: &Repository,
    tree: Option<&git2::Tree<'_>>,
    budget: &mut Budget,
) -> Result<BTreeMap<String, Oid>, String> {
    fn walk(
        repo: &Repository,
        tree: &git2::Tree<'_>,
        prefix: &Path,
        out: &mut BTreeMap<String, Oid>,
        budget: &mut Budget,
    ) -> Result<(), String> {
        for entry in tree {
            budget.visit()?;
            let name = entry.name().ok_or("Unsupported document path.")?;
            let path = prefix.join(name);
            if entry.kind() == Some(git2::ObjectType::Tree) {
                walk(
                    repo,
                    &repo.find_tree(entry.id()).map_err(|e| e.to_string())?,
                    &path,
                    out,
                    budget,
                )?;
            } else if [0o100644, 0o100755].contains(&entry.filemode()) && eligible(&path) {
                // Inventory paths consume the entry budget, not branch candidate slots.
                out.insert(
                    path.to_str().ok_or("Unsupported document path.")?.into(),
                    entry.id(),
                );
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    if let Some(tree) = tree {
        for root in ROOTS {
            if let Ok(entry) = tree.get_path(Path::new(root)) {
                if entry.kind() == Some(git2::ObjectType::Tree) {
                    walk(
                        repo,
                        &repo.find_tree(entry.id()).map_err(|e| e.to_string())?,
                        Path::new(root),
                        &mut out,
                        budget,
                    )?;
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn discover(cwd: &Path) -> Result<Scan, String> {
    let repo = open_repository(cwd).map_err(|e| e.to_string())?;
    discover_in_repository(&repo)
}

/// Reuse setup inspection within this scan only. The final identity check below
/// deliberately opens fresh repository state before returning a result.
pub(crate) fn discover_in_repository(repo: &Repository) -> Result<Scan, String> {
    let identity = identity_in_repository(repo)?;
    let root = repo
        .workdir()
        .ok_or("No worktree.")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let head = repo.head().ok().and_then(|h| h.target());
    let mut budget = Budget {
        start: Instant::now(),
        entries: 0,
    };
    let head_tree = head
        .map(|id| repo.find_commit(id).and_then(|c| c.tree()))
        .transpose()
        .map_err(|e| e.to_string())?;
    let tracked = tree_documents(repo, head_tree.as_ref(), &mut budget)?;
    let mut notice = None;
    let mut committed = Vec::new();
    if let Some(head) = head {
        let mut candidate_limit_exceeded = false;
        let history = (|| -> Result<Vec<String>, String> {
            if repo.is_shallow() {
                return Err(
                    "Shallow branch history; committed document discovery unavailable.".into(),
                );
            }
            let bases = crate::git_changes::bases(&root)?;
            if bases.limited {
                return Err("Base branch inspection was incomplete.".into());
            }
            let base_ref = bases
                .default_ref
                .ok_or("No default base available for committed document discovery.")?;
            let base = repo
                .find_reference(&base_ref)
                .and_then(|r| r.peel_to_commit())
                .map_err(|e| e.to_string())?
                .id();
            let bases = repo
                .merge_bases(head, base)
                .map_err(|_| "Branch history unavailable; no common ancestor.")?;
            if bases.len() != 1 {
                return Err("Branch history has ambiguous merge bases.".into());
            }
            let stop = bases[0];
            let base_tree = repo
                .find_commit(stop)
                .and_then(|c| c.tree())
                .map_err(|e| e.to_string())?;
            let mut remaining = std::collections::BTreeSet::new();
            for path in tracked.keys() {
                budget.visit()?;
                let relative = Path::new(path);
                let entry = |tree: &git2::Tree<'_>| {
                    tree.get_path(relative).ok().map(|e| (e.id(), e.filemode()))
                };
                if entry(&base_tree) != head_tree.as_ref().and_then(entry) {
                    remaining.insert(path.clone());
                    if remaining.len() > DOCUMENT_LIMIT {
                        candidate_limit_exceeded = true;
                        return Err("Document discovery limit reached.".into());
                    }
                }
            }
            let mut out = Vec::new();
            let mut next = head;
            while next != stop && !remaining.is_empty() {
                budget.visit()?;
                let commit = repo.find_commit(next).map_err(|e| e.to_string())?;
                let current = commit.tree().map_err(|e| e.to_string())?;
                let parent = commit.parent(0).map_err(|_| "Branch history incomplete.")?;
                let previous = parent.tree().map_err(|e| e.to_string())?;
                let mut changed = Vec::new();
                for path in &remaining {
                    budget.visit()?;
                    let entry = |tree: &git2::Tree<'_>| {
                        tree.get_path(Path::new(path.as_str()))
                            .ok()
                            .map(|e| (e.id(), e.filemode()))
                    };
                    if entry(&current) != entry(&previous) {
                        changed.push(path.clone());
                    }
                }
                for path in changed {
                    remaining.remove(&path);
                    out.push(path);
                }
                next = parent.id();
            }
            Ok(out)
        })();
        match history {
            Ok(paths) => committed = paths,
            // A resource-limited scan cannot publish a partial dirty winner.
            Err(e) if candidate_limit_exceeded => return Err(e),
            Err(e) => notice = Some(e),
        }
    }
    // Only the private repository sees ignore controls; source controls are read
    // through anchored no-follow handles by the existing worktree walker.
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let scratch = Repository::init(temp.path()).map_err(|e| e.to_string())?;
    let excludes = temp.path().join("excludes");
    std::fs::write(&excludes, "").map_err(|e| e.to_string())?;
    scratch
        .config()
        .and_then(|mut c| c.set_str("core.excludesfile", excludes.to_str().unwrap_or("")))
        .map_err(|e| e.to_string())?;
    for (key, filename, default_name) in [
        ("core.excludesfile", "global-ignore", "ignore"),
        ("core.attributesfile", "global-attributes", "attributes"),
    ] {
        let configured = repo
            .config()
            .ok()
            .and_then(|c| c.get_path(key).ok())
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(std::path::PathBuf::from)
                    .or_else(|| dirs::home_dir().map(|home| home.join(".config")))
                    .map(|base| base.join("git").join(default_name))
            });
        let data = if let Some(path) = configured {
            crate::git_changes_fs::metadata_file(&if path.is_absolute() {
                path
            } else {
                root.join(path)
            })
            .map_err(|e| e.to_string())?
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        let path = temp.path().join(filename);
        std::fs::write(&path, data).map_err(|e| e.to_string())?;
        scratch
            .config()
            .and_then(|mut c| {
                c.set_str(
                    key,
                    path.to_str()
                        .ok_or_else(|| git2::Error::from_str("Unsupported control path"))?,
                )
            })
            .map_err(|e| e.to_string())?;
    }
    if let Some(data) = crate::git_changes_fs::metadata_file(&repo.commondir().join("info/exclude"))
        .map_err(|e| e.to_string())?
    {
        std::fs::write(scratch.path().join("info/exclude"), data).map_err(|e| e.to_string())?;
    }
    let index = repo.index().map_err(|e| e.to_string())?;
    let literal_symlinks = repo
        .config()
        .ok()
        .and_then(|c| c.get_bool("core.symlinks").ok())
        == Some(false);
    let indexed: std::collections::HashSet<_> = index
        .iter()
        .filter_map(|e| String::from_utf8(e.path).ok())
        .collect();
    let conflicted: std::collections::HashSet<_> = index
        .iter()
        .filter(|e| e.flags & 0x3000 != 0)
        .filter_map(|e| String::from_utf8(e.path).ok())
        .collect();
    let committed_paths: std::collections::HashSet<_> =
        committed.iter().map(String::as_str).collect();
    let mut candidate_count = committed_paths.len();
    let mut dirty = Vec::new();
    let mut available = HashMap::new();
    let bytes = std::cell::Cell::new(0usize);
    let entries = std::cell::Cell::new(budget.entries);
    let failure = std::cell::RefCell::new(None);
    let walked = crate::git_changes_fs::walk(
        &root,
        |entry| {
            if ![0o100644, 0o100755].contains(&entry.mode) || !eligible(&entry.path) {
                return true;
            }
            let Some(path) = entry.path.to_str() else {
                return true;
            };
            if conflicted.contains(path) {
                *failure.borrow_mut() =
                    Some("Document has unresolved Git conflicts; latest unavailable.".into());
                return false;
            }
            if !indexed.contains(path) && scratch.status_should_ignore(&entry.path).unwrap_or(true)
            {
                return true;
            }
            let data = match entry.content {
                Ok(Some(data)) => data,
                _ => {
                    *failure.borrow_mut() =
                        Some("Document unreadable or oversized; latest unavailable.".into());
                    return false;
                }
            };
            bytes.set(bytes.get() + data.len());
            if bytes.get() > TEXT_LIMIT {
                *failure.borrow_mut() = Some("Document discovery limit reached.".into());
                return false;
            }
            let id = Oid::hash_object(git2::ObjectType::Blob, &data).ok();
            let is_committed = committed_paths.contains(path);
            if tracked.get(path).copied() != id {
                if !is_committed {
                    candidate_count += 1;
                    if candidate_count > DOCUMENT_LIMIT {
                        *failure.borrow_mut() = Some("Document discovery limit reached.".into());
                        return false;
                    }
                }
                let modified = std::fs::symlink_metadata(root.join(path))
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                dirty.push((modified, path.to_owned()));
            } else if !is_committed {
                // Stale index stats can require a read even for unchanged inherited content.
                return true;
            }
            available.insert(path.to_owned(), data);
            true
        },
        |path, dir| {
            entries.set(entries.get() + 1);
            if entries.get() > ENTRY_LIMIT || budget.start.elapsed() > Duration::from_secs(5) {
                *failure.borrow_mut() = Some("Document discovery limit reached.".into());
                return false;
            }
            if dir {
                if index.get_path(path, 0).is_some_and(|e| e.mode == 0o160000)
                    || nested_or_unsafe_directory(&root, path)
                {
                    return false;
                }
                ROOTS
                    .iter()
                    .any(|r| Path::new(r).starts_with(path) || path.starts_with(r))
            } else {
                eligible(path)
                    && !(literal_symlinks
                        && index.get_path(path, 0).is_some_and(|e| e.mode == 0o120000))
                    && (path.to_str().is_some_and(|p| committed_paths.contains(p))
                        || !index_matches(
                            &root,
                            path,
                            &index,
                            path.to_str().and_then(|p| tracked.get(p).copied()),
                        ))
            }
        },
        |path, _| {
            let path = path.to_str().ok_or("Unsupported document path.")?;
            let indexed = index.get_path(Path::new(path), 0).map(|e| e.id);
            Ok((
                None,
                crate::git_changes_eol::policy(
                    &scratch,
                    &repo,
                    path,
                    indexed,
                    tracked.get(path).copied(),
                )?,
            ))
        },
        |prefix, attrs, ignore| {
            for (name, data) in [(".gitattributes", attrs), (".gitignore", ignore)] {
                if let Some(data) = data {
                    let path = temp.path().join(prefix).join(name);
                    std::fs::create_dir_all(path.parent().ok_or("Invalid control path.")?)
                        .map_err(|e| e.to_string())?;
                    std::fs::write(path, data).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        },
    );
    if let Err(e) = walked {
        *failure.borrow_mut() = Some(e.to_string());
    }
    if let Some(error) = failure.into_inner() {
        return Ok(Scan {
            identity,
            documents: Vec::new(),
            notice: Some(error),
            generation: None,
        });
    }
    dirty.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut documents = Vec::new();
    for (path, source) in dirty
        .into_iter()
        .map(|(_, p)| (p, PlanSource::GitWorktree))
        .chain(committed.into_iter().map(|p| (p, PlanSource::GitHistory)))
    {
        let Some(kind) = kind_for_path(&path) else {
            continue;
        };
        if documents.iter().any(|d: &Document| d.kind == kind) || !available.contains_key(&path) {
            continue;
        }
        let content = std::str::from_utf8(available.get(&path).ok_or("Document unavailable.")?)
            .map_err(|_| "Document is not UTF-8.")?;
        documents.push(from_content(
            &root, &path, kind, source, false, head, content,
        ));
    }
    documents.sort_by_key(|d| if d.kind == DocumentKind::Design { 0 } else { 1 });
    if identity != self::identity(&root)? || repo.head().ok().and_then(|h| h.target()) != head {
        return Err("Branch changed during document discovery; refresh.".into());
    }
    Ok(Scan {
        identity,
        documents,
        notice,
        generation: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    fn write(root: &Path, path: &str, content: &str) {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), content).unwrap();
    }
    fn commit(repo: &git2::Repository) {
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let parent = repo.head().ok().map(|h| h.peel_to_commit().unwrap());
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        repo.commit(
            Some("HEAD"),
            &sig,
            &sig,
            "change",
            &tree,
            &parent.iter().collect::<Vec<_>>(),
        )
        .unwrap();
    }
    fn fixture() -> (tempfile::TempDir, git2::Repository) {
        fixture_in_dir(tempfile::tempdir().unwrap())
    }

    fn fixture_in(parent: &Path) -> (tempfile::TempDir, git2::Repository) {
        fixture_in_dir(tempfile::tempdir_in(parent).unwrap())
    }

    fn fixture_in_dir(dir: tempfile::TempDir) -> (tempfile::TempDir, git2::Repository) {
        let repo = git2::Repository::init(dir.path()).unwrap();
        repo.set_head("refs/heads/main").unwrap();
        write(dir.path(), "specs/inherited.md", "# Inherited\n");
        commit(&repo);
        repo.branch(
            "task",
            &repo.head().unwrap().peel_to_commit().unwrap(),
            false,
        )
        .unwrap();
        repo.set_head("refs/heads/task").unwrap();
        (dir, repo)
    }

    #[test]
    fn branch_document_shallow_history_keeps_only_dirty_discovery() {
        let (dir, repo) = fixture();
        let base = repo.head().unwrap().target().unwrap();
        write(dir.path(), "specs/task.md", "# Committed\n");
        commit(&repo);
        fs::write(repo.path().join("shallow"), format!("{base}\n")).unwrap();
        assert!(repo.is_shallow());
        let scan = discover(dir.path()).unwrap();
        assert!(scan.documents.is_empty(), "{:?}", scan.documents);
        assert!(scan.notice.is_some());
        write(dir.path(), "specs/task.md", "# Dirty\n");
        let scan = discover(dir.path()).unwrap();
        assert_eq!(scan.documents.len(), 1);
        assert_eq!(scan.documents[0].title, "Dirty");
        assert_eq!(scan.documents[0].reference.source, PlanSource::GitWorktree);
    }

    #[test]
    fn branch_document_committed_mode_conversion_is_a_history_candidate() {
        let (dir, repo) = fixture();
        repo.config()
            .unwrap()
            .set_bool("core.symlinks", false)
            .unwrap();
        write(dir.path(), "specs/converted.md", "# Converted\n");
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("specs/converted.md")).unwrap();
        let mut entry = index.get_path(Path::new("specs/converted.md"), 0).unwrap();
        let blob = entry.id;
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        for mode in [0o120000, 0o100644] {
            entry.mode = mode;
            index.add(&entry).unwrap();
            index.write().unwrap();
            let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
            let parent = repo.head().unwrap().peel_to_commit().unwrap();
            let oid = repo
                .commit(Some("HEAD"), &sig, &sig, "mode", &tree, &[&parent])
                .unwrap();
            if mode == 0o120000 {
                repo.reference("refs/heads/main", oid, true, "base symlink")
                    .unwrap();
            }
        }
        assert_eq!(
            repo.head()
                .unwrap()
                .peel_to_tree()
                .unwrap()
                .get_path(Path::new("specs/converted.md"))
                .unwrap()
                .id(),
            blob
        );
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_none(), "{:?}", scan.notice);
        assert_eq!(scan.documents.len(), 1);
        assert_eq!(scan.documents[0].title, "Converted");
        assert_eq!(scan.documents[0].reference.source, PlanSource::GitHistory);
    }

    #[test]
    fn inherited_documents_do_not_consume_the_branch_candidate_limit() {
        let (dir, repo) = fixture();
        repo.set_head("refs/heads/main").unwrap();
        for n in 0..=DOCUMENT_LIMIT {
            write(
                dir.path(),
                &format!("specs/inherited-{n}.md"),
                "# Inherited\n",
            );
        }
        commit(&repo);
        let base = repo.head().unwrap().target().unwrap();
        repo.reference("refs/heads/task", base, true, "advance task")
            .unwrap();
        repo.set_head("refs/heads/task").unwrap();
        write(dir.path(), "specs/task.md", "# Task design\n");
        commit(&repo);
        write(
            dir.path(),
            "docs/superpowers/plans/task.md",
            "# Task plan\n",
        );

        // Both a clean index and stale stats for unchanged inherited content must
        // produce just the two branch-local candidates.
        for stale_stats in [false, true] {
            if stale_stats {
                for n in 0..=DOCUMENT_LIMIT {
                    fs::OpenOptions::new()
                        .write(true)
                        .open(dir.path().join(format!("specs/inherited-{n}.md")))
                        .unwrap()
                        .set_times(
                            fs::FileTimes::new()
                                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000)),
                        )
                        .unwrap();
                }
            }
            let scan = discover(dir.path()).unwrap();
            assert!(scan.notice.is_none(), "{:?}", scan.notice);
            assert_eq!(scan.documents.len(), 2);
            assert_eq!(
                Path::new(&scan.documents[0].reference.relative_path),
                Path::new("specs/task.md")
            );
            assert_eq!(scan.documents[0].reference.source, PlanSource::GitHistory);
            assert_eq!(
                Path::new(&scan.documents[1].reference.relative_path),
                Path::new("docs/superpowers/plans/task.md")
            );
            assert_eq!(scan.documents[1].reference.source, PlanSource::GitWorktree);
        }
    }

    #[test]
    fn candidate_limit_includes_distinct_dirty_and_committed_paths() {
        let (dir, repo) = fixture();
        for n in 0..DOCUMENT_LIMIT - 1 {
            write(dir.path(), &format!("specs/task-{n}.md"), "# Committed\n");
        }
        commit(&repo);
        // The same candidate may also be dirty but must only count once.
        write(
            dir.path(),
            "specs/task-0.md",
            "# Dirty committed document\n",
        );
        write(
            dir.path(),
            "docs/superpowers/plans/first.md",
            "# First plan\n",
        );
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_none(), "{:?}", scan.notice);
        assert_eq!(scan.documents.len(), 2);
        assert_eq!(scan.documents[0].title, "Dirty committed document");
        write(
            dir.path(),
            "docs/superpowers/plans/overflow.md",
            "# Another plan\n",
        );
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.as_deref().is_some_and(|n| n.contains("limit")));
        assert!(scan.documents.is_empty());
    }

    #[test]
    fn document_read_budgets_do_not_publish_partial_winners() {
        for (count, size) in [(1, 1024 * 1024 + 1), (5, 900 * 1024)] {
            let (dir, _) = fixture();
            let content = "# Document\n".to_owned() + &"x".repeat(size - 11);
            for n in 0..count {
                write(dir.path(), &format!("specs/large-{n}.md"), &content);
            }
            let scan = discover(dir.path()).unwrap();
            assert!(scan.notice.is_some(), "size={size}, count={count}");
            assert!(scan.documents.is_empty());
        }
    }

    #[test]
    fn branch_document_pin_survives_a_failed_discovery_scan() {
        let (dir, repo) = fixture();
        for n in 0..=DOCUMENT_LIMIT {
            write(dir.path(), &format!("specs/doc-{n}.md"), "# Document\n");
        }
        commit(&repo);
        write(
            dir.path(),
            "docs/superpowers/plans/dirty.md",
            "# Dirty plan\n",
        );
        let state = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(state.path());
        store
            .report(
                &identity(dir.path()).unwrap(),
                document(
                    dir.path(),
                    "specs/inherited.md",
                    PlanSource::UserSelected,
                    true,
                )
                .unwrap(),
            )
            .unwrap();
        let (_, documents, notice) = resolve(&store, dir.path(), true).unwrap();
        assert!(notice.is_some());
        assert_eq!(documents.len(), 1);
        assert!(documents[0].pinned);
    }

    #[test]
    fn branch_document_discovery_skips_nested_repositories_and_gitlinks() {
        let (dir, repo) = fixture();
        let nested = dir.path().join("specs/vendor");
        git2::Repository::init(&nested).unwrap();
        write(&nested, "nested.md", "# Another repository\n");
        let scan = discover(dir.path()).unwrap();
        assert!(scan.documents.is_empty());
        assert!(document(
            dir.path(),
            "specs/vendor/nested.md",
            PlanSource::UserSelected,
            true
        )
        .is_err());
        std::fs::remove_dir_all(nested.join(".git")).unwrap();
        let mut index = repo.index().unwrap();
        let mut entry = index.get_path(Path::new("specs/inherited.md"), 0).unwrap();
        entry.path = b"specs/vendor".to_vec();
        entry.mode = 0o160000;
        entry.id = repo.head().unwrap().target().unwrap();
        index.add(&entry).unwrap();
        index.write().unwrap();
        assert!(discover(dir.path()).unwrap().documents.is_empty());
        assert!(document(
            dir.path(),
            "specs/vendor/nested.md",
            PlanSource::UserSelected,
            true
        )
        .is_err());
    }

    #[test]
    fn branch_document_discovery_preserves_literal_symlink_checkout_semantics() {
        let (dir, repo) = fixture();
        write(dir.path(), "specs/link.md", "target.md");
        let oid = repo.blob(b"target.md").unwrap();
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        let mut entry = index.get_path(Path::new("specs/link.md"), 0).unwrap();
        entry.mode = 0o120000;
        entry.id = oid;
        index.add(&entry).unwrap();
        index.write().unwrap();
        repo.config()
            .unwrap()
            .set_bool("core.symlinks", false)
            .unwrap();
        assert!(discover(dir.path()).unwrap().documents.is_empty());
        assert!(document(dir.path(), "specs/link.md", PlanSource::UserSelected, true).is_err());
        entry.mode = 0o100644;
        index.add(&entry).unwrap();
        index.write().unwrap();
        assert_eq!(
            discover(dir.path()).unwrap().documents.len(),
            1,
            "staged regular-file conversions remain eligible"
        );
        assert!(document(dir.path(), "specs/link.md", PlanSource::UserSelected, true).is_ok());
    }

    #[test]
    fn branch_document_terminal_output_preserves_stronger_report_provenance() {
        let (dir, _) = fixture();
        let state = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(state.path());
        let id = identity(dir.path()).unwrap();
        let mut reported = document(
            dir.path(),
            "specs/inherited.md",
            PlanSource::AgentReported,
            false,
        )
        .unwrap();
        reported.observed_at = "strong report".into();
        store.report(&id, reported).unwrap();
        store
            .report(
                &id,
                document(
                    dir.path(),
                    "specs/inherited.md",
                    PlanSource::TerminalFallback,
                    false,
                )
                .unwrap(),
            )
            .unwrap();
        let selected = store.load(&id).unwrap();
        assert_eq!(selected[0].reference.source, PlanSource::AgentReported);
        assert_eq!(selected[0].observed_at, "strong report");
    }

    #[test]
    fn stale_branch_document_actions_cannot_clear_another_branchs_identical_pin() {
        let (dir, repo) = fixture();
        let state = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(state.path());
        let first = identity(dir.path()).unwrap();
        let doc = document(
            dir.path(),
            "specs/inherited.md",
            PlanSource::UserSelected,
            true,
        )
        .unwrap();
        store.report(&first, doc.clone()).unwrap();
        let stale_id = projection(&store, dir.path()).steps[0]
            .selection_id
            .clone()
            .unwrap();
        repo.branch(
            "second",
            &repo.head().unwrap().peel_to_commit().unwrap(),
            false,
        )
        .unwrap();
        repo.set_head("refs/heads/second").unwrap();
        let second = identity(dir.path()).unwrap();
        store.report(&second, doc).unwrap();
        assert!(store
            .use_latest(&second, DocumentKind::Design, Some(&stale_id))
            .is_err());
        assert!(store.load(&second).unwrap()[0].pinned);
    }

    #[test]
    fn recovers_both_committed_documents_without_attaching_inherited_specs() {
        let (dir, repo) = fixture();
        write(
            dir.path(),
            "docs/superpowers/specs/design.md",
            "# Task design\n",
        );
        write(
            dir.path(),
            "docs/superpowers/plans/plan.md",
            "# Task plan\n",
        );
        commit(&repo);
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_none(), "{:?}", scan.notice);
        assert_eq!(scan.documents[0].title, "Task design");
        assert_eq!(scan.documents[1].title, "Task plan");
        assert!(scan
            .documents
            .iter()
            .all(|d| Path::new(&d.reference.relative_path) != Path::new("specs/inherited.md")));
        assert_eq!(scan.identity.branch, "refs/heads/task");
    }

    #[test]
    fn dirty_documents_supersede_commits_and_ignore_indexes_and_ignored_files() {
        let (dir, repo) = fixture();
        write(dir.path(), "docs/superpowers/plans/old.md", "# Old plan\n");
        commit(&repo);
        write(
            dir.path(),
            ".gitignore",
            "docs/superpowers/plans/ignored.md\n",
        );
        write(
            dir.path(),
            "docs/superpowers/plans/new.md",
            "# Current plan\n",
        );
        write(
            dir.path(),
            "docs/superpowers/plans/ignored.md",
            "# Ignore me\n",
        );
        write(dir.path(), "specs/README.md", "# Not a spec\n");
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_none(), "{:?}", scan.notice);
        assert_eq!(scan.documents.len(), 1);
        assert_eq!(scan.documents[0].title, "Current plan");
        assert_eq!(scan.documents[0].kind, DocumentKind::Implementation);
    }

    #[test]
    fn latest_commit_order_handles_reused_branches_and_deleted_documents() {
        let (dir, repo) = fixture();
        write(dir.path(), "specs/first.md", "# First work\n");
        commit(&repo);
        write(dir.path(), "specs/second.md", "# Second work\n");
        commit(&repo);
        let scan = discover(dir.path()).unwrap();
        assert_eq!(scan.documents[0].title, "Second work");
        fs::remove_file(dir.path().join("specs/second.md")).unwrap();
        let scan = discover(dir.path()).unwrap();
        assert_eq!(scan.documents[0].title, "First work");
    }

    #[test]
    fn branch_identity_is_shared_with_subdirectories_but_not_other_repositories() {
        let (dir, _) = fixture();
        fs::create_dir(dir.path().join("child")).unwrap();
        let a = identity(dir.path()).unwrap();
        assert_eq!(a, identity(&dir.path().join("child")).unwrap());
        let (other, _) = fixture();
        assert_ne!(a, identity(other.path()).unwrap());
    }

    #[test]
    #[ignore = "manual before/after timing; operation counts are checked by normal regressions"]
    fn document_scan_repository_reuse_benchmark() {
        use std::io::Write;
        let (dir, repo) = fixture();
        let mut config = std::fs::OpenOptions::new()
            .append(true)
            .open(repo.path().join("config"))
            .unwrap();
        for n in 0..800 {
            writeln!(
                config,
                "[branch \"fixture-{n}\"]\n remote = origin\n merge = refs/heads/fixture-{n}"
            )
            .unwrap();
        }
        drop(config);
        let sibling = tempfile::tempdir().unwrap();
        let linked = sibling.path().join("linked");
        repo.worktree("linked", &linked, None).unwrap();
        for round in 0..5 {
            for (name, roots, fresh) in [
                ("shared-warm", vec![dir.path()], false),
                ("distinct-warm", vec![dir.path(), linked.as_path()], false),
                ("shared-forced", vec![dir.path()], true),
            ] {
                let storage = tempfile::tempdir().unwrap();
                let store = crate::branch_documents_store::Store::new(storage.path());
                // Warm caches before timing; forced scans intentionally bypass them.
                for root in &roots {
                    store.scan(root, false).unwrap();
                }
                REPOSITORY_OPENS.with(|count| count.set(0));
                let start = Instant::now();
                for n in 0..20 {
                    store.scan(roots[n % roots.len()], fresh).unwrap();
                }
                eprintln!(
                    "SCAN_BENCH round={round} case={name} calls=20 opens={} elapsed_us={}",
                    REPOSITORY_OPENS.with(|count| count.get()),
                    start.elapsed().as_micros()
                );
            }
        }
    }

    #[test]
    fn cached_document_scans_open_once_per_request_plus_fresh_discovery_validation() {
        let (dir, repo) = fixture();
        write(dir.path(), "specs/current.md", "# Current design\n");
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        REPOSITORY_OPENS.with(|count| count.set(0));
        let first = store.scan(dir.path(), false).unwrap();
        assert_eq!(first.documents[0].title, "Current design");
        assert_eq!(REPOSITORY_OPENS.with(|count| count.get()), 2);
        REPOSITORY_OPENS.with(|count| count.set(0));
        for _ in 0..20 {
            let scan = store.scan(dir.path(), false).unwrap();
            assert_eq!(scan.identity, first.identity);
        }
        assert_eq!(REPOSITORY_OPENS.with(|count| count.get()), 20);

        // A warm cache must still notice a branch change on its next request.
        repo.set_head("refs/heads/main").unwrap();
        REPOSITORY_OPENS.with(|count| count.set(0));
        let changed = store.scan(dir.path(), false).unwrap();
        assert_eq!(changed.identity.branch, "refs/heads/main");
        assert_eq!(REPOSITORY_OPENS.with(|count| count.get()), 2);
        repo.set_head_detached(repo.head().unwrap().target().unwrap())
            .unwrap();
        assert!(store.scan(dir.path(), false).is_err());
    }

    #[test]
    fn document_scan_repository_reuse_does_not_cross_worktree_requests() {
        let (dir, repo) = fixture();
        let sibling = tempfile::tempdir().unwrap();
        let path = sibling.path().join("linked");
        repo.worktree("linked", &path, None).unwrap();
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        REPOSITORY_OPENS.with(|count| count.set(0));
        let first = store.scan(dir.path(), false).unwrap();
        let second = store.scan(&path, false).unwrap();
        assert_ne!(first.identity.branch, second.identity.branch);
        assert_eq!(REPOSITORY_OPENS.with(|count| count.get()), 4);
        REPOSITORY_OPENS.with(|count| count.set(0));
        for _ in 0..10 {
            assert_eq!(
                store.scan(dir.path(), false).unwrap().identity,
                first.identity
            );
            assert_eq!(store.scan(&path, false).unwrap().identity, second.identity);
        }
        assert_eq!(REPOSITORY_OPENS.with(|count| count.get()), 20);
        std::fs::remove_dir_all(&path).unwrap();
        assert!(store.scan(&path, false).is_err());
    }

    #[test]
    fn cached_discovery_accepts_a_harness_cwd_below_the_worktree_root() {
        let (dir, _) = fixture();
        write(dir.path(), "specs/current.md", "# Current design\n");
        std::fs::create_dir_all(dir.path().join("crates/child")).unwrap();
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        let scan = store.scan(&dir.path().join("crates/child"), false).unwrap();
        assert_eq!(scan.documents[0].title, "Current design");
    }

    #[test]
    fn reverting_a_branch_spec_change_does_not_keep_its_automatic_association() {
        let (dir, repo) = fixture();
        write(dir.path(), "specs/inherited.md", "# Task changes\n");
        commit(&repo);
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        assert_eq!(
            resolve(&store, dir.path(), true).unwrap().1[0].title,
            "Task changes"
        );
        write(dir.path(), "specs/inherited.md", "# Inherited\n");
        commit(&repo);
        assert!(resolve(&store, dir.path(), true).unwrap().1.is_empty());
    }

    #[tokio::test]
    async fn second_terminal_signal_publishes_an_independent_slot_without_replacing_legacy_reference(
    ) {
        let Some(home) = crate::test_support::isolated_git_fixture::home(
            "branch_documents::tests::second_terminal_signal_publishes_an_independent_slot_without_replacing_legacy_reference",
            "orkworks-branch-doc-plan-",
            "branch_documents.rs",
        )
        .await
        else {
            return;
        };
        let (dir, _) = fixture_in(&home);
        write(dir.path(), "specs/current.md", "# Design\n");
        write(dir.path(), "docs/superpowers/plans/current.md", "# Plan\n");
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        let mut meta = crate::test_support::test_session_metadata(
            "terminal-docs",
            "Docs",
            dir.path().to_str().unwrap(),
            "running",
            "now",
            "now",
        );
        meta.cwd = dir.path().to_string_lossy().into_owned();
        state
            .workspace
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .metadata
            .write_session(&meta);
        let app = crate::session_application::SessionApplication::new(state.clone());
        assert!(app.persist_printed_plan_fallback_with_home(
            "terminal-docs",
            "specs/current.md",
            Some(&home),
        ));
        let _ = app.persist_printed_plan_fallback_with_home(
            "terminal-docs",
            "docs/superpowers/plans/current.md",
            Some(&home),
        );
        let ws = state.workspace.lock().unwrap();
        let store = &ws.as_ref().unwrap().metadata;
        let documents = store
            .branch_documents
            .load(&identity(dir.path()).unwrap())
            .unwrap();
        assert_eq!(documents.len(), 2);
        let legacy_plan = store
            .read_session("terminal-docs")
            .unwrap()
            .plan_path
            .unwrap();
        assert_eq!(
            Path::new(&legacy_plan.relative_path),
            Path::new("specs/current.md")
        );
    }

    #[test]
    fn a_scan_captured_before_a_new_report_cannot_restore_the_older_document() {
        let (dir, _) = fixture();
        write(dir.path(), "specs/old.md", "# Old design\n");
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        let stale = store.scan(dir.path(), true).unwrap();
        write(dir.path(), "specs/new.md", "# New design\n");
        store
            .report(
                &identity(dir.path()).unwrap(),
                document(
                    &dir.path().canonicalize().unwrap(),
                    "specs/new.md",
                    PlanSource::AgentReported,
                    false,
                )
                .unwrap(),
            )
            .unwrap();
        let documents = store.reconcile(&stale).unwrap();
        assert_eq!(documents[0].title, "New design");
    }

    #[test]
    fn session_projection_shares_both_slots_only_within_the_same_repository_branch() {
        let (dir, _) = fixture();
        write(dir.path(), "specs/current.md", "# Shared design\n");
        write(
            dir.path(),
            "docs/superpowers/plans/current.md",
            "# Shared plan\n",
        );
        let (other, _) = fixture();
        let state = crate::test_support::test_app_state_with_workspace(dir.path());
        use crate::session_archive::SessionState;
        let infos = [
            ("one", dir.path(), Some(SessionState::Active)),
            ("two", dir.path(), Some(SessionState::Closed)),
            ("archived", dir.path(), Some(SessionState::Archived)),
            ("unknown", dir.path(), None),
            ("other", other.path(), Some(SessionState::Closed)),
        ]
        .into_iter()
        .map(|(id, root, session_state)| {
            let mut meta = crate::test_support::test_session_metadata(
                id,
                id,
                root.to_str().unwrap(),
                "ended",
                "now",
                "now",
            );
            meta.cwd = root.to_string_lossy().into_owned();
            let mut info = crate::session_types::SessionInfo::baseline_from_metadata(&meta);
            info.organization.session_state = session_state;
            info
        })
        .collect();
        let projected =
            crate::session_projection::SessionProjection::new(state).enrich_workspace(infos);
        // Archived history can still read the shared documents without counting as a participant.
        for info in &projected[..4] {
            let docs = info.plan_documents.as_ref().unwrap();
            assert_eq!(docs.shared_sessions, 2);
            assert_eq!(docs.steps.len(), 2);
            assert!(docs.steps.iter().all(|step| step.available));
            assert_eq!(info.has_openable_plan, Some(true));
        }
        assert_eq!(
            projected[4]
                .plan_documents
                .as_ref()
                .unwrap()
                .shared_sessions,
            1
        );
    }

    #[test]
    fn clean_crlf_checkouts_do_not_promote_inherited_specs_to_current_work() {
        let (dir, repo) = fixture();
        repo.config()
            .unwrap()
            .set_bool("core.autocrlf", true)
            .unwrap();
        write(dir.path(), "specs/inherited.md", "# Inherited\r\n");
        let scan = discover(dir.path()).unwrap();
        assert!(scan.documents.is_empty(), "{:?}", scan.documents);
    }

    #[test]
    fn large_unchanged_inherited_history_does_not_hide_a_small_current_plan() {
        let (dir, repo) = fixture();
        repo.set_head("refs/heads/main").unwrap();
        for i in 0..16 {
            write(
                dir.path(),
                &format!("specs/old-{i}.md"),
                &"old\n".repeat(80_000),
            );
        }
        commit(&repo);
        let tip = repo.head().unwrap().target().unwrap();
        repo.find_reference("refs/heads/task")
            .unwrap()
            .set_target(tip, "test")
            .unwrap();
        repo.set_head("refs/heads/task").unwrap();
        write(
            dir.path(),
            "docs/superpowers/plans/current.md",
            "# Current plan\n",
        );
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_none(), "{:?}", scan.notice);
        assert_eq!(scan.documents.len(), 1);
        assert_eq!(scan.documents[0].title, "Current plan");
    }

    #[test]
    fn refreshing_the_same_path_updates_its_title_and_commit_evidence() {
        let (dir, repo) = fixture();
        write(dir.path(), "specs/current.md", "# Before\n");
        commit(&repo);
        let storage = tempfile::tempdir().unwrap();
        let store = crate::branch_documents_store::Store::new(storage.path());
        let (_, first, _) = resolve(&store, dir.path(), true).unwrap();
        assert_eq!(first[0].title, "Before");
        write(dir.path(), "specs/current.md", "# After\n");
        commit(&repo);
        let (_, second, _) = resolve(&store, dir.path(), true).unwrap();
        assert_eq!(second[0].title, "After");
        assert_ne!(first[0].establishing_head, second[0].establishing_head);
    }

    #[test]
    fn discovery_limits_do_not_publish_a_false_latest_document() {
        let (dir, _) = fixture();
        for i in 0..501 {
            write(dir.path(), &format!("specs/new-{i}.md"), "# Design\n");
        }
        let scan = discover(dir.path()).unwrap();
        assert!(scan.notice.is_some());
        assert!(scan.documents.is_empty());
    }

    #[test]
    fn unborn_branches_discover_documents_and_detached_heads_do_not_invent_branches() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        repo.set_head("refs/heads/task").unwrap();
        write(dir.path(), "specs/new.md", "# New design\n");
        let scan = discover(dir.path()).unwrap();
        assert_eq!(scan.documents[0].title, "New design");
        commit(&repo);
        repo.set_head_detached(repo.head().unwrap().target().unwrap())
            .unwrap();
        assert!(identity(dir.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn document_reads_reject_symlink_ancestors_leaves_and_fifos() {
        use std::os::unix::fs::symlink;
        let (dir, _) = fixture();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "foreign.md", "private");
        symlink(outside.path(), dir.path().join("specs/link")).unwrap();
        symlink(
            outside.path().join("foreign.md"),
            dir.path().join("specs/leaf.md"),
        )
        .unwrap();
        assert!(read_document(dir.path(), "specs/link/foreign.md").is_err());
        assert!(read_document(dir.path(), "specs/leaf.md").is_err());
        let fifo =
            std::ffi::CString::new(dir.path().join("specs/fifo.md").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert!(read_document(dir.path(), "specs/fifo.md").is_err());
        assert!(read_document(dir.path(), "specs/../inherited.md").is_err());
    }
}
