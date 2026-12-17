import { gitLocationLabel } from "../gitLocationLabel";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject, type UIEvent } from "react";
import type { SessionInfo } from "../api";
import type { GitChangeBases, GitChangesCapture, GitComparison, GitFilePatch } from "../gitChangesTypes";
import { type BranchCommitCache, commitOptionLabel, comparisonBaselineLabel, comparisonKey, isCaptureMatchingSelection, isPatchMatchingCapture, selectActiveBranchCommits, shortOid } from "../gitChangesCommit";
import {
  captureDiffAnchor,
  DIFF_ROW_BATCH_SIZE,
  evaluateChangesBaseReturn,
  evaluateChangesCaptureReturn,
  evaluateChangesPatchReturn,
  requiredRevealedRows,
  restoreDiffAnchor,
  type ChangesReadingPosition,
  type DiffReadingAnchor,
} from "../reviewRoundTrip";
import { ChevronLeft, ChevronRight, RefreshCw, GitBranch, Search } from "lucide-react";
import GitDiff from "./GitDiff";

export interface FileStepNavigation {
  index: number;
  total: number;
  prevPath: string | null;
  nextPath: string | null;
}

export function resolveFileStepNavigation(
  files: readonly { path: string }[],
  selectedPath: string | undefined,
): FileStepNavigation | null {
  if (files.length <= 1 || !selectedPath) return null;
  const index = files.findIndex(item => item.path === selectedPath);
  if (index < 0) return null;
  return {
    index,
    total: files.length,
    prevPath: index > 0 ? files[index - 1].path : null,
    nextPath: index < files.length - 1 ? files[index + 1].path : null,
  };
}

type CaptureState = {
  key: string;
  capture: GitChangesCapture | null;
  error: string | null;
  loading: boolean;
};

type PatchState = {
  key: string;
  result?: GitFilePatch;
  error?: string;
};

type GitChangedFile = GitChangesCapture["files"][number];

const STALE_CAPTURE_ERROR =
  /source changed|Session unavailable|No available|Worktree unavailable|not in the current branch comparison/i;

const message = (e: unknown) => e instanceof Error ? e.message : "Changes unavailable; retry.";

const fileName = (path: string) => path.split("/").at(-1) || path;

const fileFolder = (path: string) => path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "Repository root";

function retainCaptureOnError(
  old: CaptureState | null,
  key: string,
  error: string,
): GitChangesCapture | null {
  if (STALE_CAPTURE_ERROR.test(error)) return null;
  return old?.key === key ? old.capture : null;
}

function emptyFilesMessage(
  capture: GitChangesCapture,
  comparison: GitComparison,
): string {
  if (capture.partial) {
    return "Comparison incomplete; refresh or inspect in your coding tool.";
  }
  if (comparison !== "branch") {
    return "No net uncommitted changes against HEAD.";
  }
  return capture.commitOid
    ? "No committed file changes in this commit."
    : "No committed branch changes since the merge base.";
}

function fileAriaLabel(file: GitChangedFile): string {
  const rename = file.oldPath ? `${file.oldPath} → ` : "";
  const counts = file.additions === null ? "" : `, +${file.additions} −${file.deletions}`;
  return `${file.status}: ${rename}${file.path}${counts}`;
}

function DiffTotals({ added, removed }: Readonly<{ added: number; removed: number }>) {
  return (
    <span className="git-changes-totals">
      <span className="git-added">+{added}</span> <span className="git-removed">−{removed}</span>
    </span>
  );
}

function GitChangesDetails({
  session,
  capture,
  comparison,
  baselineText,
}: Readonly<{
  session: SessionInfo | null;
  capture: GitChangesCapture | null | undefined;
  comparison: GitComparison;
  baselineText: string;
}>) {
  return (
    <details className="git-changes-details">
      <summary>Comparison details</summary>
      <dl>
        <dt>Worktree</dt>
        <dd className="git-changes-subject">
          {capture?.worktree ?? session?.worktreeBinding?.root ?? session?.repoRoot ?? session?.cwd}
        </dd>
        <dt>Source</dt>
        <dd>{gitLocationLabel(capture ? capture.gitContextSource : session?.gitContextSource)}</dd>
        <dt>Baseline</dt>
        <dd className="git-changes-baseline">{baselineText}</dd>
        {capture && (
          <>
            <dt>Commits</dt>
            <dd>
              {shortOid(capture.baselineOid)} → {comparison === "branch" ? shortOid(capture.commitOid ?? capture.headOid) : "working tree"}
              {comparison === "branch" && ` · base tip ${shortOid(capture.baseOid)}`}
              {capture.commitOid && ` · branch HEAD ${shortOid(capture.headOid)}`}
            </dd>
          </>
        )}
        <dt>Scope</dt>
        <dd>Worktree and branch changes may include other sessions’ work. Worktree reads describe a capture interval.</dd>
      </dl>
    </details>
  );
}

