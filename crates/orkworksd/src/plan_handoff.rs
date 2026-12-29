use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use crate::metadata::PlanReference;

fn git_common_dir(path: &Path) -> Result<PathBuf, String> {
    let repo = git2::Repository::discover(path).map_err(|error| error.to_string())?;
    repository_common_dir(&repo)
}

fn repository_common_dir(repo: &git2::Repository) -> Result<PathBuf, String> {
    let git_dir = repo
        .path()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if repo.is_worktree() {
        let worktrees = git_dir.parent().ok_or("linked worktree has no parent")?;
        if worktrees
            .file_name()
            .is_some_and(|name| name == "worktrees")
        {
            return worktrees
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| "linked worktree has no common git directory".into());
        }
    }
    Ok(git_dir)
}

pub(crate) fn is_supported_plan_path(relative: &Path) -> bool {
    relative.starts_with("docs/superpowers/plans")
        || relative.starts_with("docs/superpowers/specs")
        || relative.starts_with("specs")
}

pub(crate) fn resolve_printed_plan_path(
    launch_root: &Path,
    printed_path: &str,
) -> Result<(PathBuf, String), String> {
    let home_dir = dirs::home_dir();
    resolve_printed_plan_path_with_home(launch_root, printed_path, home_dir.as_deref())
}

fn normalize_windows_drive_alias(path: &str) -> String {
    #[cfg(windows)]
    {
        let bytes = path.as_bytes();
        let is_drive_letter = bytes.get(1).is_some_and(|byte| byte.is_ascii_alphabetic());
        let has_drive_separator = matches!(bytes.get(3), Some(b'/') | Some(b'\\'));
        if bytes.first() == Some(&b'/')
            && is_drive_letter
            && bytes.get(2) == Some(&b':')
            && has_drive_separator
        {
            return path[1..].to_owned();
        }
    }
    path.to_owned()
}

/// Enumerates sibling checkouts of the repository containing `launch_root`:
/// every registered linked worktree plus the main checkout, each joined with
/// the relative printed path. Used only when a relative printed path misses
/// the session's launch root, so a path printed inside a worktree resolves
/// to the checkout that actually holds the file.
fn same_repository_worktree_candidates(launch_root: &Path, printed: &Path) -> Vec<PathBuf> {
    let Ok(repo) = git2::Repository::discover(launch_root) else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    if let Ok(worktrees) = repo.worktrees() {
        for index in 0..worktrees.len() {
            let Some(name) = worktrees.get(index) else {
                continue;
            };
            if let Ok(worktree) = repo.find_worktree(name) {
                candidates.push(worktree.path().join(printed));
            }
        }
    }
    // `repo.workdir()` is the launch root's own checkout: when the session
    // launched inside a linked worktree it is that worktree, not the main
    // checkout, so derive the main checkout from the common Git directory
    // instead. A relative path that exists only in the main checkout must
    // still resolve when the session launched in a worktree.
    let mut main_checkout = repo.workdir().map(Path::to_path_buf);
    if let Some(common_dir) = repo.commondir().parent() {
        main_checkout = Some(common_dir.to_path_buf());
    }
    if let Some(main) = main_checkout {
        if main != launch_root {
            candidates.push(main.join(printed));
        }
    }
    candidates
}

fn verify_plan_candidate(
    candidate: &Path,
    launch_root: &Path,
) -> Result<(PathBuf, String), String> {
    let candidate = candidate
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let candidate_repo = git_common_dir(&candidate)?;
    if candidate_repo != git_common_dir(launch_root)? {
        return Err("plan path is outside the session repository worktree family".into());
    }
    let root = git2::Repository::discover(&candidate)
        .map_err(|error| error.to_string())?
        .workdir()
        .ok_or("plan repository is bare")?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let relative = candidate
        .strip_prefix(&root)
        .map_err(|_| "plan path is outside its worktree".to_string())?;
    if !candidate.is_file()
        || !candidate
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        || !is_supported_plan_path(relative)
    {
        return Err("plan path is not a supported plan or specification".into());
    }
    Ok((
        root,
        relative
            .to_str()
            .ok_or("plan path is not valid UTF-8")?
            .to_owned(),
    ))
}

pub(crate) fn resolve_printed_plan_path_with_home(
    launch_root: &Path,
    printed_path: &str,
    home_dir: Option<&Path>,
) -> Result<(PathBuf, String), String> {
    if printed_path.chars().any(char::is_control) {
        return Err("plan path must not contain control characters".into());
    }
    let normalized_path = normalize_windows_drive_alias(printed_path);
    let printed = Path::new(&normalized_path);
    let launch_root = launch_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let mut candidates = Vec::new();
    if let Some(home_relative) = printed_path
        .strip_prefix("~/")
        .or_else(|| printed_path.strip_prefix("~\\"))
    {
        candidates.push(
            home_dir
                .ok_or("home directory is unavailable")?
                .join(home_relative),
        );
    } else if printed.is_absolute() {
        candidates.push(printed.to_path_buf());
    } else {
        if printed.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err("relative plan path must not escape launch worktree".into());
        }
        candidates.push(launch_root.join(printed));
        // A relative path printed from inside a linked worktree may only
        // exist there. Fall back to the repository's sibling checkouts,
        // keeping every candidate inside the same worktree family.
        candidates.extend(same_repository_worktree_candidates(&launch_root, printed));
    }
    let mut first_error: Option<String> = None;
    for candidate in &candidates {
        match verify_plan_candidate(candidate, &launch_root) {
            Ok(result) => return Ok(result),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| "plan path could not be resolved".into()))
}

