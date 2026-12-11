import { gitLocationLabel } from "../gitLocationLabel";
import { isSessionAlive } from "../sessionRuntimeState";
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { AlertTriangle, ArrowLeft, ChevronRight, ExternalLink, FileText, GitBranch, History, MessageCircle, Star, StarOff, Trash2 } from "lucide-react";
import { getSessionWorkflowObservations, getSummaryLog } from "../api";
import type { ManagedWorktreeRemoveResult, SessionAction, SessionAttention, SessionInfo, SummaryLogEntry, WorkflowObservationEntry } from "../api";
import AutoArchiveWarningBanner from "./AutoArchiveWarningBanner";
import type { HarnessConfig } from "../harnessTypes";
import { nativeVoicePresentation } from "../nativeVoicePresentation";
import { sessionCodingTool, sessionProviderContext } from "../sessionProviderContext";
import { startAbortablePolling, type AbortablePoller } from "../sessionPolling";
import { sessionAttentionStatus } from "../sessionSort";
import {
  attentionAccessibleLabel,
  attentionDetailLabel,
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
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import DetailField from "./DetailField";
import EmptyState from "./EmptyState";
import SourceBadge from "./SourceBadge";
import StatusIndicator from "./StatusIndicator";
import ResumeChooser from "./ResumeChooser";
import SessionTitleEditor from "./SessionTitleEditor";
import SessionAttentionOverrideControl from "./SessionAttentionOverrideControl";
import PeonCaptureInspector from "./PeonCaptureInspector";
import BranchDocumentSteps from "./BranchDocumentSteps";
import type { PlanDocumentKind } from "../api";

const DEBUG_ATTENTION_OPTIONS: SessionAttention[] = ["working", "idle", "needs_you", "blocked", "failed", "capped"];

interface SessionDetailPanelProps {
  sessions: SessionInfo[];
  visibleSessionId: string | null;
  captureSelectionId?: string | null;
  harnesses: HarnessConfig[];
  resumingSessionIds?: ReadonlySet<string>;
  onResumeSession: (id: string, strategy?: import("../api").ResumeStrategy) => void;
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

function SessionDetailPanel({ sessions, visibleSessionId, captureSelectionId, harnesses, resumingSessionIds, onResumeSession, onResumeWarningOpenChange, onApplyDebugAttention, onOpenSettings, showDebugMetadata, onReviewChanges, onReviewPlan, onPreviewPlan, onRequestPlanReview, onOpenRecommendation, workspaceIdentity, onTitleUpdated, actionsEnabled = true, onSessionAction, onRemoveManagedWorktree }: SessionDetailPanelProps) {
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
  const [workflowObservationsSessionId, setWorkflowObservationsSessionId] = useState<string | null>(null);
  const [activitySessionId, setActivitySessionId] = useState<string | null>(null);
  const [documentStepsSessionId, setDocumentStepsSessionId] = useState<string | null>(null);
  const [pendingActionSessionIds, setPendingActionSessionIds] = useState<Set<string>>(() => new Set());
  const [removingWorktreeSessionIds, setRemovingWorktreeSessionIds] = useState<Set<string>>(() => new Set());
  const activityButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);
  const menuFocus = useRef<"activity" | "back" | null>(null);
  const active = sessions.find((s) => s.id === visibleSessionId);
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
        if (current && !signal.aborted) setWorkflowObservations(observations);
      } catch {
        if (current && !signal.aborted) setWorkflowObservations([]);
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
  const suppressUserCappedSource = attn === "capped" && active.attentionSource === "user";
  const sourceTag = suppressUserCappedSource
    ? undefined
    : (active.attentionSource ?? active.metadataSource);
  const sourceConfidence = suppressUserCappedSource
    ? undefined
    : (active.attentionSource === undefined ? active.metadataConfidence : active.attentionConfidence);
  const activityAt = lastActivityTimestamp(active);
  const activityLabel = activityAt === active.lastOutputAt ? "Last output"
    : activityAt === active.lastActivityAt ? "Last activity"
    : activityAt === active.peonLastInference ? "Last Peon observation" : "Created";
  const activityText = activityAt ? `${activityLabel} ${relativeTime(activityAt, now)}` : "Activity unavailable";
  const summaryTime = relativeTime(active.summaryObservedAt, now);
  const summaryConfidence = active.summaryConfidence != null && active.summaryConfidence >= 0 && active.summaryConfidence <= 1
    ? active.summaryConfidence : undefined;
  const recordedGitPath = active.managedWorktree?.cleanupStatus === "removed" ? active.managedWorktree.root
    : active.worktreeBinding?.root || active.repoRoot || active.managedWorktree?.root;
  const gitPath = recordedGitPath || active.cwd;
  // A failed Git lookup can retain its effective-directory source but omit the
  // resolved root. Never attribute the launch-directory fallback to that source.
  const gitSourceLabel = !recordedGitPath ? "Launch directory (Git location unavailable)"
    : active.worktreeBinding ? (active.gitContextSource === "agent" ? gitLocationLabel("agent") : "Recorded worktree binding")
    : active.repoRoot ? (active.gitContextSource ? `Git root from ${gitLocationLabel(active.gitContextSource).toLowerCase()}` : "Repository location")
    : "Recorded managed worktree";
  const hasGitContext = !!(active.repoRoot || active.branch);
  const gitDetailsCurrent = !active.enrichment || active.enrichment.state === "ready";
  const providerContext = sessionProviderContext(active);
  const voice = nativeVoicePresentation(sessionCodingTool(active), harnesses);
  const folder = active.cwd.split("/").pop() || active.cwd;
  const timeoutNotice = peonTimeoutNotice(active);
  const blockedNotice = peonPrivacyBlockedNotice(active);
  const actionZone = detailActionZone(active, tone);
  // A harness-wide projected Capped state must not read as this session's
  // own evidence (issue #1083): the badge says so explicitly.
  const cappedInherited = attn === "capped" && active.usageLimitInherited === true;
  // The latch is sticky until the next input/recheck; once its timestamp is
  // old, the verbatim hint must not read as a present-tense fact (issue
  // #1082): the badge reports when the limit was detected instead.
  const cappedAge =
    attn === "capped" ? relativeTime(active.usageLimitLatchedAt, now) : "";
  const waitReason = liveAttentionReason(active, attn);
  const cappedHeader =
    attn === "capped" && cappedAge ? `Capped · detected ${cappedAge}` : attentionDetailLabel(attn, waitReason);
  const cappedBadgeText = cappedInherited
    ? active.usageLimitResetHint
      ? `${cappedHeader} · ${active.usageLimitResetHint} · inherited from another session`
      : `${cappedHeader} · inherited from another session`
    : attn === "capped" && active.usageLimitResetHint
      ? `${cappedHeader} · ${active.usageLimitResetHint}`
      : cappedHeader;
  // The sidecar holds a resumed session's usage-limit determination open;
  // until fresh output settles it, the displayed attention is unverified
  // (issue #1081). One-shot: the backend field stays true only until it was
  // shown once, so this indicator clears without frontend bookkeeping.
  const badgeText = active.capacityCheckPending === true
    ? `${cappedBadgeText} · Checking capacity`
    : cappedBadgeText;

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

  const isPendingForActive = pendingActionSessionIds.has(active.id);
  const isRemovingWorktreeForActive = removingWorktreeSessionIds.has(active.id);
  const managedWorktree = active.managedWorktree ?? null;
  const managedWorktreeRemoved = managedWorktree?.cleanupStatus === "removed";
  const managedWorktreeNeedsCleanup =
    managedWorktree?.cleanupStatus === "retained_dirty"
    || managedWorktree?.cleanupStatus === "removal_failed";
  const runDetailAction = (action: SessionAction) => {
    if (!active || !active.sessionActionToken || !onSessionAction || !actionsEnabled || pendingActionSessionIds.has(active.id)) return;
    const targetId = active.id;
    setPendingActionSessionIds((current) => new Set(current).add(targetId));
    void onSessionAction(targetId, action, active.sessionActionToken)
      .catch((error: unknown) => pushToast("error", error instanceof Error ? error.message : "Session action failed. Refresh and try again."))
      .finally(() => {
        setPendingActionSessionIds((current) => {
          if (!current.has(targetId)) return current;
          const next = new Set(current);
          next.delete(targetId);
          return next;
        });
      });
  };
  const runRemoveManagedWorktree = () => {
    if (!active || !active.sessionActionToken || !onRemoveManagedWorktree || !actionsEnabled || removingWorktreeSessionIds.has(active.id)) return;
    const targetId = active.id;
    setRemovingWorktreeSessionIds((current) => new Set(current).add(targetId));
    void onRemoveManagedWorktree(targetId, active.sessionActionToken)
      .then((result) => {
        if (!result) return;
        if (result.managedWorktree?.cleanupStatus === "removed") {
          pushToast("info", "Managed worktree removed. Git branch preserved.");
        } else {
          pushToast(
            "error",
            result.managedWorktree?.cleanupNote || "Managed worktree could not be removed.",
          );
        }
      })
      .catch((error: unknown) => {
        pushToast("error", error instanceof Error ? error.message : "Couldn't remove managed worktree.");
      })
      .finally(() => {
        setRemovingWorktreeSessionIds((current) => {
          if (!current.has(targetId)) return current;
          const next = new Set(current);
          next.delete(targetId);
          return next;
        });
      });
  };
  const openManagedWorktreeInVsCode = () => {
    if (!workspaceIdentity) return;
    void window.orkworks.openSessionApp(workspaceIdentity, active.id, "vscode")
      .catch((error: unknown) => {
        pushToast("error", error instanceof Error ? error.message : "Couldn't open worktree in VS Code.");
      });
  };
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
        <section
          className={`managed-worktree-banner managed-worktree-banner--${managedWorktree.cleanupStatus === "removal_failed" ? "error" : "warning"}`}
          role="status"
          data-managed-worktree-banner={managedWorktree.cleanupStatus}
        >
          <div className="managed-worktree-banner-header">
            <AlertTriangle size={14} aria-hidden="true" />
            <strong>{managedWorktree.cleanupStatus === "removal_failed" ? "Worktree cleanup failed" : "Dirty worktree"}</strong>
          </div>
          <p className="managed-worktree-banner-copy">
            {managedWorktree.cleanupNote || "This managed worktree still has uncommitted changes and was kept on disk."}
          </p>
          <p className="managed-worktree-banner-meta" title={managedWorktree.root}>
            Branch <code>{managedWorktree.branch}</code> · <code>{managedWorktree.root}</code>
          </p>
          <div className="managed-worktree-banner-actions">
            {workspaceIdentity && (
              <button
                type="button"
                data-managed-worktree-vscode
                disabled={!actionsEnabled}
                onClick={openManagedWorktreeInVsCode}
              >
                <ExternalLink size={12} aria-hidden="true" />
                Open in VS Code
              </button>
            )}
            {onReviewChanges && (
              <button
                type="button"
                data-managed-worktree-changes
                disabled={!(active.repoRoot || active.branch)}
                onClick={onReviewChanges}
              >
                <GitBranch size={12} aria-hidden="true" />
                Changes
              </button>
            )}
            {active.sessionState === "archived" && onSessionAction && (
              <button
                type="button"
                data-managed-worktree-restore
                disabled={!actionsEnabled || !active.sessionActionToken || isPendingForActive}
                onClick={() => runDetailAction("restore")}
              >
                Restore to Closed
              </button>
            )}
            {onRemoveManagedWorktree && (
              <button
                type="button"
                data-managed-worktree-remove
                disabled={!actionsEnabled || !active.sessionActionToken || isRemovingWorktreeForActive}
                onClick={runRemoveManagedWorktree}
              >
                <Trash2 size={12} aria-hidden="true" />
                {isRemovingWorktreeForActive ? "Removing worktree…" : "Remove worktree"}
              </button>
            )}
          </div>
        </section>
      )}
      {!showingActivity && managedWorktree && managedWorktreeRemoved && (
        <section
          className="managed-worktree-banner managed-worktree-banner--removed"
          role="status"
          data-managed-worktree-banner="removed"
        >
          <div className="managed-worktree-banner-header">
            <GitBranch size={14} aria-hidden="true" />
            <strong>Managed worktree removed</strong>
          </div>
          <p className="managed-worktree-banner-copy">
            This managed worktree was removed on archive. Git branch <code>{managedWorktree.branch}</code> is preserved in the repository. Resume, Changes, and Review are unavailable after worktree removal.
          </p>
        </section>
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
            title={managedWorktreeRemoved
              ? `Managed worktree was removed on archive; Git branch ${managedWorktree?.branch ?? ""} is preserved in the repository.`
              : active.repoRoot || active.branch
                ? "Inspect this worktree and committed branch changes"
                : "No available Git context for this session"}
            onClick={onReviewChanges}>
            <span className="session-menu-icon"><GitBranch size={16} aria-hidden="true" /></span>
            <span className="session-menu-text"><span className="session-menu-label">Changes</span>
              <span className="session-menu-description">{managedWorktreeRemoved ? "Worktree removed on archive" : active.repoRoot || active.branch ? "Worktree and branch diff" : "Git context unavailable"}</span></span>
            {active.changedFiles != null && !managedWorktreeRemoved && <span className="session-menu-count" title={gitDetailsCurrent ? "Uncommitted files in this worktree, shared by its sessions" : "Recorded uncommitted files in this worktree; may be out of date"}>{active.changedFiles} {active.changedFiles === 1 ? "file" : "files"}</span>}
            <ChevronRight size={14} aria-hidden="true" />
          </button>
          <button type="button" className="session-menu-item" data-session-activity ref={activityButton}
            onClick={() => { menuFocus.current = "back"; setActivitySessionId(active.id); }}>
            <span className="session-menu-icon"><History size={16} aria-hidden="true" /></span>
            <span className="session-menu-text"><span className="session-menu-label">Activity</span>
              <span className="session-menu-description">Recent session checkpoints · {activityText}</span></span>
            <ChevronRight size={14} aria-hidden="true" />
          </button>
        </nav>
      )}
      {!showingActivity && active.enrichment && active.enrichment.state !== "ready" && (
        <p className="detail-muted" role="status">
          {active.enrichment.state === "pending" ? "Checking Git and documents…"
            : active.enrichment.state === "unavailable" ? "Some Git or document information is unavailable"
            : "Git and document information may be out of date"}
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
          <p className="detail-muted">{managedWorktreeRemoved ? "Recorded worktree (removed)" : gitSourceLabel}</p>
          <p className="detail-git-path" title={gitPath}>{gitPath}</p>
          {hasGitContext && (
            <div className="detail-fact-git">
              <span className="git-branch-chip">
                <GitBranch size={11} aria-hidden="true" />
                <span>{active.branch || "Git repository"}</span>
              </span>
              {active.isWorktree && <span className="git-worktree-tag">worktree</span>}
              {!managedWorktreeRemoved && (
                <span className="git-state" data-state={!gitDetailsCurrent || active.dirty == null ? "unknown" : active.dirty ? "dirty" : "clean"}>
                  {active.dirty == null ? "Status unavailable" : <>{!gitDetailsCurrent && "Last recorded "}{active.dirty ? "dirty" : "clean"}</>}
                </span>
              )}
            </div>
          )}
          {managedWorktreeRemoved ? <p className="detail-muted">Worktree removed; no live Git totals.</p>
            : !hasGitContext ? <p className="detail-muted">Git context unavailable.</p>
            : active.changedFiles != null && (
              <p className="git-changed" title={gitDetailsCurrent
                ? "Live uncommitted changes in this worktree, including staged edits and new files. Shared by sessions using this worktree."
                : "Last recorded uncommitted changes in this worktree. May be out of date; shared by sessions using this worktree."}>
                {gitDetailsCurrent ? "Worktree changes:" : "Recorded worktree changes:"} {active.changedFiles} {active.changedFiles === 1 ? "file" : "files"}
                {active.lineChanges && ` · +${active.lineChanges.additions} −${active.lineChanges.deletions}`}
              </p>
            )}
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
          {voice && (
            <DetailField className="detail-fact" label="Voice">
              {voice.label}
              <span className="session-detail-value-sub">{voice.detail}</span>
            </DetailField>
          )}
          {active.sessionState !== undefined && <DetailField className="detail-fact" label="Session state">
            {active.sessionState === "archived" ? "Archived" : active.sessionState === "closed" ? "Closed" : active.sessionState === "active" ? "Active" : "Unavailable"}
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
              <div className="peon-diagnostics">
                <div className="peon-diagnostics-title">Peon diagnostics</div>
                <dl className="peon-diagnostics-grid">
                  <div>
                    <dt>Scheduler state</dt>
                    <dd>{active.peonDiagnostics?.schedulerState ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Reason</dt>
                    <dd>{active.peonDiagnostics?.reason ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Last attempt</dt>
                    <dd>{active.peonDiagnostics?.lastAttemptAt ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Last successful inference</dt>
                    <dd>{active.peonDiagnostics?.lastSuccessfulInferenceAt ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Provider ID</dt>
                    <dd>{active.peonDiagnostics?.providerId ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Provider model</dt>
                    <dd>{active.peonDiagnostics?.providerModel ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Attempt count</dt>
                    <dd>{active.peonDiagnostics?.attemptCount ?? "Unavailable"}</dd>
                  </div>
                  <div>
                    <dt>Error summary</dt>
                    <dd>{active.peonDiagnostics?.errorSummary ?? "—"}</dd>
                  </div>
                  <div>
                    <dt>Accepted observations</dt>
                    <dd>{active.peonDiagnostics?.observationCount ?? "Unavailable"}</dd>
                  </div>
                </dl>
              </div>
              {openInfoId === active.id && actionsEnabled && workspaceIdentity && captureSelectionId === active.id
                && active.lifecycle === "alive" && active.lifecyclePhase === "active" && active.sessionState === "active"
                && active.created_at && (
                  <PeonCaptureInspector key={JSON.stringify([workspaceIdentity, active.id, active.created_at])}
                    subject={{ workspaceIdentity, sessionId: active.id, createdAt: active.created_at }} />
              )}
              {workflowObservations.length > 0 && (
                <div className="detail-workflow-observations">
                  <div className="detail-workflow-observations-title">Workflow observations</div>
                  <ul className="detail-workflow-observations-list">
                    {workflowObservations.map((entry) => (
                      <li key={entry.id} className="detail-workflow-observations-item">
                        <span className="detail-workflow-observations-time">
                          {relativeTime(entry.observedAt, now) || entry.observedAt}
                        </span>
                        <span className="detail-workflow-observations-kind">{entry.kind}</span>
                        <span className="detail-workflow-observations-description">{entry.description}</span>
                        <span className="detail-workflow-observations-impact">{entry.reportedImpact} impact</span>
                        <SourceBadge source={entry.source}>
                          {sourceWithConfidence(entry.source, entry.confidence)}
                        </SourceBadge>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </>
          )}
        </div>

      </div>
      </details>
      </>}
      {/* Activity contains durable checkpoints for this subject only. */}
      {showingActivity && (
        <div className="detail-task-history">
          <h3 className="detail-task-history-title">Activity</h3>
          {summaryLogStatus === "loading" && <p className="detail-muted">Loading activity checkpoints…</p>}
          {summaryLogStatus === "ready" && summaryLog.length === 0 && (
            <p className="detail-muted">No activity checkpoints available.</p>
          )}
          {summaryLogStatus === "unavailable" && (
            <p className="detail-muted" role="status">
              {summaryLog.length > 0 ? "Could not refresh activity checkpoints." : "Could not load activity checkpoints."}
            </p>
          )}
          <ul className="detail-task-history-list">
            {summaryLog.map((entry, i) => (
              <li key={i} className="detail-task-history-item">
                <span className="detail-task-history-time">
                  {relativeTime(entry.timestamp, now) || entry.timestamp}
                </span>
                <span className="detail-task-history-summary">{entry.summary}</span>
                {entry.recommendationId && (
                  <button
                    className="detail-task-history-recommendation"
                    type="button"
                    onClick={() => onOpenRecommendation?.(entry.recommendationId!)}
                  >
                    Recommendation {entry.recommendationId.replace(/^recommendation-/, "").slice(0, 8)}
                  </button>
                )}
                <SourceBadge source={entry.source}>
                  {sourceWithConfidence(entry.source, entry.confidence ?? undefined)}
                </SourceBadge>
              </li>
            ))}
          </ul>
        </div>
      )}


    </div>
  );
}

export default SessionDetailPanel;
