import { isSessionAlive } from "../sessionRuntimeState";
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { ArrowLeft, ChevronRight, FileText, GitBranch, History, MessageCircle, Star, StarOff } from "lucide-react";
import { getSessionWorkflowObservations, getSummaryLog } from "../api";
import type { ManagedWorktreeRemoveResult, PlanDocumentKind, ResumeStrategy, SessionAction, SessionAttention, SessionInfo, SummaryLogEntry, WorkflowObservationEntry } from "../api";
import AutoArchiveWarningBanner from "./AutoArchiveWarningBanner";
import type { HarnessConfig } from "../harnessTypes";
import { nativeVoicePresentation } from "../nativeVoicePresentation";
import { sessionCodingTool, sessionProviderContext } from "../sessionProviderContext";
import { startAbortablePolling, type AbortablePoller } from "../sessionPolling";
import { sessionAttentionStatus } from "../sessionSort";
import {
  attentionAccessibleLabel,
  attentionLabel,
  attentionTone,
  detailActionZone,
  lifecyclePhaseLabel,
  lastActivityTimestamp,
  liveAttentionReason,
  memoryStateLabel,
  minDelay,
  nextRelativeTimeRefreshMs,
  peonPrivacyBlockedNotice,
  peonTimeoutNotice,
  relativeTime,
  sourceWithConfidence,
  workPhaseLabel,
} from "../labels";
import { pushToast } from "../feedback";
import { useSessionDetailActions } from "../useSessionDetailActions";
import { ordinaryContinuationBlockReason, worktreeTransferSource } from "../ordinaryContinuation";
import {
  activityLabel,
  attentionBadgeText,
  attentionProvenance,
  changesMenuText,
  gitDirtyState,
  enrichmentNotice,
  fileCountLabel,
  gitSourceLabel,
  recordedGitPath,
  sessionStateLabel,
} from "../sessionDetailPresentation";
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import DetailField from "./DetailField";
import EmptyState from "./EmptyState";
import SourceBadge from "./SourceBadge";
import {
  ActivityHistory,
  GitChangeTotals,
  ManagedWorktreeCleanupBanner,
  ManagedWorktreeRemovedNotice,
  PeonDiagnosticsGrid,
  WorkflowObservationsList,
} from "./SessionDetailSections";
import StatusIndicator from "./StatusIndicator";
import ResumeChooser from "./ResumeChooser";
import SessionTitleEditor from "./SessionTitleEditor";
import SessionAttentionOverrideControl from "./SessionAttentionOverrideControl";
import CodexDiagnostics from "./CodexDiagnostics";
import PeonCaptureInspector from "./PeonCaptureInspector";
import BranchDocumentSteps from "./BranchDocumentSteps";

const DEBUG_ATTENTION_OPTIONS: SessionAttention[] = ["working", "idle", "needs_you", "blocked", "failed", "capped"];

interface SessionDetailPanelProps {
  sessions: SessionInfo[];
  visibleSessionId: string | null;
  captureSelectionId?: string | null;
  harnesses: HarnessConfig[];
  resumingSessionIds?: ReadonlySet<string>;
  onResumeSession: (id: string, strategy?: ResumeStrategy) => void;
  onContinueInFreshSession?: (session: SessionInfo) => void;
  onResumeWarningOpenChange?: (open: boolean) => void;
  onApplyDebugAttention: (id: string, attention: SessionAttention, message?: string) => void;
  onOpenSettings: () => void;
  onReviewPlan?: (kind?: PlanDocumentKind) => void;
  onPreviewPlan?: (kind: PlanDocumentKind) => void;
  onReviewChanges?: () => void;
  onRequestPlanReview?: (sessionId: string) => Promise<void>;
  onOpenRecommendation?: (id: string) => void;
  showDebugMetadata: boolean;
  workspaceIdentity?: string;
  onTitleUpdated?: () => void;
  actionsEnabled?: boolean;
  onSessionAction?: (id: string, action: SessionAction, token: string) => Promise<void>;
  onRemoveManagedWorktree?: (id: string, token: string) => Promise<ManagedWorktreeRemoveResult | void>;
}