/// Verbs that indicate a line is reporting a file the agent just wrote,
/// rather than merely mentioning or quoting an existing path (e.g. a `grep`
/// hit, an error message, or prose referencing someone else's plan).
const WRITE_SIGNALS: [&str; 13] = [
    "wrote", "write", "writes", "writing", "written", "created", "create", "creates", "creating",
    "added", "saved", "save", "saves",
];

/// Maximum token index at which a write-signal verb counts as the
/// "sentence-initial authorship report" shape: `Wrote <path>`,
/// `Created <path>`, `Plan written to <path>`, `Spec written and
/// committed: <path>` — the verb sits at the first or second token of
/// the line.
const WRITE_VERB_LINE_PREFIX: usize = 1;
/// Maximum gap between a sentence-initial write-signal verb and the path
/// token that follows it (e.g. the `and committed:` clause between
/// `written` and the path in `Spec written and committed: <path>`).
const WRITE_VERB_PROXIMITY: usize = 3;
/// Maximum gap allowed between a write-signal verb and the path when the
/// verb is *not* sentence-initial: the verb must sit immediately before
/// the path, so `A model writes <path>` still scores, while
/// `the spec writes <…long body…> <path>` does not. The verb must
/// *precede* the path (`vp < i`), not follow it: `<path> written` is
/// intentionally not treated as authorship, because `<path> written by
/// another agent` / `<path> written earlier` are real prose shapes that
/// symmetric adjacency would misattribute — the spec's "intentionally
/// favors missing the card over misattributing an unrelated document"
/// contract prefers the conservative direction.
const WRITE_VERB_ADJACENCY: usize = 1;

fn trim_plan_token(word: &str) -> &str {
    word.trim_matches(|ch: char| {
        matches!(
            ch,
            '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | '.' | ':'
        )
    })
}

fn is_supported_printed_plan_path(path: &str) -> bool {
    if path.starts_with("docs/superpowers/plans/")
        || path.starts_with("docs/superpowers/specs/")
        || path.starts_with("specs/")
    {
        return true;
    }

    let Some(home_relative) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) else {
        return false;
    };

    home_relative.contains("/docs/superpowers/plans/")
        || home_relative.contains("/docs/superpowers/specs/")
        || home_relative.starts_with("docs/superpowers/plans/")
        || home_relative.starts_with("docs/superpowers/specs/")
        || home_relative.contains("\\docs\\superpowers\\plans\\")
        || home_relative.contains("\\docs\\superpowers\\specs\\")
        || home_relative.starts_with("docs\\superpowers\\plans\\")
        || home_relative.starts_with("docs\\superpowers\\specs\\")
        || home_relative.contains("/specs/")
        || home_relative.starts_with("specs/")
        || home_relative.contains("\\specs\\")
        || home_relative.starts_with("specs\\")
}

/// Returns the first Markdown path printed by an agent that sits under one
/// of the narrow plan locations OrkWorks recognizes, on a line that
/// *reports* having written the file. A write-signal verb qualifies only
/// if it sits at the start of the line (within `WRITE_VERB_LINE_PREFIX`
/// tokens) and the path follows within `WRITE_VERB_PROXIMITY` tokens of it
/// — covering `Wrote <path>`, `Created <path>`, `Plan written to <path>`,
/// and `Spec written and committed: <path>` — or if the write-signal verb
/// sits immediately before the path anywhere on the line (within
/// `WRITE_VERB_ADJACENCY` tokens, verb preceding path), so a non-sentence-initial
/// authorship report like `A model writes <path>` still scores. A
/// write-signal verb anywhere else on the line — including a verb that
/// *follows* the path (`<path> written`) — is *not* treated as authorship, so prose that merely discusses
/// a plan path while its sentence also happens to contain
/// "writes"/"writing"/"saved" no longer attaches the path as
/// `source: terminal_fallback` authorship, honoring the spec's
/// "intentionally favors missing the card over misattributing an unrelated
/// document" contract. Validation against the actual workspace happens
/// before the value is persisted or served; this fallback also yields to
/// hook-reported `planPath` (ADR 0037/0038) and to user-approved
/// terminal-link selections.
pub(crate) fn printed_plan_path(output: &str) -> Option<String> {
    const MARKDOWN_SUFFIX: &str = ".md";

    output.lines().find_map(|line| {
        // Trimming a token preserves a slice of the original line, so a
        // matching suffix must occur in the line before tokenization.
        if !line.contains(MARKDOWN_SUFFIX) {
            return None;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // Pre-compute the token positions of write-signal verbs on this
        // line so the proximity / adjacency gates can scan the line once
        // and rank paths against authorship-shaped verbs, catching prose
        // (where the verb is far from the path) without re-tokenizing.
        let write_verb_positions: Vec<usize> = tokens
            .iter()
            .enumerate()
            .filter_map(|(i, tok)| {
                WRITE_SIGNALS
                    .contains(&trim_plan_token(tok).to_ascii_lowercase().as_str())
                    .then_some(i)
            })
            .collect();
        if write_verb_positions.is_empty() {
            return None;
        }
        tokens.iter().enumerate().find_map(|(i, word)| {
            let path = trim_plan_token(word);
            if Path::new(path).components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            }) {
                return None;
            }
            if !is_supported_printed_plan_path(path)
                || !path.ends_with(MARKDOWN_SUFFIX)
                || path.chars().any(char::is_control)
            {
                return None;
            }
            let verb_precedes_within_proximity = write_verb_positions.iter().any(|&vp| {
                vp <= WRITE_VERB_LINE_PREFIX && vp < i && i - vp <= WRITE_VERB_PROXIMITY
            });
            let verb_adjacent_to_path = write_verb_positions
                .iter()
                .any(|&vp| vp < i && i - vp <= WRITE_VERB_ADJACENCY);
            (verb_precedes_within_proximity || verb_adjacent_to_path).then_some(path.to_owned())
        })
    })
}

