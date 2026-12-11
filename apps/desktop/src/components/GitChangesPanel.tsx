import { gitLocationLabel } from "../gitLocationLabel";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { SessionInfo } from "../api";
import type { GitChangeBases, GitChangesCapture, GitComparison, GitFilePatch, GitExtendedEligibility } from "../gitChangesTypes";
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
import { startExtendedInspection, validExtendedEligibility, type ExtendedInspectionUpdate } from "../gitChangesExtended";
import { RefreshCw, GitBranch, Search } from "lucide-react";
import GitDiff from "./GitDiff";

const message = (e: unknown) => e instanceof Error ? e.message : "Changes unavailable; retry.";

interface GitChangesPanelProps {
  session: SessionInfo | null;
  backendReady?: boolean;
  restorePosition?: ChangesReadingPosition | null;
  initialResetNotice?: string | null;
  onCaptureRef?: (capture: (() => ChangesReadingPosition | null) | null) => void;
  onScopeInvalidated?: (worktree: string, branch: string, reason: string) => void;
}

export default function GitChangesPanel({
  session,
  backendReady = true,
  restorePosition = null,
  initialResetNotice = null,
  onCaptureRef,
  onScopeInvalidated,
}: GitChangesPanelProps) {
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
  const [state, setState] = useState<{ key: string; capture: GitChangesCapture | null; error: string | null; loading: boolean; eligibility?: GitExtendedEligibility; sourceScope: string } | null>(null);
  const [extendedUi, setExtendedUi] = useState<{ scope: string; update: ExtendedInspectionUpdate } | null>(null);
  const controllerRef = useRef<{ scope: string; controller: ReturnType<typeof startExtendedInspection> } | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [allowEmptySelection, setAllowEmptySelection] = useState(false);
  const [roundTripNotice, setRoundTripNotice] = useState<string | null>(() => initialResetNotice ?? null);
  const [minVisibleRows, setMinVisibleRows] = useState(() =>
    restorePosition ? requiredRevealedRows(restorePosition.anchor?.rowIndex ?? 0, restorePosition.revealedRows) : DIFF_ROW_BATCH_SIZE,
  );
  const visibleRowsRef = useRef(minVisibleRows);
  const [patch, setPatch] = useState<{ key: string; result?: GitFilePatch; error?: string } | null>(null);
  const patchScroller = useRef<HTMLDivElement>(null);
  const readingPosition = useRef<{ key: string; top: number; left: number } | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const fileHeading = useRef<HTMLHeadingElement>(null);
  const sessionBranch = session?.branch ?? "";
  const sessionBranchRef = useRef(sessionBranch);
  sessionBranchRef.current = sessionBranch;
  const prevBranch = useRef(sessionBranch);
  const branchChanged = prevBranch.current !== sessionBranch;
  const comparisonBase = comparison === "branch" ? baseRef : "";
  const comparisonCommit = comparison === "branch" ? commitOid : "";
  const key = comparisonKey(comparison, comparisonBase, comparisonCommit);
  const scope = JSON.stringify([session?.id, session?.created_at, session?.cwd, session?.gitContextSource, sessionBranch, session?.repoRoot,
    session?.worktreeBinding?.root, session?.worktreeBinding?.commonDir, key, backendReady]);
  const scopeRef = useRef(scope);
  scopeRef.current = scope;
  const current = backendReady && state?.key === key && state.sourceScope === scope ? state : null;
  const extended = extendedUi?.scope === scope ? extendedUi.update : null;
  const extendedActive = extended?.phase === "starting" || extended?.phase === "cancelling" ||
    (extended?.phase === "observed" && ["running", "cancelling"].includes(extended.view.status));
  const extendedView = extended?.phase === "observed" || extended?.phase === "cancelling" ? extended.view : undefined;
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
    setExtendedUi(old => old?.scope === scope ? old : null);
    setState(old => {
      if (!backendReady) return null;
      if (!old || old.sourceScope === scope) return old;
      return old.key === key ? {key, sourceScope: scope, capture: null, loading: false,
        error: "Inspection source changed; refresh."} : null;
    });
    if (!backendReady) {
      setPatch(null);
      setBases(null);
      setBaseError(null);
    }
    return () => {
      if (controllerRef.current?.scope === scope) {
        controllerRef.current.controller.dispose();
        controllerRef.current = null;
      }
    };
  }, [scope, backendReady]);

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
    if (!session || !backendReady) return;
    let active = true;
    window.orkworks.readGitChanges({ sessionId: session.id, kind: "bases" }).then(result => {
      if (!active) return;
      const b = result as GitChangeBases;
      setBases(b);
      setBaseError(null);
      const saved = pendingRestoreRef.current;
      if (saved && saved.comparison === "branch") {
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
  }, [session?.id, refresh, backendReady]);

  useEffect(() => {
    if (!session || !backendReady || (comparison === "branch" && (!comparisonBase || branchChanged))) return;
    let active = true;
    const requestBranch = sessionBranchRef.current;
    const requestScope = scope;
    setState(old => ({
      key, capture: old?.key === key && old.sourceScope === requestScope ? old.capture : null,
      error: null, loading: true,
      sourceScope: requestScope,
    }));
    window.orkworks.readGitChanges({
      sessionId: session.id,
      kind: "capture",
      comparison,
      ...(comparison === "branch" ? { baseRef: comparisonBase } : {}),
      ...(comparison === "branch" && comparisonCommit ? { commitOid: comparisonCommit } : {}),
    }).then(result => {
      if (!active || scopeRef.current !== requestScope) return;
      if ("kind" in result && result.kind === "captureUnavailable") {
        // No new capture means no evidence tying an older snapshot to the receipt.
        if (comparison !== "uncommitted" || scopeRef.current !== requestScope || !validExtendedEligibility(result.extendedEligibility)) {
          throw new Error(result.error);
        }
        setState({key, capture: null,
          error: result.error, loading: false, eligibility: result.extendedEligibility, sourceScope: requestScope});
        return;
      }
      const c = result as GitChangesCapture;
      const eligibility = comparison === "uncommitted" && scopeRef.current === requestScope && validExtendedEligibility(c.extendedEligibility)
        ? {eligibility: c.extendedEligibility} : {};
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
        setState({ key, capture: c, error: null, loading: false, sourceScope: requestScope, ...eligibility });
        setSelected(c.files[0]?.path ?? null);
        return;
      }

      if (comparison === "branch") {
        setBranchCommits({ baseRef: comparisonBase, sessionBranch: requestBranch, commits: c.commits ?? [], limited: Boolean(c.commitsLimited) });
      }
      setState({ key, capture: c, error: null, loading: false, sourceScope: requestScope, ...eligibility });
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
      if (!active || scopeRef.current !== requestScope) return;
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
        capture: /source changed|Session unavailable|No available|Worktree unavailable|not in the current branch comparison/i.test(error) ? null : old?.key === key && old.sourceScope === requestScope ? old.capture : null,
        error,
        loading: false,
        sourceScope: requestScope,
      }));
    });
    return () => { active = false; };
  }, [session?.id, comparison, comparisonBase, comparisonCommit, refresh, key, backendReady]);

  useEffect(() => {
    if (!session || !backendReady || !capture || !file) return;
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
  }, [session?.id, patchKey, backendReady]);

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
  const beginExtended = () => {
    const eligibility = current?.eligibility;
    if (!session || !backendReady || comparison !== "uncommitted" || current?.loading ||
      !validExtendedEligibility(eligibility) || controllerRef.current || extendedActive) return;
    cancelPendingRestore(false);
    setState(old => old ? {...old, eligibility: undefined, error: null, sourceScope: scope} : old);
    const controller = startExtendedInspection({
      sessionId: session.id, eligibility,
      read: request => window.orkworks.readGitChanges(request),
      onUpdate: update => {
        if (scopeRef.current !== scope) return;
        setExtendedUi({scope, update});
        if (update.phase === "failed") {
          controllerRef.current = null;
          setState(old => old?.sourceScope === scope ? {...old,
            capture: update.reason === "stale" ? null : old.capture,
            error: update.error, eligibility: update.retryReceipt ? eligibility : undefined} : old);
        } else if (update.phase === "observed" && !["running", "cancelling"].includes(update.view.status)) {
          controllerRef.current = null;
          const c = update.view.capture;
          if ((update.view.status === "complete" || update.view.status === "partial") &&
            c && isCaptureMatchingSelection(c, session.id, "uncommitted", "", "")) {
            setState({key, capture: c, error: null, loading: false, sourceScope: scope});
            setSelected(old => {
              if (old && c.files.some(f => f.path === old)) return old;
              if (old) fileHeading.current?.focus({preventScroll:true});
              return c.files[0]?.path ?? null;
            });
          } else {
            const error = update.view.status === "cancelled" ? "Longer inspection cancelled."
              : "Longer inspection unavailable; refresh.";
            setState(old => old?.sourceScope === scope ? {...old, error} : old);
          }
        }
      },
    });
    controllerRef.current = {scope, controller};
  };
  const refreshChanges = () => {
    cancelPendingRestore(false);
    setExtendedUi(null);
    setRefresh(n => n + 1);
  };
  const choose = (value: GitComparison) => { cancelPendingRestore(); setComparison(value); setCommitOid(""); setSelected(null); };
  const chooseBase = (value: string) => { cancelPendingRestore(); setBaseRef(value); setCommitOid(""); setBranchCommits(null); setSelected(null); };
  const chooseCommit = (value: string) => { cancelPendingRestore(); setCommitOid(value); setSelected(null); };
  const chooseFile = (path: string) => { cancelPendingRestore(); setSelected(path); };
  const name = (path: string) => path.split("/").at(-1) || path;
  const folder = (path: string) => path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "Repository root";
  const totals = (added: number, removed: number) => <span className="git-changes-totals"><span className="git-added">+{added}</span> <span className="git-removed">−{removed}</span></span>;
  const baselineText = comparisonBaselineLabel(comparison, baseRef, capture);
  return <section className="git-changes" aria-label="Git changes">
    <header className="git-changes-header"><div><h2 ref={heading} data-shell-page-heading tabIndex={-1}>Changes</h2>
      <p className="git-changes-branch"><GitBranch size={14} aria-hidden="true" />{capture?.branch ?? session?.branch ?? "No branch"}</p></div>
    </header>
    <div className="git-changes-toolbar">
    <label>Comparison<select data-git-comparison value={comparison} onChange={e => choose(e.target.value as GitComparison)}>
      <option value="uncommitted">Uncommitted changes</option><option value="branch">Branch changes</option>
    </select></label>
    {comparison === "branch" && <>
      <label>Base branch<select data-git-base value={baseRef} onChange={e => chooseBase(e.target.value)}>
        <option value="">Choose a base branch</option>{bases?.refs.map(ref => <option key={ref} value={ref}>{ref.replace(/^refs\/(heads|remotes)\//, "")}</option>)}
      </select></label>
      <label>Commit<select data-git-commit value={commitOid} disabled={!baseRef || !activeCommits?.commits.length} onChange={e => chooseCommit(e.target.value)}>
        <option value="">All branch changes</option>
        {activeCommits?.commits.map(commit => <option key={commit.oid} value={commit.oid}>{commitOptionLabel(commit)}</option>)}
      </select></label>
    </>}
      <div className="git-changes-refresh"><span>{capture ? `Updated ${new Date(capture.capturedAt).toLocaleTimeString()}` : "No capture yet"}</span>
        <button type="button" data-git-refresh disabled={!session || !backendReady || current?.loading || extendedActive} onClick={refreshChanges}><RefreshCw size={14} aria-hidden="true" />Refresh</button></div>
    </div>
    {comparison === "branch" && <div className="git-changes-local-refs">Local refs; no fetch performed.{bases?.limited && " Ref list limited to 500 entries."}{activeCommits?.limited && " Commit list limited to 100 commits."}</div>}
    {comparison === "branch" && capture?.commitOid && <div className="git-changes-commit-summary" data-git-commit-summary>
      <strong>{shortOid(capture.commitOid)} · {capture.commitSubject ?? "(no subject)"}</strong>
      <span>{baselineText}</span>
    </div>}
    <details className="git-changes-details"><summary>Comparison details</summary>
      <dl><dt>Worktree</dt><dd className="git-changes-subject">{capture?.worktree ?? session?.worktreeBinding?.root ?? session?.repoRoot ?? session?.cwd}</dd>
      <dt>Source</dt><dd>{gitLocationLabel(capture ? capture.gitContextSource : session?.gitContextSource)}</dd>
      <dt>Baseline</dt><dd className="git-changes-baseline">{baselineText}</dd>
      {capture && <><dt>Commits</dt><dd>{shortOid(capture.baselineOid)} → {comparison === "branch" ? shortOid(capture.commitOid ?? capture.headOid) : "working tree"}{comparison === "branch" && ` · base tip ${shortOid(capture.baseOid)}`}{capture.commitOid && ` · branch HEAD ${shortOid(capture.headOid)}`}</dd></>}
      <dt>Scope</dt><dd>Worktree and branch changes may include other sessions’ work. Worktree reads describe a capture interval.</dd></dl>
    </details>
    <div className="git-changes-status">
      {!session && <p role="status">Select a session to inspect its changes.</p>}
      {session && !backendReady && <p role="status">Changes unavailable while disconnected.</p>}
      {!extendedActive && !current?.loading && validExtendedEligibility(current?.eligibility) &&
        <div className="git-changes-extended">
          <button type="button" data-git-extended-start onClick={beginExtended}>Inspect longer (60-second budget)</button>
          <span>Uses one inspection slot. Directory rename operations can be delayed until inspection releases the directory. If eligibility expires, Refresh to retry.</span>
        </div>}
      {extended && extended.phase !== "failed" && <div className="git-changes-extended">
        <span role="status" data-git-extended-status>
          {extended.phase === "starting" ? "Starting longer inspection..."
            : extended.phase === "cancelling" || extendedView?.status === "cancelling" ? "Cancelling; waiting for inspection work to stop"
            : extendedView?.status === "running" ? "Inspecting longer..."
            : `Longer inspection ${extendedView?.status}`}
          {extendedView && ` ? ${Math.floor(extendedView.elapsedMs / 1000)} seconds elapsed ? Started ${new Date(extendedView.startedAt).toLocaleTimeString()}`}
          {extendedView?.finishedAt && ` ? Finished ${new Date(extendedView.finishedAt).toLocaleTimeString()}`}
          {extendedActive && capture && ` ? Showing capture from ${new Date(capture.capturedAt).toLocaleTimeString()}.`}
        </span>
        {extendedActive && <button type="button" data-git-extended-cancel
          disabled={extended.phase === "cancelling" || extendedView?.status === "cancelling"}
          onClick={() => controllerRef.current?.controller.cancel()}>Cancel</button>}
      </div>}
      {roundTripNotice && <p role="status" data-round-trip-notice>{roundTripNotice}</p>}
      {comparison === "branch" && <>
      {bases?.unavailableReason && <p role="status">{bases.unavailableReason}</p>}
      {baseError && <p role="alert">{baseError}</p>}
      </>}
    {current?.loading && <p role="status">Loading changes…</p>}
    {current?.error && <p role="alert">{current.error}{capture && ` Showing capture from ${new Date(capture.capturedAt).toLocaleTimeString()}.`}</p>}
    {capture?.notice && <p role="status">{capture.notice}</p>}
    {capture?.partial && !capture.notice && <p role="status">Partial comparison; some content and totals are unavailable.</p>}
    </div>
    {capture && <div className="git-changes-browser">
      <nav className="git-changes-file-list" aria-label="Changed files"><div className="git-changes-file-list-header">
      <h3 ref={fileHeading} tabIndex={-1}>Changed files <span>{capture.files.length}{capture.partial ? " shown" : ""}</span></h3>
      {capture.partial ? <span className="git-changes-count">Totals unavailable</span> : totals(capture.files.reduce((n,f) => n+(f.additions??0),0),capture.files.reduce((n,f) => n+(f.deletions??0),0))}</div>
      <label className="git-changes-filter"><Search size={14} aria-hidden="true" /><span className="sr-only">Filter changed files</span><input type="search" placeholder="Filter files…" value={filter} onChange={e => setFilter(e.target.value)} /></label>
      {!capture.files.length && <p>{capture.partial ? "Comparison incomplete; refresh or inspect in your coding tool." : comparison === "branch" ? (capture.commitOid ? "No committed file changes in this commit." : "No committed branch changes since the merge base.") : "No net uncommitted changes against HEAD."}</p>}
      {!!capture.files.length && !visibleFiles.length && <p role="status">No files match “{filter}”.</p>}
      <ul className="git-changes-files">{visibleFiles.map(f => <li key={f.id}><button type="button" aria-pressed={f.id === file?.id}
        aria-label={`${f.status}: ${f.oldPath ? `${f.oldPath} → ` : ""}${f.path}${f.additions !== null ? `, +${f.additions} −${f.deletions}` : ""}`} onClick={() => chooseFile(f.path)}>
        <span className="git-changes-file-status" title={f.status} aria-hidden="true">{f.status.slice(0,1)}</span>
        <span className="git-changes-file-name"><strong>{name(f.path)}</strong><small>{f.oldPath ? `${f.oldPath} → ${f.path}` : folder(f.path)}</small></span>
        {f.additions !== null && totals(f.additions,f.deletions ?? 0)}
      </button></li>)}</ul>
      </nav>
      <section className="git-changes-file" aria-label="Selected file diff">{file ? <>
        <header className="git-changes-file-header"><div><h3>{name(file.path)}</h3><p>{file.oldPath ? `${file.oldPath} → ${file.path}` : file.path}</p></div>
          {file.additions !== null && totals(file.additions,file.deletions ?? 0)}
          <div className="git-changes-mode" role="group" aria-label="Diff layout">{(["unified","split"] as const).map(mode => <button key={mode} type="button" data-diff-mode={mode} aria-pressed={diffMode === mode} onClick={() => setDiffMode(mode)}>{mode === "unified" ? "Unified" : "Split"}</button>)}</div>
        </header>
        <div className="git-changes-file-content" ref={patchScroller} onScroll={event => {
          // Loading removes the patch and can emit a browser-generated scroll reset.
          if (!text?.result?.patch) return;
          const scroller = event.currentTarget;
          readingPosition.current = { key: viewKey, top: scroller.scrollTop, left: scroller.scrollLeft };
        }}>
        {!text && <p role="status">Loading patch…</p>}{text?.error && <p role="alert">{text.error}</p>}
        {text?.result?.notice && <p>{text.result.notice}</p>}
        {/* Keep the same file's revealed row count while its replacement patch loads. */}
        <GitDiff
          key={viewKey}
          patch={text?.result?.patch ?? ""}
          path={file.path}
          mode={diffMode}
          minVisibleRows={minVisibleRows}
          onVisibleRowsChange={rows => { visibleRowsRef.current = rows; }}
        />
        {text?.result && !text.result.patch && !text.result.notice && <p>No text patch for this change.</p>}
        </div>
      </> : <p>Select a changed file to inspect its diff.</p>}</section>
    </div>}
  </section>;
}