function GitChangesStatus({
  session,
  roundTripNotice,
  comparison,
  bases,
  baseError,
  current,
  capture,
}: Readonly<{
  session: SessionInfo | null;
  roundTripNotice: string | null;
  comparison: GitComparison;
  bases: GitChangeBases | null;
  baseError: string | null;
  current: CaptureState | null;
  capture: GitChangesCapture | null | undefined;
}>) {
  return (
    <div className="git-changes-status">
      {!session && <output>Select a session to inspect its changes.</output>}
      {roundTripNotice && <output data-round-trip-notice>{roundTripNotice}</output>}
      {comparison === "branch" && (
        <>
          {bases?.unavailableReason && <output>{bases.unavailableReason}</output>}
          {baseError && <p role="alert">{baseError}</p>}
        </>
      )}
      {current?.loading && <output>Loading changes…</output>}
      {current?.error && (
        <p role="alert">
          {current.error}
          {capture && ` Showing capture from ${new Date(capture.capturedAt).toLocaleTimeString()}.`}
        </p>
      )}
      {capture?.notice && <output>{capture.notice}</output>}
      {capture?.partial && !capture.notice && (
        <output>Partial comparison; some content and totals are unavailable.</output>
      )}
    </div>
  );
}

function GitChangesFileList({
  fileHeading,
  capture,
  comparison,
  filter,
  visibleFiles,
  selectedFileId,
  onFilterChange,
  onSelectFile,
}: Readonly<{
  fileHeading: RefObject<HTMLHeadingElement | null>;
  capture: GitChangesCapture;
  comparison: GitComparison;
  filter: string;
  visibleFiles: readonly GitChangedFile[];
  selectedFileId: string | undefined;
  onFilterChange: (value: string) => void;
  onSelectFile: (path: string) => void;
}>) {
  const totalAdded = capture.files.reduce((n, f) => n + (f.additions ?? 0), 0);
  const totalRemoved = capture.files.reduce((n, f) => n + (f.deletions ?? 0), 0);

  return (
    <nav className="git-changes-file-list" aria-label="Changed files">
      <div className="git-changes-file-list-header">
        <h3 ref={fileHeading} tabIndex={-1}>
          Changed files <span>{capture.files.length}{capture.partial ? " shown" : ""}</span>
        </h3>
        {capture.partial
          ? <span className="git-changes-count">Totals unavailable</span>
          : <DiffTotals added={totalAdded} removed={totalRemoved} />}
      </div>
      <label className="git-changes-filter">
        <Search size={14} aria-hidden="true" />
        <span className="sr-only">Filter changed files</span>
        <input
          type="search"
          placeholder="Filter files…"
          value={filter}
          onChange={e => onFilterChange(e.target.value)}
        />
      </label>
      {!capture.files.length && <p>{emptyFilesMessage(capture, comparison)}</p>}
      {!!capture.files.length && !visibleFiles.length && <output>No files match “{filter}”.</output>}
      <ul className="git-changes-files">
        {visibleFiles.map(f => (
          <li key={f.id}>
            <button
              type="button"
              aria-pressed={f.id === selectedFileId}
              aria-label={fileAriaLabel(f)}
              onClick={() => onSelectFile(f.path)}
            >
              <span className="git-changes-file-status" title={f.status} aria-hidden="true">
                {f.status.slice(0, 1)}
              </span>
              <span className="git-changes-file-name">
                <strong>{fileName(f.path)}</strong>
                <small>{f.oldPath ? `${f.oldPath} → ${f.path}` : fileFolder(f.path)}</small>
              </span>
              {f.additions !== null && <DiffTotals added={f.additions} removed={f.deletions ?? 0} />}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}

function GitChangesFilePane({
  file,
  visibleFiles,
  diffMode,
  viewKey,
  text,
  minVisibleRows,
  patchScroller,
  onSelectFile,
  onDiffModeChange,
  onPatchScroll,
  onVisibleRowsChange,
}: Readonly<{
  file: GitChangedFile | undefined;
  visibleFiles: readonly GitChangedFile[];
  diffMode: "unified" | "split";
  viewKey: string;
  text: PatchState | null;
  minVisibleRows: number;
  patchScroller: RefObject<HTMLDivElement | null>;
  onSelectFile: (path: string) => void;
  onDiffModeChange: (mode: "unified" | "split") => void;
  onPatchScroll: (event: UIEvent<HTMLDivElement>) => void;
  onVisibleRowsChange: (rows: number) => void;
}>) {
  if (!file) {
    return (
      <section className="git-changes-file" aria-label="Selected file diff">
        <p>Select a changed file to inspect its diff.</p>
      </section>
    );
  }

  const fileStep = resolveFileStepNavigation(visibleFiles, file.path);

  return (
    <section className="git-changes-file" aria-label="Selected file diff">
      <header className="git-changes-file-header">
        <div>
          <h3>{fileName(file.path)}</h3>
          <p>{file.oldPath ? `${file.oldPath} → ${file.path}` : file.path}</p>
        </div>
        {file.additions !== null && <DiffTotals added={file.additions} removed={file.deletions ?? 0} />}
        {fileStep && (
          <fieldset className="git-changes-step" aria-label="File navigation">
            <button
              type="button"
              data-git-prev-file
              disabled={!fileStep.prevPath}
              aria-label="Previous file"
              title="Previous file"
              onClick={() => fileStep.prevPath && onSelectFile(fileStep.prevPath)}
            >
              <ChevronLeft size={14} aria-hidden="true" />
            </button>
            <span className="git-changes-step-count" aria-live="polite">
              {fileStep.index + 1} / {fileStep.total}
            </span>
            <button
              type="button"
              data-git-next-file
              disabled={!fileStep.nextPath}
              aria-label="Next file"
              title="Next file"
              onClick={() => fileStep.nextPath && onSelectFile(fileStep.nextPath)}
            >
              <ChevronRight size={14} aria-hidden="true" />
            </button>
          </fieldset>
        )}
        <fieldset className="git-changes-mode" aria-label="Diff layout">
          {(["unified", "split"] as const).map(mode => (
            <button
              key={mode}
              type="button"
              data-diff-mode={mode}
              aria-pressed={diffMode === mode}
              onClick={() => onDiffModeChange(mode)}
            >
              {mode === "unified" ? "Unified" : "Split"}
            </button>
          ))}
        </fieldset>
      </header>
      <div className="git-changes-file-content" ref={patchScroller} onScroll={onPatchScroll}>
        {!text && <output>Loading patch…</output>}
        {text?.error && <p role="alert">{text.error}</p>}
        {text?.result?.notice && <p>{text.result.notice}</p>}
        {/* Keep the same file's revealed row count while its replacement patch loads. */}
        <GitDiff
          key={viewKey}
          patch={text?.result?.patch ?? ""}
          path={file.path}
          mode={diffMode}
          minVisibleRows={minVisibleRows}
          onVisibleRowsChange={onVisibleRowsChange}
        />
        {text?.result && !text.result.patch && !text.result.notice && (
          <p>No text patch for this change.</p>
        )}
      </div>
    </section>
  );
}

interface GitChangesPanelProps {
  session: SessionInfo | null;
  restorePosition?: ChangesReadingPosition | null;
  initialResetNotice?: string | null;
  onCaptureRef?: (capture: (() => ChangesReadingPosition | null) | null) => void;
  onScopeInvalidated?: (worktree: string, branch: string, reason: string) => void;
}

export default function GitChangesPanel({
  session,
  restorePosition = null,
  initialResetNotice = null,
  onCaptureRef,
  onScopeInvalidated,
}: Readonly<GitChangesPanelProps>) {
  // The shell keys this component by workspace generation and selected-session ID.
  const pendingRestoreRef = useRef<ChangesReadingPosition | null>(restorePosition);
  const pendingEndpointsMatchRef = useRef(false);
  const pendingAnchorRef = useRef<{ key: string; anchor: DiffReadingAnchor | null } | null>(null);
  const [comparison, setComparison] = useState<GitComparison>(() => restorePosition?.comparison ?? "uncommitted");
  const [bases, setBases] = useState<GitChangeBases | null>(null);
  const [baseError, setBaseError] = useState<string | null>(null);
  const [baseRef, setBaseRef] = useState("");
  const [commitOid, setCommitOid] = useState("");
  const [branchCommits, setBranchCommits] = useState<BranchCommitCache | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [filter, setFilter] = useState(() => restorePosition?.filter ?? "");
  const [diffMode, setDiffMode] = useState<"unified" | "split">(() => restorePosition?.diffMode ?? "unified");
  const [state, setState] = useState<CaptureState | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [allowEmptySelection, setAllowEmptySelection] = useState(false);
  const [roundTripNotice, setRoundTripNotice] = useState<string | null>(() => initialResetNotice ?? null);
  const [minVisibleRows, setMinVisibleRows] = useState(() =>
    restorePosition ? requiredRevealedRows(restorePosition.anchor?.rowIndex ?? 0, restorePosition.revealedRows) : DIFF_ROW_BATCH_SIZE,
  );
  const visibleRowsRef = useRef(minVisibleRows);
  const [patch, setPatch] = useState<PatchState | null>(null);
  const patchScroller = useRef<HTMLDivElement>(null);
  const readingPosition = useRef<{ key: string; top: number; left: number } | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const fileHeading = useRef<HTMLHeadingElement>(null);
  const sessionBranch = session?.branch ?? "";
  const sessionBranchRef = useRef(sessionBranch);
  sessionBranchRef.current = sessionBranch;
  const prevBranch = useRef(sessionBranch);
  const comparisonBase = comparison === "branch" ? baseRef : "";
  const comparisonCommit = comparison === "branch" ? commitOid : "";
  const key = comparisonKey(comparison, comparisonBase, comparisonCommit);
  const current = state?.key === key ? state : null;
  const capture = current?.capture;
  const activeCommits = selectActiveBranchCommits(comparison, comparisonBase, sessionBranch, branchCommits);
  const file = allowEmptySelection && !selected
    ? undefined
    : capture?.files.find(f => f.path === selected) ?? capture?.files[0];
  const visibleFiles = capture?.files.filter(f => `${f.oldPath ?? ""} ${f.path}`.toLowerCase().includes(filter.toLowerCase())) ?? [];
  const patchKey = capture && file ? `${capture.snapshotId}:${file.id}` : "";
  const viewKey = `${key}:${file?.path ?? ""}`;
  const text = patch?.key === patchKey ? patch : null;

  const liveCaptureRef = useRef({ capture, comparisonBase, comparisonCommit, filter, diffMode, file, text });
  liveCaptureRef.current = { capture, comparisonBase, comparisonCommit, filter, diffMode, file, text };

  useEffect(() => { heading.current?.focus({ preventScroll: true }); }, []);

  useEffect(() => {
    if (!onCaptureRef) return;
    onCaptureRef(() => {
      const live = liveCaptureRef.current;
      if (!live.capture) return null;
      return {
        worktree: live.capture.worktree,
        branch: live.capture.branch,
        comparison: live.capture.comparison,
        baseRef: live.capture.comparison === "branch" ? (live.capture.baseRef ?? live.comparisonBase) : null,
        commitOid: live.capture.comparison === "branch" ? (live.capture.commitOid ?? (live.comparisonCommit || null)) : null,
        baselineOid: live.capture.baselineOid,
        baseOid: live.capture.baseOid,
        headOid: live.capture.headOid,
        filter: live.filter,
        diffMode: live.diffMode,
        selectedFile: live.file ? { path: live.file.path, oldPath: live.file.oldPath } : null,
        patch: live.text?.result ? live.text.result.patch : null,
        revealedRows: visibleRowsRef.current,
        anchor: patchScroller.current && live.text?.result?.patch
          ? captureDiffAnchor(patchScroller.current, live.diffMode)
          : null,
      };
    });
    return () => onCaptureRef(null);
  }, [onCaptureRef]);

  useEffect(() => {
    if (prevBranch.current !== sessionBranch) {
      prevBranch.current = sessionBranch;
      pendingRestoreRef.current = null;
      pendingAnchorRef.current = null;
      setCommitOid("");
      setBranchCommits(null);
      setSelected(null);
      if (comparison === "branch") {
        setState(null);
        setRefresh(n => n + 1);
      }
    }
  }, [sessionBranch, comparison]);

  useEffect(() => {
    if (!session) return;
    let active = true;
    window.orkworks.readGitChanges({ sessionId: session.id, kind: "bases" }).then(result => {
      if (!active) return;
      const b = result as GitChangeBases;
      setBases(b);
      setBaseError(null);
      const saved = pendingRestoreRef.current;
      if (saved?.comparison === "branch") {
        const decision = evaluateChangesBaseReturn(saved, b);
        if (decision.action === "reset-missing-base") {
          pendingRestoreRef.current = null;
          setBaseRef("");
          setCommitOid("");
          setBranchCommits(null);
          setSelected(null);
          setAllowEmptySelection(false);
          setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
          visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
          setRoundTripNotice(decision.reason);
        } else {
          setBaseRef(decision.baseRef);
          setCommitOid(saved.commitOid ?? "");
        }
      } else {
        setBaseRef(old => old || b.defaultRef || "");
      }
    }).catch(e => { if (active) setBaseError(message(e)); });
    return () => { active = false; };
  }, [session?.id, refresh]);

  useEffect(() => {
    if (!session || (comparison === "branch" && !comparisonBase)) return;
    let active = true;
    const requestBranch = sessionBranchRef.current;
    setState(old => ({ key, capture: old?.key === key ? old.capture : null, error: null, loading: true }));
    window.orkworks.readGitChanges({
      sessionId: session.id,
      kind: "capture",
      comparison,
      ...(comparison === "branch" ? { baseRef: comparisonBase } : {}),
      ...(comparison === "branch" && comparisonCommit ? { commitOid: comparisonCommit } : {}),
    }).then(result => {
      if (!active) return;
      const c = result as GitChangesCapture;
      if (!isCaptureMatchingSelection(c, session.id, comparison, comparisonBase, comparisonCommit)) {
        throw new Error("Inspection source changed; refresh.");
      }
      const saved = pendingRestoreRef.current;
      const decision = saved?.comparison === comparison
        && (comparison === "uncommitted" || (saved.baseRef === comparisonBase && (saved.commitOid ?? "") === comparisonCommit))
        ? evaluateChangesCaptureReturn(saved, c)
        : null;
      if (decision?.action === "reset-scope") {
        pendingRestoreRef.current = null;
        pendingAnchorRef.current = null;
        onScopeInvalidated?.(c.worktree, c.branch, decision.reason ?? "Branch or worktree changed. Saved reading positions were reset.");
        setRoundTripNotice(decision.reason);
        setFilter("");
        setDiffMode("unified");
        setAllowEmptySelection(false);
        setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
        visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
        if (comparison !== "uncommitted") {
          setComparison("uncommitted");
          setBaseRef("");
          setCommitOid("");
          setBranchCommits(null);
          setSelected(null);
          return;
        }
        setState({ key, capture: c, error: null, loading: false });
        setSelected(c.files[0]?.path ?? null);
        return;
      }

      if (comparison === "branch") {
        setBranchCommits({ baseRef: comparisonBase, sessionBranch: requestBranch, commits: c.commits ?? [], limited: Boolean(c.commitsLimited) });
      }
      setState({ key, capture: c, error: null, loading: false });
      if (decision?.action === "load-patch") {
        setAllowEmptySelection(false);
        pendingEndpointsMatchRef.current = decision.endpointsMatch;
        setSelected(decision.selectedPath);
        if (!decision.selectedPath) {
          pendingRestoreRef.current = null;
        }
        return;
      }
      if (decision) {
        pendingRestoreRef.current = null;
        pendingAnchorRef.current = null;
        setAllowEmptySelection(decision.action === "reset-missing-file");
        setSelected(decision.selectedPath);
        setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
        visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
        setRoundTripNotice(decision.reason);
        return;
      }
      setAllowEmptySelection(false);
      setSelected(old => {
        if (old && c.files.some(f => f.path === old)) return old;
        if (old) fileHeading.current?.focus({ preventScroll: true });
        return c.files[0]?.path ?? null;
      });
    }).catch(e => {
      if (!active) return;
      const error = message(e);
      if (pendingRestoreRef.current?.commitOid && /not in the current branch comparison/i.test(error)) {
        pendingRestoreRef.current = null;
        pendingAnchorRef.current = null;
        setCommitOid("");
        setSelected(null);
        setAllowEmptySelection(false);
        setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
        visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
        setRoundTripNotice("Saved commit is no longer in this branch comparison. Showing all branch changes.");
        return;
      }
      setState(old => ({
        key,
        capture: retainCaptureOnError(old, key, error),
        error,
        loading: false,
      }));
    });
    return () => { active = false; };
  }, [session?.id, comparison, comparisonBase, comparisonCommit, refresh, key]);

  useEffect(() => {
    if (!session || !capture || !file) return;
    let active = true;
    setPatch(null);
    if (file.notice) {
      const saved = pendingRestoreRef.current;
      pendingRestoreRef.current = null;
      if (
        saved
        && saved.selectedFile?.path === file.path
        && saved.selectedFile?.oldPath === file.oldPath
        && (saved.patch || !pendingEndpointsMatchRef.current)
      ) {
        pendingAnchorRef.current = { key: `${key}:${file.path}`, anchor: null };
        setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
        visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
        setRoundTripNotice(
          pendingEndpointsMatchRef.current
            ? "Patch changed since your last visit. Showing the current file status."
            : "Comparison changed since your last visit. Showing the current file status.",
        );
      }
      setPatch({ key: patchKey, result: { snapshotId: capture.snapshotId, fileId: file.id, patch: "", notice: file.notice } });
      return;
    }
    window.orkworks.readGitChanges({ sessionId: session.id, kind: "file", snapshotId: capture.snapshotId, fileId: file.id }).then(result => {
      if (!active) return;
      const p = result as GitFilePatch;
      if (!isPatchMatchingCapture(p, capture.snapshotId, file.id)) throw new Error("Inspection expired; refresh.");
      const saved = pendingRestoreRef.current;
      if (saved && saved.selectedFile?.path === file.path && saved.selectedFile?.oldPath === file.oldPath) {
        pendingRestoreRef.current = null;
        const patchDecision = evaluateChangesPatchReturn(saved, pendingEndpointsMatchRef.current, p.patch);
        setMinVisibleRows(patchDecision.revealedRows);
        visibleRowsRef.current = patchDecision.revealedRows;
        if (patchDecision.action === "restore") {
          pendingAnchorRef.current = { key: `${key}:${file.path}`, anchor: saved.anchor };
        } else {
          pendingAnchorRef.current = { key: `${key}:${file.path}`, anchor: null };
          setRoundTripNotice(patchDecision.reason);
        }
      }
      setPatch({ key: patchKey, result: p });
    }).catch(e => { if (active) setPatch({ key: patchKey, error: message(e) }); });
    return () => { active = false; };
  }, [session?.id, patchKey]);

  useLayoutEffect(() => {
    const scroller = patchScroller.current;
    if (readingPosition.current?.key !== viewKey) readingPosition.current = null;
    if (!scroller || !text?.result) return;
    if (pendingAnchorRef.current?.key === viewKey) {
      const pending = pendingAnchorRef.current;
      pendingAnchorRef.current = null;
      restoreDiffAnchor(scroller, pending.anchor);
      readingPosition.current = { key: viewKey, top: scroller.scrollTop, left: scroller.scrollLeft };
      return;
    }
    const position = readingPosition.current;
    scroller.scrollTop = position?.key === viewKey ? position.top : 0;
    scroller.scrollLeft = position?.key === viewKey ? position.left : 0;
    readingPosition.current = { key: viewKey, top: scroller.scrollTop, left: scroller.scrollLeft };
  }, [text, viewKey]);

  const cancelPendingRestore = (resetBatch = true) => {
    pendingRestoreRef.current = null;
    pendingAnchorRef.current = null;
    setAllowEmptySelection(false);
    setRoundTripNotice(null);
    if (resetBatch) {
      setMinVisibleRows(DIFF_ROW_BATCH_SIZE);
      visibleRowsRef.current = DIFF_ROW_BATCH_SIZE;
    }
  };
  const choose = (value: GitComparison) => { cancelPendingRestore(); setComparison(value); setCommitOid(""); setSelected(null); };
  const chooseBase = (value: string) => { cancelPendingRestore(); setBaseRef(value); setCommitOid(""); setBranchCommits(null); setSelected(null); };
  const chooseCommit = (value: string) => { cancelPendingRestore(); setCommitOid(value); setSelected(null); };
  const chooseFile = (path: string) => { cancelPendingRestore(); setSelected(path); };
  const handlePatchScroll = (event: UIEvent<HTMLDivElement>) => {
    // Loading removes the patch and can emit a browser-generated scroll reset.
    if (!text?.result?.patch) return;
    const scroller = event.currentTarget;
    readingPosition.current = { key: viewKey, top: scroller.scrollTop, left: scroller.scrollLeft };
  };
  const baselineText = comparisonBaselineLabel(comparison, baseRef, capture);

  return (
    <section className="git-changes" aria-label="Git changes">
      <header className="git-changes-header">
        <div>
          <h2 ref={heading} data-shell-page-heading tabIndex={-1}>Changes</h2>
          <p className="git-changes-branch">
            <GitBranch size={14} aria-hidden="true" />
            {capture?.branch ?? session?.branch ?? "No branch"}
          </p>
        </div>
      </header>
      <div className="git-changes-toolbar">
        <label>Comparison<select data-git-comparison value={comparison} onChange={e => choose(e.target.value as GitComparison)}>
          <option value="uncommitted">Uncommitted changes</option>
          <option value="branch">Branch changes</option>
        </select></label>
        {comparison === "branch" && (
          <>
            <label>Base branch<select data-git-base value={baseRef} onChange={e => chooseBase(e.target.value)}>
              <option value="">Choose a base branch</option>
              {bases?.refs.map(ref => (
                <option key={ref} value={ref}>{ref.replace(/^refs\/(heads|remotes)\//, "")}</option>
              ))}
            </select></label>
            <label>Commit<select data-git-commit value={commitOid} disabled={!baseRef || !activeCommits?.commits.length} onChange={e => chooseCommit(e.target.value)}>
              <option value="">All branch changes</option>
              {activeCommits?.commits.map(commit => (
                <option key={commit.oid} value={commit.oid}>{commitOptionLabel(commit)}</option>
              ))}
            </select></label>
          </>
        )}
        <div className="git-changes-refresh">
          <span>{capture ? `Updated ${new Date(capture.capturedAt).toLocaleTimeString()}` : "No capture yet"}</span>
          <button
            type="button"
            data-git-refresh
            disabled={!session || current?.loading}
            onClick={() => { cancelPendingRestore(false); setRefresh(n => n + 1); }}
          >
            <RefreshCw size={14} aria-hidden="true" />Refresh
          </button>
        </div>
      </div>
      {comparison === "branch" && (
        <div className="git-changes-local-refs">
          Local refs; no fetch performed.
          {bases?.limited && " Ref list limited to 500 entries."}
          {activeCommits?.limited && " Commit list limited to 100 commits."}
        </div>
      )}
      {comparison === "branch" && capture?.commitOid && (
        <div className="git-changes-commit-summary" data-git-commit-summary>
          <strong>{shortOid(capture.commitOid)} · {capture.commitSubject ?? "(no subject)"}</strong>
          <span>{baselineText}</span>
        </div>
      )}
      <GitChangesDetails
        session={session}
        capture={capture}
        comparison={comparison}
        baselineText={baselineText}
      />
      <GitChangesStatus
        session={session}
        roundTripNotice={roundTripNotice}
        comparison={comparison}
        bases={bases}
        baseError={baseError}
        current={current}
        capture={capture}
      />
      {capture && (
        <div className="git-changes-browser">
          <GitChangesFileList
            fileHeading={fileHeading}
            capture={capture}
            comparison={comparison}
            filter={filter}
            visibleFiles={visibleFiles}
            selectedFileId={file?.id}
            onFilterChange={setFilter}
            onSelectFile={chooseFile}
          />
          <GitChangesFilePane
            file={file}
            visibleFiles={visibleFiles}
            diffMode={diffMode}
            viewKey={viewKey}
            text={text}
            minVisibleRows={minVisibleRows}
            patchScroller={patchScroller}
            onSelectFile={chooseFile}
            onDiffModeChange={setDiffMode}
            onPatchScroll={handlePatchScroll}
            onVisibleRowsChange={rows => { visibleRowsRef.current = rows; }}
          />
        </div>
      )}
    </section>
  );
}