function SessionDetailPanel({ sessions, visibleSessionId, captureSelectionId, harnesses, resumingSessionIds, onResumeSession, onContinueInFreshSession, onResumeWarningOpenChange, onApplyDebugAttention, onOpenSettings, showDebugMetadata, onReviewChanges, onReviewPlan, onPreviewPlan, onRequestPlanReview, onOpenRecommendation, workspaceIdentity, onTitleUpdated, actionsEnabled = true, onSessionAction, onRemoveManagedWorktree }: Readonly<SessionDetailPanelProps>) {
  const [debugAttention, setDebugAttention] = useState<SessionAttention>("working");
  const [debugMessage, setDebugMessage] = useState("");
  const pendingReviews = useRef(new Set<string>());
  const [reviewingSessionId, setReviewingSessionId] = useState<string | null>(null);
  const [{ entries: summaryLog, status: summaryLogStatus, sessionId: summaryLogSessionId }, setSummaryLog] = useState<{
    entries: SummaryLogEntry[];
    status: "loading" | "ready" | "unavailable";
    sessionId: string | null;
  }>({ entries: [], status: "loading", sessionId: null });
  const [workflowObservations, setWorkflowObservations] = useState<WorkflowObservationEntry[]>([]);
  const [workflowObservationsUnavailable, setWorkflowObservationsUnavailable] = useState(false);
  const [workflowObservationsSessionId, setWorkflowObservationsSessionId] = useState<string | null>(null);
  const [activitySessionId, setActivitySessionId] = useState<string | null>(null);
  const [documentStepsSessionId, setDocumentStepsSessionId] = useState<string | null>(null);
  const activityButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const menuFocus = useRef<"activity" | "back" | null>(null);
  const active = sessions.find((s) => s.id === visibleSessionId);
  const { isActionPending, isRemovingWorktree, runDetailAction, runRemoveManagedWorktree, openManagedWorktreeInVsCode } =
    useSessionDetailActions({ active, workspaceIdentity, actionsEnabled, onSessionAction, onRemoveManagedWorktree });
  const [openInfoId, setOpenInfoId] = useState<string | null>(null);
  if (openInfoId !== null && openInfoId !== active?.id) setOpenInfoId(null);
  // Keep the disclosure mounted through a pending refresh without retaining old document data.
  const showDocumentSteps = !!active && (
    !!active.planDocuments || (active.enrichment?.state === "pending" && documentStepsSessionId === active.id)
  );
  const nextDocumentStepsSessionId = showDocumentSteps ? active.id : null;
  if (documentStepsSessionId !== nextDocumentStepsSessionId) {
    setDocumentStepsSessionId(nextDocumentStepsSessionId);
  }
  const showingActivity = !!active && activitySessionId === active.id;
  if (showingActivity && openInfoId !== null) setOpenInfoId(null);
  // An inspected subject change must never restore the previous subject's subpage.
  if (activitySessionId !== null && activitySessionId !== active?.id) setActivitySessionId(null);
  useLayoutEffect(() => {
    if (menuFocus.current === "back" && showingActivity) backButton.current?.focus();
    else if (menuFocus.current === "activity") activityButton.current?.focus();
    menuFocus.current = null;
  }, [showingActivity]);
  const now = useStableRelativeTimeNow(useCallback((currentNow: Date) => {
    if (!active) return null;
    let nextRefresh = nextRelativeTimeRefreshMs(active.peonLastInference, currentNow);
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.lastActivityAt, currentNow));
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.lastOutputAt, currentNow));
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.summaryObservedAt, currentNow));
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.created_at, currentNow));
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.archivedAt ?? undefined, currentNow));
    // The aged Capped display (#1082) must advance at its own boundaries —
    // an inactive capped session updates none of the other timestamps.
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.usageLimitLatchedAt, currentNow));
    nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(active.usageLimitEvidence?.observedAt, currentNow));
    return nextRefresh;
  }, [active?.id, active?.peonLastInference, active?.lastActivityAt, active?.lastOutputAt, active?.summaryObservedAt, active?.created_at, active?.archivedAt, active?.usageLimitLatchedAt, active?.usageLimitEvidence?.observedAt]));

  // Only the Activity subpage uses checkpoints. Reset synchronously when
  // opening, leaving, or switching subjects so no old history can paint.
  const summaryLogSubjectId = showingActivity ? active.id : null;
  if (summaryLogSubjectId !== summaryLogSessionId) {
    setSummaryLog({ entries: [], status: "loading", sessionId: summaryLogSubjectId });
  }
  if (active && active.id !== workflowObservationsSessionId) {
    setWorkflowObservationsSessionId(active.id);
    setWorkflowObservations([]);
    setWorkflowObservationsUnavailable(false);
  }

  const summaryLogPollerRef = useRef<AbortablePoller | null>(null);
  const workflowObservationsPollerRef = useRef<AbortablePoller | null>(null);
  const lastTriggeredActivityRef = useRef<{ id: string; lastActivityAt?: string } | null>(null);

  useEffect(() => {
    if (!summaryLogSubjectId) return;
    let current = true;
    const sessionId = summaryLogSubjectId;
    const poller = startAbortablePolling(async (signal) => {
      const markUnavailable = () => {
        if (!current) return;
        setSummaryLog(previous => previous.sessionId === sessionId
          ? { ...previous, status: "unavailable" }
          : previous);
      };
      // Stopping the poller after cleanup also aborts, but current is already false.
      signal.addEventListener("abort", markUnavailable, { once: true });
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (!current || signal.aborted) return;
        const entries = await getSummaryLog(baseUrl, sessionId, { signal });
        if (current && !signal.aborted) {
          setSummaryLog(previous => previous.sessionId === sessionId
            ? { entries, status: "ready", sessionId }
            : previous);
        }
      } catch {
        if (!signal.aborted) markUnavailable();
      } finally {
        signal.removeEventListener("abort", markUnavailable);
      }
    }, 5_000, 10_000);
    summaryLogPollerRef.current = poller;
    return () => {
      current = false;
      poller.stop();
      if (summaryLogPollerRef.current === poller) summaryLogPollerRef.current = null;
    };
  }, [summaryLogSubjectId]);

  useEffect(() => {
    if (!active || !showDebugMetadata) return;
    let current = true;
    const sessionId = active.id;
    const poller = startAbortablePolling(async (signal) => {
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (!current || signal.aborted) return;
        const observations = await getSessionWorkflowObservations(baseUrl, sessionId, { signal });
        if (!current || signal.aborted) return;
        setWorkflowObservations(observations);
        setWorkflowObservationsUnavailable(false);
      } catch {
        // What was read before stays; an unreadable list must not look empty.
        if (current) setWorkflowObservationsUnavailable(true);
      }
    }, 5_000, 10_000);
    workflowObservationsPollerRef.current = poller;
    return () => {
      current = false;
      poller.stop();
      if (workflowObservationsPollerRef.current === poller) workflowObservationsPollerRef.current = null;
    };
  }, [active?.id, showDebugMetadata]);

  useEffect(() => {
    if (!active) {
      lastTriggeredActivityRef.current = null;
      return;
    }
    const previous = lastTriggeredActivityRef.current;
    lastTriggeredActivityRef.current = { id: active.id, lastActivityAt: active.lastActivityAt };
    // The visible pollers above fetch immediately; only coalesce subsequent
    // lastActivityAt advances onto the currently running single-flight pollers.
    if (previous?.id === active.id && previous.lastActivityAt !== active.lastActivityAt) {
      summaryLogPollerRef.current?.trigger();
      workflowObservationsPollerRef.current?.trigger();
    }
  }, [active?.id, active?.lastActivityAt]);

  if (!active) {
    return <EmptyState message="Select an agent session to see details." />;
  }

  const attn = sessionAttentionStatus(active);
  const tone = attentionTone(attn);
  const { tag: sourceTag, confidence: sourceConfidence } = attentionProvenance(active, attn);
  const activityAt = lastActivityTimestamp(active);
  const activityText = activityAt ? `${activityLabel(active, activityAt)} ${relativeTime(activityAt, now)}` : "Activity unavailable";
  const summaryTime = relativeTime(active.summaryObservedAt, now);
  const summaryConfidence = active.summaryConfidence != null && active.summaryConfidence >= 0 && active.summaryConfidence <= 1
    ? active.summaryConfidence : undefined;
  const recordedPath = recordedGitPath(active);
  const gitPath = recordedPath || active.cwd;
  const gitSource = gitSourceLabel(active, recordedPath);
  const hasGitContext = !!(active.repoRoot || active.branch);
  const gitDetailsCurrent = !active.enrichment || active.enrichment.state === "ready";
  const providerContext = sessionProviderContext(active);
  const voice = nativeVoicePresentation(sessionCodingTool(active), harnesses);
  const folder = active.cwd.split("/").pop() || active.cwd;
  const timeoutNotice = peonTimeoutNotice(active);
  const blockedNotice = peonPrivacyBlockedNotice(active);
  const actionZone = detailActionZone(active, tone);
  const waitReason = liveAttentionReason(active, attn);
  const badgeText = attentionBadgeText(active, attn, waitReason, now);

  const transfer = worktreeTransferSource(active);
  const continuationBlock = transfer ? null : ordinaryContinuationBlockReason(active);
  const promoteContinuation = attn === "capped" && !continuationBlock;
  const continuationButton = onContinueInFreshSession && (
    <button key="continue-fresh" type="button" className="session-menu-item" data-continue-fresh-session
      disabled={!actionsEnabled || !!continuationBlock}
      title={transfer ? "Review before stopping Codex" : continuationBlock || "Open an editable handover for a fresh session"}
      onClick={() => onContinueInFreshSession(active)}>
      <span className="session-menu-icon"><History size={16} aria-hidden="true" /></span>
      <span className="session-menu-text">
        <span className="session-menu-label">{transfer ? "Transfer worktree to Claude Code" : "Continue in fresh session"}</span>
        <span className="session-menu-description">
          {transfer ? "Review the note, stop Codex and confirm background work has ended." : continuationBlock ? "Unavailable for this session" : promoteContinuation
            ? "Review the handover and choose another coding tool before starting."
            : "Open Start with a compact handover (≤ 8 KiB)"}
        </span>
      </span>
      <ChevronRight size={14} aria-hidden="true" />
    </button>
  );

  const provenanceItems: ReactNode[] = [];
  if (sourceTag) {
    provenanceItems.push(
      <SourceBadge key="source" source={sourceTag}>
        {sourceWithConfidence(sourceTag, sourceConfidence)}
      </SourceBadge>,
    );
  }
  if (active.peonLastInference) {
    provenanceItems.push(
      <span key="peon" className="peon-value">
        Peon observed {relativeTime(active.peonLastInference, now) || active.peonLastInference}
      </span>,
    );
  }
  const memoryState = memoryStateLabel(active.memoryState);
  if (memoryState) provenanceItems.push(<span key="memory">{memoryState}</span>);

  const isPendingForActive = isActionPending(active.id);
  const isRemovingWorktreeForActive = isRemovingWorktree(active.id);
  const managedWorktree = active.managedWorktree ?? null;
  const managedWorktreeRemoved = managedWorktree?.cleanupStatus === "removed";
  const changesText = changesMenuText(hasGitContext, managedWorktreeRemoved, managedWorktree?.branch);
  const managedWorktreeNeedsCleanup =
    managedWorktree?.cleanupStatus === "retained_dirty"
    || managedWorktree?.cleanupStatus === "removal_failed";
  const showAutoArchiveWarning = active.sessionState === "active" && !active.favorited && !!active.autoArchiveWarning;

  return (
    <div className="session-detail" data-attention={tone}>
      {!showingActivity && active.sessionState && (
        <div className="detail-favorite-bar">
          <button
            type="button"
            className={`detail-favorite-button${active.favorited ? " detail-favorite-button--active" : ""}`}
            data-session-favorite
            aria-pressed={Boolean(active.favorited)}
            disabled={!actionsEnabled || !onSessionAction || !active.sessionActionToken || isPendingForActive}
            onClick={() => runDetailAction(active.favorited ? "unfavorite" : "favorite")}
          >
            {active.favorited ? <StarOff size={14} aria-hidden="true" /> : <Star size={14} aria-hidden="true" />}
            <span>{active.favorited ? "Favorited" : "Favorite"}</span>
          </button>
        </div>
      )}
      {!showingActivity && showAutoArchiveWarning && active.autoArchiveWarning && (
        <AutoArchiveWarningBanner
          key={active.autoArchiveWarning.scheduledAt}
          scheduledAt={active.autoArchiveWarning.scheduledAt}
          variant="detail"
          disabled={!actionsEnabled || !onSessionAction || !active.sessionActionToken || isPendingForActive}
          onKeep={() => runDetailAction("favorite")}
          onArchiveNow={() => runDetailAction("archive")}
        />
      )}
      {!showingActivity && managedWorktree && managedWorktreeNeedsCleanup && (
        <ManagedWorktreeCleanupBanner
          session={active}
          worktree={managedWorktree}
          actionsEnabled={actionsEnabled}
          actionPending={isPendingForActive}
          removing={isRemovingWorktreeForActive}
          canOpenInVsCode={!!workspaceIdentity}
          canRestore={active.sessionState === "archived" && !!onSessionAction}
          onOpenInVsCode={openManagedWorktreeInVsCode}
          onReviewChanges={onReviewChanges}
          onAction={runDetailAction}
          onRemove={onRemoveManagedWorktree ? runRemoveManagedWorktree : undefined}
        />
      )}
      {!showingActivity && managedWorktree && managedWorktreeRemoved && (
        <ManagedWorktreeRemovedNotice worktree={managedWorktree} />
      )}
      {!showingActivity && managedWorktree?.hookNote && (
        <div className="managed-worktree-hook-note" role="status" data-managed-worktree-hook-note>
          {managedWorktree.hookNote}
        </div>
      )}
      {showingActivity ? (
        <button type="button" className="session-menu-back" data-session-menu-back ref={backButton}
          onClick={() => { menuFocus.current = "activity"; setActivitySessionId(null); }}>
          <ArrowLeft size={14} aria-hidden="true" /> Session menu
        </button>
      ) : (
        <nav className="session-menu" aria-label="Session navigation">
          {promoteContinuation && continuationButton}
          {(!showDocumentSteps || (active.hasOpenablePlan && !active.planDocuments?.steps.some(step => step.available))) && <button type="button" className="session-menu-item" data-session-plan
            disabled={!active.hasOpenablePlan || !onReviewPlan}
            title={active.hasOpenablePlan ? "Review this session's plan" : "No available plan for this session"}
            onClick={() => onReviewPlan?.()}>
            <span className="session-menu-icon"><FileText size={16} aria-hidden="true" /></span>
            <span className="session-menu-text"><span className="session-menu-label">Plan</span>
              <span className="session-menu-description">{active.hasOpenablePlan ? "Available for review" : "No plan available"}</span></span>
            <ChevronRight size={14} aria-hidden="true" />
          </button>}
          <button type="button" className="session-menu-item" data-review-changes
            disabled={!(active.repoRoot || active.branch) || !onReviewChanges || managedWorktreeRemoved}
            title={changesText.title}
            onClick={onReviewChanges}>
            <span className="session-menu-icon"><GitBranch size={16} aria-hidden="true" /></span>
            <span className="session-menu-text"><span className="session-menu-label">Changes</span>
              <span className="session-menu-description">{changesText.description}</span></span>
            {active.changedFiles != null && !managedWorktreeRemoved && <span className="session-menu-count" title={gitDetailsCurrent ? "Uncommitted files in this worktree, shared by its sessions" : "Recorded uncommitted files in this worktree; may be out of date"}>{fileCountLabel(active.changedFiles)}</span>}
            <ChevronRight size={14} aria-hidden="true" />
          </button>
          <button type="button" className="session-menu-item" data-session-activity ref={activityButton}
            onClick={() => { menuFocus.current = "back"; setActivitySessionId(active.id); }}>
            <span className="session-menu-icon"><History size={16} aria-hidden="true" /></span>
            <span className="session-menu-text"><span className="session-menu-label">Activity</span>
              <span className="session-menu-description">Recent session checkpoints · {activityText}</span></span>
            <ChevronRight size={14} aria-hidden="true" />
          </button>
          {!promoteContinuation && continuationButton}
        </nav>
      )}
      {!showingActivity && active.enrichment && active.enrichment.state !== "ready" && (
        <p className="detail-muted" role="status">
          {enrichmentNotice(active.enrichment.state)}
        </p>
      )}
      {!showingActivity && showDocumentSteps && onReviewPlan && <BranchDocumentSteps key={active.id}
        sessionId={active.id} documents={active.planDocuments} onOpen={kind => onReviewPlan(kind)} onPreview={onPreviewPlan}
        onRetry={() => onTitleUpdated?.()}
        onReset={async recoveryId => { try { await window.orkworks.resetSavedPlanDocuments(active.id, recoveryId); } finally { onTitleUpdated?.(); } }}
        onUseLatest={async (kind, selectionId) => { await window.orkworks.useLatestPlanDocument(active.id, kind, selectionId); onTitleUpdated?.(); }} />}
      {!showingActivity && actionZone.kind === "resume" && !managedWorktreeRemoved && (
        <div className="detail-actions">
          <ResumeChooser key={active.id} pending={resumingSessionIds?.has(active.id)} options={actionZone.options} onWarningOpenChange={onResumeWarningOpenChange} onSelect={option => onResumeSession(active.id, option.strategy)} />
          {actionZone.note && <div className="detail-resume-note">{actionZone.note}</div>}
        </div>
      )}
      {!showingActivity && <>
        {active.conflictWarning && (
          <div className="conflict-warning">&#x26A0; {active.conflictWarning}</div>
        )}
        {blockedNotice && (
          <div
            className="peon-privacy-blocked-notice"
            role="status"
            data-peon-privacy-blocked={blockedNotice.reason}
          >
            <div className="peon-privacy-blocked-copy">
              <strong>{blockedNotice.title}</strong>
              <span>{blockedNotice.message}</span>
            </div>
            <button type="button" onClick={onOpenSettings}>{blockedNotice.actionLabel}</button>
          </div>
        )}
        {timeoutNotice && (
          <div className="peon-timeout-warning" role="alert">
            <div>{timeoutNotice.message}</div>
            <button type="button" onClick={onOpenSettings}>Open provider settings</button>
          </div>
        )}
      <details className="session-info" key={active.id}
        onToggle={event => setOpenInfoId(event.currentTarget.open ? active.id : null)}>
        <summary>Session info</summary>
      <div className="detail-facts">
        <div className="detail-attention-context">
          <div className="detail-situation-top">
            <span className="detail-badge" data-attention={tone}>
              <StatusIndicator tone={tone} label={attentionAccessibleLabel(attn, waitReason)} /><span>{badgeText}</span>
            </span>
            <span className="detail-situation-time" title={activityAt}>{activityText}</span>
          </div>
          {/* Keep attention authority separate from the current-summary snapshot. */}
          <div className="detail-provenance">
            {provenanceItems.map((item, i) => (
              <Fragment key={i}>
                {i > 0 && <span className="detail-provenance-sep">·</span>}
                {item}
              </Fragment>
            ))}
          </div>
          {active.recommendation && <p className="detail-muted">{active.recommendation}</p>}
          {actionZone.kind === "cue" && <p className="detail-muted">{actionZone.text}</p>}
        </div>
        <section className="detail-task-summary" aria-label="Recorded task summary">
          <h3 className="session-detail-label detail-context-heading">Recorded task summary</h3>
          {active.summary?.trim() ? <>
            <p className="detail-summary-text">{active.summary}</p>
            <div className="detail-provenance">
              {active.summarySource
                ? <SourceBadge source={active.summarySource}>{sourceWithConfidence(active.summarySource, summaryConfidence)}</SourceBadge>
                : <span>Source unavailable</span>}
              {summaryTime && <span title={active.summaryObservedAt}>Observed {summaryTime}</span>}
            </div>
          </> : <p className="detail-muted">No task summary recorded.</p>}
        </section>
        <section className="detail-git-context" aria-label="Git location">
          <h3 className="session-detail-label detail-context-heading">Git location</h3>
          <p className="detail-muted">{managedWorktreeRemoved ? "Recorded worktree (removed)" : gitSource}</p>
          <p className="detail-git-path" title={gitPath}>{gitPath}</p>
          {hasGitContext && (
            <div className="detail-fact-git">
              <span className="git-branch-chip">
                <GitBranch size={11} aria-hidden="true" />
                <span>{active.branch || "Git repository"}</span>
              </span>
              {active.isWorktree && <span className="git-worktree-tag">worktree</span>}
              {!managedWorktreeRemoved && (
                <span className="git-state" data-state={gitDirtyState(active, gitDetailsCurrent)}>
                  {active.dirty == null ? "Status unavailable" : <>{!gitDetailsCurrent && "Last recorded "}{active.dirty ? "dirty" : "clean"}</>}
                </span>
              )}
            </div>
          )}
          <GitChangeTotals session={active} worktreeRemoved={managedWorktreeRemoved} hasGitContext={hasGitContext} detailsCurrent={gitDetailsCurrent} />
        </section>
        {active.hasOpenablePlan && onReviewPlan && !active.planDocuments?.steps.some(step => step.available) && (
          <div className="detail-actions">
              {isSessionAlive(active) && (
                <button
                  type="button"
                  className={`resume-option${reviewingSessionId === active.id ? " resume-option--unavailable" : ""}`}
                  disabled={reviewingSessionId === active.id}
                  onClick={() => {
                    if (pendingReviews.current.has(active.id)) return;
                    pendingReviews.current.add(active.id);
                    setReviewingSessionId(active.id);
                    void (onRequestPlanReview ?? ((id: string) => window.orkworks.requestPlanReview(id)))(active.id)
                      .catch((error: unknown) => pushToast("error", error instanceof Error ? error.message : "Couldn't request review."))
                      .finally(() => {
                        pendingReviews.current.delete(active.id);
                        setReviewingSessionId((id) => id === active.id ? null : id);
                      });
                  }}
                >
                  <span className="resume-option-icon"><MessageCircle size={14} aria-hidden="true" /></span>
                  <span className="resume-option-body">
                    <span className="resume-option-label">
                      {reviewingSessionId === active.id ? "Requesting review…" : "Request independent review"}
                    </span>
                    <span className="resume-option-sub">Asks a separate subagent to check it, when the tooling supports one</span>
                  </span>
                </button>
              )}
          </div>
        )}
        <h3 className="session-detail-label detail-context-heading detail-metadata-heading">Session metadata</h3>
        {workspaceIdentity && isSessionAlive(active) && (
          <SessionAttentionOverrideControl
            key={`status-override:${active.id}`}
            sessionId={active.id}
            workspaceIdentity={workspaceIdentity}
            attention={active.attention}
            observedStatus={active.observedStatus}
            attentionSource={active.attentionSource}
            onUpdated={onTitleUpdated}
          />
        )}
        {workspaceIdentity && <SessionTitleEditor key={`title:${active.id}`} sessionId={active.id} title={active.label} workspaceIdentity={workspaceIdentity} onUpdated={onTitleUpdated} />}
        <div className="detail-facts-grid">
          <DetailField className="detail-fact" label="Directory" valueTitle={active.cwd}>
            {folder}
          </DetailField>
          <DetailField className="detail-fact" label="Provider state">
            {providerContext.providerState}
          </DetailField>
          <DetailField className="detail-fact" label="Coding tool">
            {providerContext.codingTool}
          </DetailField>
          <DetailField className="detail-fact" label="Model">
            {providerContext.model}
            <span className="session-detail-value-sub">{providerContext.modelProvider}</span>
          </DetailField>
          {active.lifecycle === "alive" && active.lastOutputAt && Number.isFinite(Date.parse(active.lastOutputAt)) && (
            <DetailField className="detail-fact detail-terminal-output" label="Last terminal output"
              valueTitle={new Date(active.lastOutputAt).toLocaleString()}>
              <time dateTime={active.lastOutputAt}>{relativeTime(active.lastOutputAt, now)}</time>
            </DetailField>
          )}
          {voice && (
            <DetailField className="detail-fact" label="Voice">
              {voice.label}
              <span className="session-detail-value-sub">{voice.detail}</span>
            </DetailField>
          )}
          {active.sessionState !== undefined && <DetailField className="detail-fact" label="Session state">
            {sessionStateLabel(active.sessionState)}
            {active.favorited === true && <span className="session-detail-value-sub">Favorited (protected from auto-cleanup)</span>}
            {active.archivedAt && <span className="session-detail-value-sub">Archived {relativeTime(active.archivedAt, now) || active.archivedAt}</span>}
            {active.sessionStateError && <span className="session-detail-value-sub">{active.sessionStateError}</span>}
          </DetailField>}
          {managedWorktree && <DetailField className="detail-fact detail-fact--wide" label="Managed worktree" valueTitle={managedWorktree.root}>
            {managedWorktree.branch}
            <span className="session-detail-value-sub">
              Base: {managedWorktree.baseRef} · Status: {managedWorktree.cleanupStatus.replace("_", " ")}
            </span>
          </DetailField>}
          {active.continuationLineage && (() => {
            const lineage = active.continuationLineage;
            const predecessor = sessions.find(entry => entry.id === lineage.predecessorSessionId);
            return (
              <DetailField className="detail-fact detail-fact--wide" label="Continuation lineage">
                <span>Continuation #{lineage.continuationIndex}</span>
                <span className="session-detail-value-sub">
                  From {predecessor?.label || lineage.predecessorSessionId}
                  {" · "}Handover {lineage.handoverDigest.slice(0, 12)}
                </span>
              </DetailField>
            );
          })()}
          {attn === "capped" && active.usageLimitEvidence && (
            <DetailField className="detail-fact detail-fact--wide usage-limit-evidence" label="Capped evidence">
              <span className="usage-limit-evidence-row">{active.usageLimitEvidence.matchedRow}</span>
              <span className="session-detail-value-sub usage-limit-evidence-meta">
                Pattern &ldquo;{active.usageLimitEvidence.pattern}&rdquo; · {active.usageLimitEvidence.source === "raw_scan_buffer" ? "raw scan buffer" : "line snapshot"}
                {active.usageLimitEvidence.observedAt
                  ? ` · ${relativeTime(active.usageLimitEvidence.observedAt, now) || active.usageLimitEvidence.observedAt}`
                  : ""}
              </span>
            </DetailField>
          )}
          {showDebugMetadata && (
            <>
              <DetailField className="detail-fact" label="Work phase">
                {workPhaseLabel(active.workPhase)}
              </DetailField>
              <DetailField className="detail-fact" label="Lifecycle">
                {lifecyclePhaseLabel(active.lifecyclePhase)}
              </DetailField>
              {active.finalObservedStatus && <DetailField className="detail-fact" label="Final attention">
                {attentionLabel(active.finalObservedStatus)}
              </DetailField>}
              <DetailField className="detail-fact detail-fact--id" label="OrkWorks session ID">
                {active.id}
              </DetailField>
              <DetailField className="detail-fact detail-fact--id" label="Harness session ID">
                {active.resume?.harnessSessionId ?? "Not captured"}
              </DetailField>
              {isSessionAlive(active) && (
                <DetailField className="detail-fact" label="Debug attention injection">
                  <div className="debug-injection">
                    <select
                      className="debug-injection-select"
                      value={debugAttention}
                      onChange={(e) => setDebugAttention(e.target.value as SessionAttention)}
                    >
                      {DEBUG_ATTENTION_OPTIONS.map((value) => (
                        <option key={value} value={value}>{attentionLabel(value)}</option>
                      ))}
                    </select>
                    {debugAttention === "capped" && (
                      <input
                        type="text"
                        className="debug-injection-message"
                        placeholder="Reset hint (optional)"
                        value={debugMessage}
                        onChange={(e) => setDebugMessage(e.target.value)}
                      />
                    )}
                    <button
                      type="button"
                      className="debug-injection-apply"
                      onClick={() => onApplyDebugAttention(active.id, debugAttention, debugMessage.trim() || undefined)}
                    >
                      Inject
                    </button>
                  </div>
                </DetailField>
              )}
              <PeonDiagnosticsGrid diagnostics={active.peonDiagnostics} />
              {openInfoId === active.id && actionsEnabled && workspaceIdentity && captureSelectionId === active.id
                && active.lifecycle === "alive" && active.lifecyclePhase === "active" && active.sessionState === "active"
                && active.created_at && (
                  <Fragment key={JSON.stringify([workspaceIdentity, active.id, active.created_at])}>
                  {sessionCodingTool(active)==="codex" && <CodexDiagnostics
                    subject={{ workspaceIdentity, sessionId: active.id, createdAt: active.created_at }} />}
                  <PeonCaptureInspector key={JSON.stringify([workspaceIdentity, active.id, active.created_at])}
                    subject={{ workspaceIdentity, sessionId: active.id, createdAt: active.created_at }} />
                  </Fragment>
              )}
              {workflowObservationsUnavailable && <p role="status" className="detail-muted">Workflow observations are unavailable right now.</p>}
              {workflowObservations.length > 0 && <WorkflowObservationsList entries={workflowObservations} now={now} />}
            </>
          )}
        </div>

      </div>
      </details>
      </>}
      {/* Activity contains durable checkpoints for this subject only. */}
      {showingActivity && (
        <ActivityHistory entries={summaryLog} status={summaryLogStatus} now={now} onOpenRecommendation={onOpenRecommendation} />
      )}


    </div>
  );
}

export default SessionDetailPanel;