pub(crate) fn resolve_openable_plan(
    workspace_root: &Path,
    relative_path: &str,
) -> Result<PathBuf, String> {
    if relative_path.chars().any(char::is_control) {
        return Err("plan path must not contain control characters".into());
    }
    let relative = Path::new(relative_path);
    if relative.is_absolute() {
        return Err("plan path must be workspace-relative".into());
    }
    let workspace = workspace_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let candidate = workspace
        .join(relative)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !candidate.starts_with(&workspace)
        || !candidate.is_file()
        || !candidate
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    {
        return Err("plan path is not an openable workspace Markdown file".into());
    }
    Ok(candidate)
}

/// Resolves a persisted plan reference. New references retain the worktree
/// that produced the path; older string-only references deliberately retain
/// the historical workspace-root behavior.
pub(crate) fn resolve_openable_plan_reference(
    session_workspace_root: &Path,
    reference: &PlanReference,
) -> Result<PathBuf, String> {
    resolve_openable_plan_reference_using(
        session_workspace_root,
        reference,
        &mut discover_plan_repository,
    )
}

#[derive(Clone)]
struct PlanRepository {
    worktree_root: Option<PathBuf>,
    common_dir: PathBuf,
}

fn discover_plan_repository(path: &Path) -> Result<PlanRepository, String> {
    let repo = git2::Repository::discover(path).map_err(|error| error.to_string())?;
    Ok(PlanRepository {
        worktree_root: repo.workdir().map(Path::to_path_buf),
        common_dir: repository_common_dir(&repo)?,
    })
}

/// Request-local repository identity for availability projections only.
/// File candidates remain fresh, and actual opens use the uncached resolver.
#[derive(Default)]
pub(crate) struct PlanAvailabilityResolver {
    repositories: HashMap<PathBuf, Result<PlanRepository, String>>,
}

impl PlanAvailabilityResolver {
    pub(crate) fn resolve(
        &mut self,
        workspace: &Path,
        reference: &PlanReference,
    ) -> Result<PathBuf, String> {
        self.resolve_with(workspace, reference, discover_plan_repository)
    }

    fn resolve_with(
        &mut self,
        workspace: &Path,
        reference: &PlanReference,
        mut discover: impl FnMut(&Path) -> Result<PlanRepository, String>,
    ) -> Result<PathBuf, String> {
        resolve_openable_plan_reference_using(workspace, reference, &mut |path| {
            self.repositories
                .entry(path.to_path_buf())
                .or_insert_with(|| discover(path))
                .clone()
        })
    }
}

fn resolve_openable_plan_reference_using(
    session_workspace_root: &Path,
    reference: &PlanReference,
    repository: &mut impl FnMut(&Path) -> Result<PlanRepository, String>,
) -> Result<PathBuf, String> {
    let anchor = match reference.worktree_root.as_deref() {
        Some(root) => Path::new(root),
        None => return resolve_openable_plan(session_workspace_root, &reference.relative_path),
    };
    if reference.relative_path.chars().any(char::is_control) {
        return Err("plan path must not contain control characters".into());
    }
    let relative = Path::new(&reference.relative_path);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("plan path must be relative to its worktree".into());
    }

    let anchor = anchor.canonicalize().map_err(|error| error.to_string())?;
    let anchor_repo = repository(&anchor)?;
    let worktree_root = anchor_repo
        .worktree_root
        .ok_or("plan repository is bare")?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if anchor != worktree_root {
        return Err("plan worktree anchor is not a repository root".into());
    }
    if anchor_repo.common_dir != repository(session_workspace_root)?.common_dir {
        return Err("plan worktree is outside the session repository family".into());
    }

    let candidate = worktree_root
        .join(relative)
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !candidate.starts_with(&worktree_root)
        || !candidate.is_file()
        || !candidate
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        || !is_supported_plan_path(relative)
    {
        return Err("plan path is not an openable worktree Markdown file".into());
    }
    Ok(candidate)
}

pub(crate) fn normalize_reported_plan_path(
    workspace_root: &Path,
    reported_path: &str,
) -> Result<String, String> {
    if reported_path.chars().any(char::is_control) {
        return Err("plan path must not contain control characters".into());
    }
    let reported = Path::new(reported_path);
    // Reject lexical escape vectors on relative inputs. ParentDir, RootDir,
    // or drive Prefix components would let a relative hook input diverge
    // from the workspace anchor or escalate across drives before
    // canonicalization runs.
    if !reported.is_absolute() {
        for component in reported.components() {
            if matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            ) {
                return Err("relative plan path must not escape the workspace".into());
            }
        }
    }
    let workspace = workspace_root
        .canonicalize()
        .map_err(|error| error.to_string())?;
    // Anchor relative inputs against the canonical workspace so they do
    // not silently resolve against orkworksd's process CWD.
    let lexical_anchored = if reported.is_absolute() {
        reported.to_path_buf()
    } else {
        workspace.join(reported)
    };
    let candidate = lexical_anchored
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let relative = candidate
        .strip_prefix(&workspace)
        .map_err(|_| "plan path is outside the workspace".to_string())?;
    if !candidate.is_file()
        || !candidate
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        || !is_supported_plan_path(relative)
    {
        return Err("plan path is not a supported plan or specification".into());
    }
    // Reject in-workspace symlink pivots into an allowed root. For
    // absolute inputs, strip the lexical anchored path against the
    // uncanonical workspace_root (the syntactic path the workspace was
    // opened with) so legitimate symlinked workspace prefixes — such as
    // macOS `/var` -> `/private/var` — keep working. For relative
    // inputs, lexical_anchored is workspace-canonical.join(reported), so
    // strip against the canonicalized workspace. When the lexical strip
    // succeeds, the result must equal the canonical relative form; a
    // mismatch means a symlink crossed between roots and the session did
    // not directly author the recorded plan/spec.
    let lexical_relative = if reported.is_absolute() {
        lexical_anchored.strip_prefix(workspace_root).ok()
    } else {
        lexical_anchored.strip_prefix(&workspace).ok()
    };
    if let Some(lexical_relative) = lexical_relative {
        if lexical_relative != relative {
            return Err("plan path crosses a symlink into an allowed root".into());
        }
    }
    relative
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| "plan path is not valid UTF-8".into())
}

#[cfg(test)]
mod tests {
    use super::{
        normalize_reported_plan_path, normalize_windows_drive_alias, printed_plan_path,
        resolve_openable_plan, resolve_openable_plan_reference,
        resolve_printed_plan_path_with_home,
    };
    use crate::metadata::{PlanReference, PlanSource};
    use std::fs;
    use std::path::{Path, PathBuf};

    async fn availability_worktrees(test: &str) -> Option<(PathBuf, PathBuf, PathBuf)> {
        let home = isolated_plan_home(test).await?;
        let (main, linked) = linked_worktrees(&home);
        Some((
            home,
            main.canonicalize().unwrap(),
            linked.canonicalize().unwrap(),
        ))
    }

    fn linked_worktrees(base: &Path) -> (PathBuf, PathBuf) {
        let main = base.join("main");
        let linked = base.join("linked");
        fs::create_dir(&main).unwrap();
        run_git(&main, &["init", "-q"]);
        run_git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        run_git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "linked",
                linked.to_str().unwrap(),
            ],
        );
        (main, linked)
    }

    fn availability_reference(root: &Path, relative: &str) -> PlanReference {
        PlanReference {
            worktree_root: Some(root.display().to_string()),
            relative_path: relative.into(),
            source: PlanSource::AgentReported,
        }
    }

    #[tokio::test]
    async fn availability_reuses_repository_discovery_across_distinct_files() {
        let Some((_home, main, linked)) = availability_worktrees(
            "availability_reuses_repository_discovery_across_distinct_files",
        )
        .await
        else {
            return;
        };
        let mut resolver = super::PlanAvailabilityResolver::default();
        let mut discoveries = 0;
        for i in 0..20 {
            let anchor = if i % 2 == 0 { &main } else { &linked };
            let relative = format!("specs/plan-{i}.md");
            let file = anchor.join(&relative);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, "# Plan").unwrap();
            let reference = availability_reference(anchor, &relative);
            let resolved = resolver
                .resolve_with(&main, &reference, |path| {
                    discoveries += 1;
                    super::discover_plan_repository(path)
                })
                .unwrap();
            assert_eq!(resolved, file.canonicalize().unwrap());
        }
        assert_eq!(
            discoveries, 2,
            "discovery must follow distinct repository paths, not plan count"
        );
    }

    #[tokio::test]
    async fn availability_rechecks_files_and_next_request_repository_identity() {
        let Some((_home, main, linked)) = availability_worktrees(
            "availability_rechecks_files_and_next_request_repository_identity",
        )
        .await
        else {
            return;
        };
        fs::create_dir(linked.join("specs")).unwrap();
        let file = linked.join("specs/plan.md");
        fs::write(&file, "# Plan").unwrap();
        let reference = availability_reference(&linked, "specs/plan.md");
        let mut resolver = super::PlanAvailabilityResolver::default();
        assert!(resolver.resolve(&main, &reference).is_ok());
        fs::remove_file(&file).unwrap();
        assert!(
            resolver.resolve(&main, &reference).is_err(),
            "cached Git identity must not preserve a deleted file"
        );
        fs::write(&file, "# Recreated").unwrap();
        assert!(resolver.resolve(&main, &reference).is_ok());

        // Replace only this fixture's linked-worktree association with an
        // independent repository. Actual opens and the next request must reject it.
        fs::rename(linked.join(".git"), linked.join(".git.saved")).unwrap();
        git2::Repository::init(&linked).unwrap();
        assert!(resolve_openable_plan_reference(&main, &reference).is_err());
        assert!(super::PlanAvailabilityResolver::default()
            .resolve(&main, &reference)
            .is_err());
    }

    #[tokio::test]
    async fn availability_preserves_legacy_and_invalid_anchor_rules() {
        let Some((home, main, linked)) =
            availability_worktrees("availability_preserves_legacy_and_invalid_anchor_rules").await
        else {
            return;
        };
        fs::write(main.join("legacy.md"), "# Legacy").unwrap();
        let legacy: PlanReference = serde_json::from_str("\"legacy.md\"").unwrap();
        let mut resolver = super::PlanAvailabilityResolver::default();
        let resolved = resolver
            .resolve_with(&main, &legacy, |_| {
                panic!("legacy references must not require a Git repository lookup")
            })
            .unwrap();
        assert_eq!(resolved, main.join("legacy.md").canonicalize().unwrap());

        fs::create_dir(linked.join("specs")).unwrap();
        fs::write(linked.join("specs/plan.md"), "# Plan").unwrap();
        let nested = availability_reference(&linked.join("specs"), "plan.md");
        assert!(
            resolver.resolve(&main, &nested).is_err(),
            "an anchor must be the worktree root"
        );
        let foreign = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(foreign.path()).unwrap();
        fs::create_dir(foreign.path().join("specs")).unwrap();
        fs::write(foreign.path().join("specs/plan.md"), "# Foreign").unwrap();
        assert!(resolver
            .resolve(
                &main,
                &availability_reference(foreign.path(), "specs/plan.md")
            )
            .is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn availability_rejects_a_file_replaced_by_an_escaping_symlink() {
        let Some((home, main, _linked)) =
            availability_worktrees("availability_rejects_a_file_replaced_by_an_escaping_symlink")
                .await
        else {
            return;
        };
        fs::create_dir(main.join("specs")).unwrap();
        let file = main.join("specs/plan.md");
        fs::write(&file, "# Plan").unwrap();
        let reference = availability_reference(&main, "specs/plan.md");
        let mut resolver = super::PlanAvailabilityResolver::default();
        assert!(resolver.resolve(&main, &reference).is_ok());
        let outside = home.join("outside.md");
        fs::write(&outside, "# Outside").unwrap();
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(outside, file).unwrap();
        assert!(resolver.resolve(&main, &reference).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_only_one_leading_slash_from_a_windows_drive_alias() {
        assert_eq!(
            normalize_windows_drive_alias("/C:/repo/specs/plan.md"),
            "C:/repo/specs/plan.md"
        );
        assert_eq!(
            normalize_windows_drive_alias("/C:\\repo\\specs\\plan.md"),
            "C:\\repo\\specs\\plan.md"
        );
        assert_eq!(
            normalize_windows_drive_alias("//C:/repo/specs/plan.md"),
            "//C:/repo/specs/plan.md"
        );
        assert_eq!(
            normalize_windows_drive_alias("/1:/repo/specs/plan.md"),
            "/1:/repo/specs/plan.md"
        );
        assert_eq!(
            normalize_windows_drive_alias("/C:relative/specs/plan.md"),
            "/C:relative/specs/plan.md"
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn leaves_windows_drive_display_aliases_unchanged_on_non_windows() {
        assert_eq!(
            normalize_windows_drive_alias("/C:/repo/specs/plan.md"),
            "/C:/repo/specs/plan.md"
        );
    }

    #[test]
    fn accepts_workspace_relative_markdown_only() {
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join("docs")).unwrap();
        fs::write(workspace.path().join("docs/plan.MD"), "# plan").unwrap();
        fs::write(workspace.path().join("docs/notes.txt"), "notes").unwrap();

        assert!(resolve_openable_plan(workspace.path(), "docs/plan.MD").is_ok());
        assert!(resolve_openable_plan(
            workspace.path(),
            workspace.path().join("docs/plan.MD").to_str().unwrap()
        )
        .is_err());
        assert!(resolve_openable_plan(workspace.path(), "../outside.md").is_err());
        assert!(resolve_openable_plan(workspace.path(), "docs/missing.md").is_err());
        assert!(resolve_openable_plan(workspace.path(), "docs/notes.txt").is_err());
        assert!(resolve_openable_plan(workspace.path(), "docs").is_err());
        assert!(resolve_openable_plan(workspace.path(), "docs\nignored/plan.MD").is_err());
    }

    #[test]
    fn normalizes_a_hook_reported_absolute_plan_path() {
        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("session.md");
        fs::write(&plan, "# plan").unwrap();

        assert_eq!(
            Path::new(
                normalize_reported_plan_path(workspace.path(), plan.to_str().unwrap())
                    .unwrap()
                    .as_str()
            ),
            Path::new("docs/superpowers/plans/session.md")
        );
    }

    #[test]
    fn anchors_a_workspace_relative_hook_path_against_the_workspace_root() {
        const CHILD_ENV: &str = "ORKWORKS_TEST_PLAN_PATH_CWD_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            // CWD is process-wide. Keep the alternate CWD in a child so this
            // test cannot strand concurrent tests in a deleted TempDir.
            let sibling = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "plan_handoff::tests::anchors_a_workspace_relative_hook_path_against_the_workspace_root",
                    "--nocapture",
                ])
                .env(CHILD_ENV, "1")
                .current_dir(sibling.path())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "workspace-relative path child failed: {output:?}"
            );
            return;
        }
        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("relative.md");
        fs::write(&plan, "# plan").unwrap();

        // The parent starts this child outside the workspace. A CWD-anchored
        // resolve must fail while the workspace-relative resolve succeeds.
        assert!(!std::env::current_dir()
            .unwrap()
            .starts_with(workspace.path()));
        assert_eq!(
            Path::new(
                normalize_reported_plan_path(
                    workspace.path(),
                    "docs/superpowers/plans/relative.md"
                )
                .unwrap()
                .as_str()
            ),
            Path::new("docs/superpowers/plans/relative.md")
        );
    }

    #[test]
    fn rejects_a_relative_hook_path_with_parent_dir_components() {
        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("plan.md"), "# plan").unwrap();

        let outside = tempfile::tempdir().unwrap();
        let outside_plan = outside.path().join("outside.md");
        fs::write(&outside_plan, "# outside").unwrap();

        // Even if the canonicalized target lands inside the workspace,
        // lexical escape via `..` must be rejected up front.
        assert!(normalize_reported_plan_path(workspace.path(), "../outside.md").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_an_inbound_symlink_from_a_non_allowed_root_into_an_allowed_root() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().unwrap();
        let plan_dir = workspace.path().join("docs/superpowers/plans");
        fs::create_dir_all(&plan_dir).unwrap();
        let target = plan_dir.join("real.md");
        fs::write(&target, "# plan").unwrap();

        let notes_dir = workspace.path().join("notes");
        fs::create_dir_all(&notes_dir).unwrap();
        // A session edited `notes/current.md`, but the file is a symlink
        // into the allowed plan root; without the lexical check, the
        // canonical form would be recorded as if the session had authored
        // `docs/superpowers/plans/real.md` directly.
        symlink(&target, notes_dir.join("current.md")).unwrap();

        assert!(normalize_reported_plan_path(
            workspace.path(),
            notes_dir.join("current.md").to_str().unwrap()
        )
        .is_err());
    }

    #[test]
    fn finds_a_printed_plan_under_an_allowed_root() {
        assert_eq!(
            printed_plan_path("Plan written to `docs/superpowers/plans/session-review.md`."),
            Some("docs/superpowers/plans/session-review.md".into())
        );
        assert_eq!(
            printed_plan_path("Wrote docs/superpowers/plans/session-review.md"),
            Some("docs/superpowers/plans/session-review.md".into())
        );
        assert_eq!(
            printed_plan_path("Created specs/new-feature.md"),
            Some("specs/new-feature.md".into())
        );
        assert_eq!(
            printed_plan_path(
                "Spec written and committed: docs/superpowers/specs/2026-08-03-recorded-terminal-size-cue-design.md."
            ),
            Some("docs/superpowers/specs/2026-08-03-recorded-terminal-size-cue-design.md".into())
        );
    }

    #[test]
    fn finds_a_printed_plan_after_unrelated_terminal_lines() {
        let output = concat!(
            "Saved terminal.log\r\n",
            "Wrote specs/uppercase.MD\r\n",
            "Read specs/old.md\r\n",
            "Plan written to `specs/current.md`.\r\n",
            "Created specs/later.md",
        );

        assert_eq!(
            printed_plan_path(output).as_deref(),
            Some("specs/current.md")
        );
    }

    #[test]
    fn finds_a_printed_shell_home_plan_path() {
        assert_eq!(
            printed_plan_path(
                "Added ~/workspace/orkworks-windows-installer-smoke-test/docs/superpowers/specs/plan.md"
            ),
            Some(
                "~/workspace/orkworks-windows-installer-smoke-test/docs/superpowers/specs/plan.md"
                    .into()
            )
        );
        assert_eq!(
            printed_plan_path(
                r"Added ~\workspace\orkworks-windows-installer-smoke-test\docs\superpowers\specs\plan.md"
            ),
            Some(
                r"~\workspace\orkworks-windows-installer-smoke-test\docs\superpowers\specs\plan.md"
                    .into()
            )
        );
    }

    async fn isolated_plan_home(test: &str) -> Option<PathBuf> {
        crate::test_support::isolated_git_fixture::home(
            &format!("plan_handoff::tests::{test}"),
            "orkworks-plan-",
            "plan_handoff.rs",
        )
        .await
    }

    #[tokio::test]
    async fn resolves_relative_terminal_link_against_launch_worktree() {
        let Some(home) =
            isolated_plan_home("resolves_relative_terminal_link_against_launch_worktree").await
        else {
            return;
        };
        let workspace = home.join("workspace");
        git2::Repository::init(&workspace).unwrap();
        let plan_dir = workspace.join("specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("plan.md"), "# plan").unwrap();
        for printed in ["specs/plan.md", "~/workspace/specs/plan.md"] {
            let (root, relative) =
                resolve_printed_plan_path_with_home(&workspace, printed, Some(&home)).unwrap();
            assert_eq!(root, workspace.canonicalize().unwrap());
            assert_eq!(Path::new(relative.as_str()), Path::new("specs/plan.md"));
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn resolves_a_single_slash_prefixed_windows_drive_plan_path() {
        let Some(home) =
            isolated_plan_home("resolves_a_single_slash_prefixed_windows_drive_plan_path").await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        let plan = workspace.path().join("specs/plan.md");
        std::fs::create_dir_all(plan.parent().unwrap()).unwrap();
        std::fs::write(&plan, "# plan").unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        let printed = format!("/{}", plan.to_string_lossy().replace('\\', "/"));

        let (root, relative) =
            resolve_printed_plan_path_with_home(workspace.path(), &printed, Some(&home)).unwrap();

        assert_eq!(root, workspace.path().canonicalize().unwrap());
        assert_eq!(Path::new(relative.as_str()), Path::new("specs/plan.md"));
    }

    // CI runners have no global git identity configured, so `git commit`
    // fails there even though it works locally with a personal git config.
    // Force a hermetic identity and disable signing for this throwaway repo.
    fn run_git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=orkworks-test@example.invalid",
                "-c",
                "user.name=OrkWorks Test",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed in {dir:?}");
    }

    // A real linked checkout has a .git file pointing into the main
    // repository. Exercise that branch of git_common_dir with an absolute path.
    #[tokio::test]
    async fn resolves_an_absolute_terminal_link_in_a_real_sibling_linked_worktree() {
        let Some(home) = isolated_plan_home(
            "resolves_an_absolute_terminal_link_in_a_real_sibling_linked_worktree",
        )
        .await
        else {
            return;
        };
        let (main_dir, linked_dir) = linked_worktrees(&home);

        let plan_dir = linked_dir.join("docs/superpowers/specs");
        fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("example.md");
        fs::write(&plan, "# spec").unwrap();
        run_git(&linked_dir, &["add", "-A"]);
        run_git(&linked_dir, &["commit", "-q", "-m", "add spec"]);

        let printed_path = plan.canonicalize().unwrap();
        let (root, relative) = resolve_printed_plan_path_with_home(
            &main_dir,
            printed_path.to_str().unwrap(),
            Some(&home),
        )
        .unwrap();
        assert_eq!(root, linked_dir.canonicalize().unwrap());
        assert_eq!(
            Path::new(relative.as_str()),
            Path::new("docs/superpowers/specs/example.md")
        );
    }

    #[tokio::test]
    async fn resolves_a_relative_terminal_link_via_a_linked_worktree_fallback() {
        let Some(home) =
            isolated_plan_home("resolves_a_relative_terminal_link_via_a_linked_worktree_fallback")
                .await
        else {
            return;
        };
        let (main_dir, linked_dir) = linked_worktrees(&home);

        // The plan exists only in the linked worktree: the session launched in
        // the main checkout, the agent worked in the worktree, and printed a
        // worktree-relative path. Launch-root-relative resolution must miss
        // and the linked-worktree fallback must find it.
        let plan_dir = linked_dir.join("docs/superpowers/specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("example.md"), "# spec").unwrap();

        let (root, relative) = resolve_printed_plan_path_with_home(
            &main_dir,
            "docs/superpowers/specs/example.md",
            Some(&home),
        )
        .unwrap();
        assert_eq!(root, linked_dir.canonicalize().unwrap());
        assert_eq!(
            Path::new(relative.as_str()),
            Path::new("docs/superpowers/specs/example.md")
        );
    }

    #[tokio::test]
    async fn resolves_a_relative_terminal_link_from_a_worktree_launch_root_via_the_main_checkout() {
        let Some(home) = isolated_plan_home(
            "resolves_a_relative_terminal_link_from_a_worktree_launch_root_via_the_main_checkout",
        )
        .await
        else {
            return;
        };
        let (main_dir, linked_dir) = linked_worktrees(&home);

        // The session launched in the linked worktree and the plan exists
        // only in the main checkout. `repo.workdir()` from a worktree launch
        // root is the worktree itself, so the fallback must derive the main
        // checkout from the common Git directory.
        let plan_dir = main_dir.join("docs/superpowers/specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("example.md"), "# spec").unwrap();

        let (root, relative) = resolve_printed_plan_path_with_home(
            &linked_dir,
            "docs/superpowers/specs/example.md",
            Some(&home),
        )
        .unwrap();
        assert_eq!(root, main_dir.canonicalize().unwrap());
        assert_eq!(
            Path::new(relative.as_str()),
            Path::new("docs/superpowers/specs/example.md")
        );
    }

    #[tokio::test]
    async fn keeps_launch_root_resolution_stronger_than_the_worktree_fallback() {
        let Some(home) =
            isolated_plan_home("keeps_launch_root_resolution_stronger_than_the_worktree_fallback")
                .await
        else {
            return;
        };
        let (main_dir, linked_dir) = linked_worktrees(&home);

        // Same relative path exists in both checkouts: the launch-root copy
        // must keep winning, matching the pre-fallback behavior.
        let plan_dir = main_dir.join("specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("shared.md"), "# main").unwrap();
        let linked_plan_dir = linked_dir.join("specs");
        fs::create_dir_all(&linked_plan_dir).unwrap();
        fs::write(linked_plan_dir.join("shared.md"), "# worktree").unwrap();

        let (root, relative) =
            resolve_printed_plan_path_with_home(&main_dir, "specs/shared.md", Some(&home)).unwrap();
        assert_eq!(root, main_dir.canonicalize().unwrap());
        assert_eq!(Path::new(relative.as_str()), Path::new("specs/shared.md"));
    }

    #[tokio::test]
    async fn still_rejects_a_relative_plan_path_that_only_exists_outside_the_worktree_family() {
        let Some(home) = isolated_plan_home(
            "still_rejects_a_relative_plan_path_that_only_exists_outside_the_worktree_family",
        )
        .await
        else {
            return;
        };
        let main_dir = home.join("main");
        let foreign_dir = home.join("foreign-repo");
        git2::Repository::init(&foreign_dir).unwrap();
        fs::create_dir_all(&main_dir).unwrap();

        run_git(&main_dir, &["init", "-q"]);
        run_git(&main_dir, &["commit", "-q", "--allow-empty", "-m", "init"]);

        let plan_dir = foreign_dir.join("docs/superpowers/specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("example.md"), "# spec").unwrap();

        for printed in [
            "docs/superpowers/specs/example.md",
            "~/foreign-repo/docs/superpowers/specs/example.md",
        ] {
            assert!(resolve_printed_plan_path_with_home(&main_dir, printed, Some(&home)).is_err());
        }
    }

    #[tokio::test]
    async fn resolves_a_shell_home_terminal_link_in_a_real_sibling_linked_worktree() {
        let Some(home_dir) = isolated_plan_home(
            "resolves_a_shell_home_terminal_link_in_a_real_sibling_linked_worktree",
        )
        .await
        else {
            return;
        };
        let main_dir = home_dir.join("workspace/orkworks");
        let linked_dir = home_dir.join("workspace/orkworks-windows-installer-smoke-test");
        fs::create_dir_all(&main_dir).unwrap();

        run_git(&main_dir, &["init", "-q"]);
        run_git(&main_dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        run_git(&main_dir, &["branch", "feature"]);
        run_git(
            &main_dir,
            &[
                "worktree",
                "add",
                "-q",
                linked_dir.to_str().unwrap(),
                "feature",
            ],
        );

        let plan_dir = linked_dir.join("docs/superpowers/specs");
        fs::create_dir_all(&plan_dir).unwrap();
        fs::write(plan_dir.join("plan.md"), "# plan").unwrap();

        let (root, relative) = resolve_printed_plan_path_with_home(
            &main_dir,
            "~/workspace/orkworks-windows-installer-smoke-test/docs/superpowers/specs/plan.md",
            Some(&home_dir),
        )
        .unwrap();
        assert_eq!(root, linked_dir.canonicalize().unwrap());
        assert_eq!(
            Path::new(relative.as_str()),
            Path::new("docs/superpowers/specs/plan.md")
        );
    }

    #[tokio::test]
    async fn resolves_an_anchored_plan_reference_from_its_recorded_worktree() {
        let Some(home) =
            isolated_plan_home("resolves_an_anchored_plan_reference_from_its_recorded_worktree")
                .await
        else {
            return;
        };
        let workspace = tempfile::tempdir_in(&home).unwrap();
        git2::Repository::init(workspace.path()).unwrap();
        let plan_dir = workspace.path().join("specs");
        fs::create_dir_all(&plan_dir).unwrap();
        let plan = plan_dir.join("selected.md");
        fs::write(&plan, "# plan").unwrap();

        let reference = PlanReference {
            worktree_root: Some(workspace.path().to_string_lossy().into_owned()),
            relative_path: "specs/selected.md".into(),
            source: PlanSource::UserSelected,
        };
        assert_eq!(
            resolve_openable_plan_reference(workspace.path(), &reference).unwrap(),
            plan.canonicalize().unwrap()
        );

        fs::write(home.join("selected.md"), "# outside the worktree").unwrap();
        let escaped = PlanReference {
            relative_path: "../selected.md".into(),
            ..reference.clone()
        };
        assert!(resolve_openable_plan_reference(workspace.path(), &escaped).is_err());

        fs::write(workspace.path().join("notes.md"), "# notes").unwrap();
        let tampered = PlanReference {
            relative_path: "notes.md".into(),
            ..reference
        };
        assert!(resolve_openable_plan_reference(workspace.path(), &tampered).is_err());
    }

    #[test]
    fn ignores_an_incidental_mention_with_no_write_signal() {
        // A session reading or referencing someone else's plan/spec must not
        // be mistaken for having authored it (the root cause of a real false
        // positive: OrkWorks itself discussing specs/session-plan-review.md).
        assert_eq!(
            printed_plan_path("See specs/session-plan-review.md before continuing."),
            None
        );
        assert_eq!(
            printed_plan_path("grep hit: docs/superpowers/plans/unrelated.md:12:some text"),
            None
        );
    }

    #[test]
    fn ignores_prose_that_quotes_a_write_verb_away_from_a_plan_path() {
        // Real false positive reported in the wild: a session reading the
        // session-plan-review spec aloud while its prose also contains a
        // write signal ("writes"/"writing"/"saved" etc., e.g. while quoting
        // the spec body that says "writes the file") must not be tagged as
        // having authored the cited plan. The bare anywhere-on-line
        // write-signal rule used to misattribute, attaching
        // `source: terminal_fallback` to sessions that were merely
        // *discussing* a plan path; the detector now requires the write
        // signal to sit close to the path (proximity/adjacency), so prose
        // far from the path is treated as background context, not authorship.
        assert_eq!(
            printed_plan_path(
                "The spec writes that OrkWorks recognizes a path at `specs/session-plan-review.md`."
            ),
            None
        );
        assert_eq!(
            printed_plan_path("We finished writing again about specs/some-other-doc.md"),
            None
        );
        assert_eq!(
            printed_plan_path("Saved the previous draft earlier; specs/legacy.md remains open"),
            None
        );
    }

    #[test]
    fn accepts_a_non_sentence_initial_write_verb_immediately_before_the_path() {
        // A write-signal verb that is NOT at line start still scores when
        // it sits immediately before the path, covering authorship reports
        // like `A model writes <path>` or `The agent saved <path>`.
        assert_eq!(
            printed_plan_path("A model writes specs/feature.md"),
            Some("specs/feature.md".into())
        );
        assert_eq!(
            printed_plan_path("The agent saved docs/superpowers/plans/x.md"),
            Some("docs/superpowers/plans/x.md".into())
        );
    }

    #[test]
    fn ignores_a_write_verb_that_follows_the_path() {
        // A write-signal verb that *follows* the path is intentionally not
        // treated as authorship: `<path> written by another agent` and
        // `<path> written earlier` are real prose shapes that symmetric
        // adjacency would misattribute. The spec's "intentionally favors
        // missing the card over misattributing an unrelated document"
        // contract prefers the conservative verb-before-path direction.
        assert_eq!(printed_plan_path("specs/feature.md written"), None);
        assert_eq!(
            printed_plan_path("specs/feature.md written by another agent"),
            None
        );
        assert_eq!(
            printed_plan_path("docs/superpowers/plans/x.md saved earlier"),
            None
        );
    }

    #[test]
    fn ignores_printed_markdown_outside_plan_roots() {
        assert_eq!(printed_plan_path("Read docs/readme.md"), None);
        assert_eq!(printed_plan_path("Read ../specs/escape.md"), None);
        assert_eq!(
            printed_plan_path("Read docs/superpowers/plans/not-a-plan.txt"),
            None
        );
        assert_eq!(printed_plan_path("Read specs/../README.md"), None);
        assert_eq!(
            printed_plan_path("Read docs/superpowers/plans/../../README.md"),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_workspace_symlink_that_escapes_the_workspace() {
        use std::os::unix::fs::symlink;

        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join("docs")).unwrap();
        let outside_plan = outside.path().join("outside.md");
        fs::write(&outside_plan, "# outside").unwrap();
        symlink(&outside_plan, workspace.path().join("docs/escaped.md")).unwrap();

        assert!(resolve_openable_plan(workspace.path(), "docs/escaped.md").is_err());
    }
}
