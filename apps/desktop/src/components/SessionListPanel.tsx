import { isHistoricalSession } from "../sessionRuntimeState";
import { Fragment, cloneElement, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { Check, Clock, LoaderCircle, MoreHorizontal, Star } from "lucide-react";
import type { SessionAction, SessionInfo, WorkspaceInfo } from "../api";
import type { ActionsSourceStatus } from "../actionsOverview";
import { formatAutoArchiveRemaining, nextAutoArchiveCountdownRefreshMs } from "../autoArchiveWarning";
import type { HarnessConfig } from "../harnessTypes";
import { sessionAttentionStatus } from "../sessionSort";
import { harnessDisplayName, sessionCodingTool } from "../sessionProviderContext";
import { groupSessionList, nextSessionGroupRefreshMs } from "../sessionGroups";
import { buildDeleteConfirmationMessage } from "../deleteConfirmation";
import { filterSessionsForList, SESSION_LIST_FILTER_LABELS, sessionJumpLocation, type SessionListFilter } from "../sessionJump";
import {
  VOCAB,
  attentionAccessibleLabel,
  attentionReasonTitle,
  attentionRowLabel,
  attentionTone,
  isLoudTone,
  relativeTime,
  lastActivityTimestamp,
  liveAttentionReason,
  minDelay,
  nextRelativeTimeRefreshMs,
} from "../labels";
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import EmptyState from "./EmptyState";
import SessionStatusOverview from "./SessionStatusOverview";
import StatusIndicator from "./StatusIndicator";
import HarnessIcon from "./HarnessIcon";
import SessionContextMenu, { type SessionMenuAnchor } from "./SessionContextMenu";

const actionProgress: Record<SessionAction, string> = {
  close: "Closing…",
  archive: "Archiving…",
  restore: "Restoring…",
  delete: "Deleting…",
  favorite: "Favoriting…",
  unfavorite: "Updating…",
};

interface SessionListPanelProps {
  onAttentionUpdated?: () => void;
  workspace: WorkspaceInfo | null;
  workspaceGeneration?: number;
  sessions: SessionInfo[];
  /** The list holds running sessions; past ones are shown as pages elsewhere. */
  runningOnly?: boolean;
  sourceStatus?: ActionsSourceStatus;
  activeSessionId: string | null;
  unreadIds: ReadonlySet<string>;
  acknowledgedIds: ReadonlySet<string>;
  harnesses: HarnessConfig[];
  onSelectSession: (id: string) => void;
  filter?: SessionListFilter;
  onFilterChange?: (filter: SessionListFilter) => void;
  actionsEnabled?: boolean;
  onSessionAction?: (id: string, action: SessionAction, token: string) => Promise<void>;
  resumingSessionIds?: ReadonlySet<string>;
  onResumeSession?: (id: string) => void;
  onActivateSession: (visibleSessionId?: string) => void;
  onOpenWorkspace: () => void;
}

interface SessionListRowProps {
  onDismissPeon?: (sessionId: string, timestamp: string) => Promise<void>;
  session: SessionInfo;
  selected: boolean;
  isUnread: boolean;
  acknowledged: boolean;
  pendingAction: SessionAction | undefined;
  resuming: boolean;
  menuOpen: boolean;
  harnesses: HarnessConfig[];
  activityTime: string;
  activityTimestamp: string | undefined;
  archiveCountdown: string | null;
  itemRefs: Map<string, HTMLLIElement>;
  onSelect: (id: string) => void;
  onOpenMenu: (sessionId: string, x: number, y: number, invoker: HTMLElement | null) => void;
}

function recordedLocationDescription(session: SessionInfo): string {
  const { branch, worktrees } = sessionJumpLocation(session);
  return [branch?.trim() && `Recorded branch: ${branch.trim()}`,
    worktrees.length > 0 && `Recorded worktree${worktrees.length === 1 ? "" : "s"}: ${worktrees.join(", ")}`,
  ].filter(Boolean).join("; ");
}

function sameRecordedLocation(a: SessionInfo, b: SessionInfo): boolean {
  // Avoid splitting paths for enrichment-only updates; compare display text only when raw location changes.
  return (a.branch === b.branch && a.worktreeBinding?.root === b.worktreeBinding?.root
    && a.managedWorktree?.root === b.managedWorktree?.root)
    || recordedLocationDescription(a) === recordedLocationDescription(b);
}

function isContextMenuKey(event: React.KeyboardEvent): boolean {
  return event.key === "ContextMenu" || (event.shiftKey && event.key === "F10");
}

/** Filters that need ended sessions have no use in a list of running ones. */
const RUNNING_FILTERS: ReadonlySet<string> = new Set<SessionListFilter>(["all", "attention", "dirty_worktrees", "favorites"]);

function emptySessionsMessage(filter: SessionListFilter, hasSessions: boolean, runningOnly: boolean): string {
  if (runningOnly && !hasSessions) return "No running sessions. Select All sessions to see past ones.";
  if (filter === "attention") return "No matching sessions in the loaded list.";
  if (hasSessions) return "No sessions in this state.";
  return "No sessions yet. Select New session to get started.";
}

interface CloseWarning {
  id: string;
  createdAt: string;
  label: string;
  action: "close" | "archive" | "delete";
}

function formatSessionActionError(error: unknown): string {
  return error instanceof Error ? error.message : "Session action failed. Refresh and try again.";
}

function removePendingAction(
  current: ReadonlyMap<string, SessionAction>,
  sessionId: string,
): Map<string, SessionAction> {
  const next = new Map(current);
  next.delete(sessionId);
  return next;
}

function findActiveSession(orderedSessions: SessionInfo[], activeSessionId: string | null): SessionInfo | undefined {
  return orderedSessions.find((session) => session.id === activeSessionId);
}

function isArrowNavigationKey(key: string): key is "ArrowDown" | "ArrowUp" {
  return key === "ArrowDown" || key === "ArrowUp";
}

function openSessionMenuAtRow(
  e: React.KeyboardEvent<HTMLUListElement>,
  target: SessionInfo | undefined,
  itemRefs: Map<string, HTMLLIElement>,
  listEl: HTMLUListElement | null,
  openMenu: (sessionId: string, x: number, y: number, invoker: HTMLElement | null) => void,
) {
  if (!target) return;
  e.preventDefault();
  const row = itemRefs.get(target.id)?.getBoundingClientRect();
  openMenu(target.id, row?.left ?? 0, row?.bottom ?? 0, listEl);
}

function nextArrowSessionId(
  orderedSessions: SessionInfo[],
  currentId: string | null,
  key: "ArrowDown" | "ArrowUp",
): string | null {
  if (orderedSessions.length === 0) return null;
  const idx = orderedSessions.findIndex((s) => s.id === currentId);
  if (idx === -1) return orderedSessions[0].id;
  const next = key === "ArrowDown"
    ? Math.min(orderedSessions.length - 1, idx + 1)
    : Math.max(0, idx - 1);
  return orderedSessions[next].id;
}

function formatSessionArchiveCountdown(session: SessionInfo, now: Date): string | null {
  if (session.sessionState !== "active" || session.favorited || !session.autoArchiveWarning) {
    return null;
  }
  return formatAutoArchiveRemaining(
    session.autoArchiveWarning.scheduledAt,
    new Date(Math.max(now.getTime(), Date.now())),
  );
}

function renderWorktreeCleanupBadge(session: SessionInfo) {
  const cleanupStatus = session.managedWorktree?.cleanupStatus;
  if (cleanupStatus === "retained_dirty") {
    return (
      <span
        className="session-row-worktree-warning"
        data-managed-worktree-badge="retained_dirty"
        title={session.managedWorktree?.cleanupNote || `Managed worktree at ${session.managedWorktree?.root} has uncommitted changes`}
      >
        Dirty worktree
      </span>
    );
  }
  if (cleanupStatus === "removal_failed") {
    return (
      <span
        className="session-row-worktree-warning session-row-worktree-warning--error"
        data-managed-worktree-badge="removal_failed"
        title={session.managedWorktree?.cleanupNote || `Could not remove managed worktree at ${session.managedWorktree?.root}`}
      >
        Worktree cleanup failed
      </span>
    );
  }
  return null;
}

function renderRowOptionalBadges(session: SessionInfo, archiveCountdown: string | null) {
  return (
    <>
      {session.capacityCheckPending === true && (
        <span className="session-row-checking">Checking capacity</span>
      )}
      {archiveCountdown && (
        <span
          className="session-row-archive-warning"
          title={`Idle — closes and archives in ${archiveCountdown}`}
        >
          <Clock size={11} aria-hidden="true" />
          {archiveCountdown}
        </span>
      )}
      {renderWorktreeCleanupBadge(session)}
      {session.continuationLineage && (
        <span
          className="session-row-checking"
          data-continuation-badge
          title={`Continuation #${session.continuationLineage.continuationIndex} from ${session.continuationLineage.predecessorSessionId}`}
        >
          Cont. #{session.continuationLineage.continuationIndex}
        </span>
      )}
    </>
  );
}

function renderSessionRowSecondary(params: {
  session: SessionInfo;
  attn: ReturnType<typeof sessionAttentionStatus>;
  waitReason: ReturnType<typeof liveAttentionReason>;
  tone: ReturnType<typeof attentionTone>;
  attention: boolean;
  pendingAction: SessionAction | undefined;
  resuming: boolean;
  archiveCountdown: string | null;
  tool: string | undefined;
  activityTime: string;
  activityTimestamp: string | undefined;
}) {
  const {
    session: s, attn, waitReason, tone, attention, pendingAction, resuming,
    archiveCountdown, tool, activityTime, activityTimestamp,
  } = params;
  if (pendingAction || resuming) {
    return (
      <span role="status" className="session-row-progress">
        <LoaderCircle size={12} className="status-indicator-spin" aria-hidden="true" />
        {resuming ? "Resuming…" : actionProgress[pendingAction!]}
      </span>
    );
  }
  return (
    <>
      {attention && (
        <span
          className="session-row-attention"
          data-attention={tone}
          title={attentionReasonTitle(waitReason)}
        >
          {attentionRowLabel(attn, waitReason)}
          {attn === "capped" && s.usageLimitInherited === true ? " · inherited" : null}
        </span>
      )}
      {!attention && attn !== "neutral" && (
        <span className="session-row-activity" aria-hidden={tone !== "neutral"}>{attentionRowLabel(attn, waitReason)}</span>
      )}
      {renderRowOptionalBadges(s, archiveCountdown)}
      <span className="session-row-meta">
        <span className="session-row-tool" aria-hidden={!tool}>
          {tool && <HarnessIcon tool={tool} />}
        </span>
        <span className="session-row-time" title={activityTimestamp ? new Date(activityTimestamp).toLocaleString() : undefined}>{activityTime}</span>
      </span>
    </>
  );
}

export function areSessionListRowPropsEqual(prev: Readonly<SessionListRowProps>, next: Readonly<SessionListRowProps>): boolean {
  if (
    prev.onDismissPeon !== next.onDismissPeon ||
    prev.selected !== next.selected ||
    prev.isUnread !== next.isUnread ||
    prev.acknowledged !== next.acknowledged ||
    prev.pendingAction !== next.pendingAction ||
    prev.resuming !== next.resuming ||
    prev.menuOpen !== next.menuOpen ||
    prev.harnesses !== next.harnesses ||
    prev.activityTime !== next.activityTime ||
    prev.activityTimestamp !== next.activityTimestamp ||
    prev.archiveCountdown !== next.archiveCountdown ||
    prev.itemRefs !== next.itemRefs ||
    prev.onSelect !== next.onSelect ||
    prev.onOpenMenu !== next.onOpenMenu
  ) {
    return false;
  }
  if (prev.session === next.session) return true;
  const a = prev.session;
  const b = next.session;
  return (
    a.id === b.id &&
    a.label === b.label &&
    sameRecordedLocation(a, b) &&
    a.lifecycle === b.lifecycle &&
    a.sessionState === b.sessionState &&
    a.favorited === b.favorited &&
    a.managedWorktree?.cleanupStatus === b.managedWorktree?.cleanupStatus &&
    a.managedWorktree?.cleanupNote === b.managedWorktree?.cleanupNote &&
    a.continuationLineage?.continuationIndex === b.continuationLineage?.continuationIndex &&
    a.continuationLineage?.predecessorSessionId === b.continuationLineage?.predecessorSessionId &&
    a.terminalOutcome === b.terminalOutcome &&
    a.attention === b.attention &&
    a.lifecyclePhase === b.lifecyclePhase &&
    a.attentionSource === b.attentionSource &&
    a.attentionUpdatedAt === b.attentionUpdatedAt &&
    a.attentionReason === b.attentionReason &&
    a.usageLimitInherited === b.usageLimitInherited &&
    a.capacityCheckPending === b.capacityCheckPending &&
    a.harness === b.harness &&
    a.harnessId === b.harnessId
  );
}

// Pushed deltas retain unchanged session objects, and non-location enrichment/freshness churn
// does not affect list row visuals. Keep unaffected rows out of background renders
// so large histories do not delay terminal interaction.
// Pass the displayed age text so clock ticks only redraw labels that changed.
const SessionListRow = memo(function SessionListRow({
  onDismissPeon, session: s, selected, isUnread, acknowledged, pendingAction, resuming,
  menuOpen, harnesses, activityTime, activityTimestamp, archiveCountdown, itemRefs, onSelect, onOpenMenu,
}: Readonly<SessionListRowProps>) {
  const alertTime = s.attentionUpdatedAt;
  const [dismissing, setDismissing] = useState(false);
  const attn = sessionAttentionStatus(s);
  const waitReason = liveAttentionReason(s, attn);
  const tone = attentionTone(attn);
  const remembered = isHistoricalSession(s);
  // Unread is "changed since you looked" — a remembered session
  // can't change under you, so the signal is suppressed there.
  const unread = isUnread && !remembered;
  // A dead session can carry a failed tone now (terminal
  // outcome "error"), but remembered titles stay subordinate — the
  // icon is the signal, never the loud treatment.
  const attention = isLoudTone(tone) && !remembered;
  const loud = attention && !acknowledged;
  // Display name, never the raw harness id — ids leak into the
  // icon tooltip/aria-label otherwise.
  const tool = harnessDisplayName(harnesses, sessionCodingTool(s));
  const locationDescription = recordedLocationDescription(s);
  const setItemRef = useCallback((el: HTMLLIElement | null) => {
    if (el) itemRefs.set(s.id, el);
    else itemRefs.delete(s.id);
  }, [itemRefs, s.id]);
  return (
    <li
      ref={setItemRef}
      className={[
        "session-row",
        remembered ? "session-row--remembered" : "",
        unread ? "session-row--unread" : "",
        loud ? "session-row--loud" : "",
      ].filter(Boolean).join(" ")}
      data-session-id={s.id}
      data-selected={selected}
      aria-busy={!!pendingAction}
      data-attention={tone}
      onClick={() => onSelect(s.id)}
      onContextMenu={event => { event.preventDefault(); onOpenMenu(s.id, event.clientX, event.clientY, event.currentTarget.querySelector<HTMLButtonElement>(".session-row-more")); }}
      onKeyDown={event => {
        if (isContextMenuKey(event)) {
          event.preventDefault(); event.stopPropagation();
          const bounds = event.currentTarget.getBoundingClientRect();
          onOpenMenu(s.id, bounds.left, bounds.bottom, event.target as HTMLElement);
        }
      }}
    >
      <button type="button" className="session-row-select" tabIndex={-1} aria-pressed={selected}
        aria-description={locationDescription || undefined}>
      <StatusIndicator
        tone={tone}
        label={attentionAccessibleLabel(attn, waitReason)}
        variant={unread ? "unread" : "status"}
      />
      <span className="session-row-leading">
        <span className="session-row-primary">
          <span className="session-row-label" title={locationDescription ? `${s.label}\n${locationDescription}` : s.label}>{s.label}</span>
          {s.favorited === true && (
            <Star size={12} className="session-row-favorite" aria-label="Favorited" />
          )}
        </span>
      </span>
      <span className="session-row-secondary">
        {renderSessionRowSecondary({
          session: s,
          attn,
          waitReason,
          tone,
          attention,
          pendingAction,
          resuming,
          archiveCountdown,
          tool,
          activityTime,
          activityTimestamp,
        })}
      </span>
      </button>
      <div className="session-row-actions">
        {onDismissPeon && !remembered && s.lifecycle === "alive" && s.lifecyclePhase === "active" &&
          attn === "needs_you" && !s.attentionReason && s.attentionSource === "peon" && alertTime && Number.isFinite(Date.parse(alertTime)) &&
          <button type="button" className="session-row-dismiss" data-dismiss-peon
            aria-label={`Dismiss Peon alert for ${s.label}`} title="Dismiss Peon alert"
            disabled={dismissing || !!pendingAction || resuming}
            onClick={event => {
              event.stopPropagation();
              setDismissing(true);
              void onDismissPeon(s.id, alertTime).finally(() => setDismissing(false));
            }}>
            <Check size={16} aria-hidden="true" />
          </button>}

        <button type="button" className="session-row-more" tabIndex={-1} aria-label={`More actions for ${s.label}`} aria-haspopup="menu" aria-expanded={menuOpen}
          disabled={!!pendingAction}
          onClick={event => {
            event.stopPropagation();
            const bounds = event.currentTarget.getBoundingClientRect();
            onOpenMenu(s.id, bounds.left, bounds.bottom, event.currentTarget);
          }}><MoreHorizontal size={16} /></button>
      </div>
    </li>
  );
}, areSessionListRowPropsEqual);

function SessionListPanel({
  onAttentionUpdated,
  workspace,
  workspaceGeneration: workspaceEpoch = 0,
  sessions, runningOnly = false,
  sourceStatus = "unavailable",
  activeSessionId,
  unreadIds,
  acknowledgedIds,
  harnesses,
  onSelectSession,
  filter: controlledFilter,
  onFilterChange,
  actionsEnabled = true,
  onSessionAction,
  onResumeSession,
  resumingSessionIds,
  onActivateSession,
  onOpenWorkspace,
}: Readonly<SessionListPanelProps>) {
  const [localFilter, setLocalFilter] = useState<SessionListFilter>("all");
  const filter = controlledFilter ?? localFilter;
  const filterRef = useRef<HTMLSelectElement>(null);
  const actionInvoker = useRef<HTMLElement | null>(null);
  const menuRef = useRef<SessionMenuAnchor | null>(null);
  const workspaceGeneration = useRef(0);
  const [menu, setMenu] = useState<SessionMenuAnchor | null>(null);
  const [pending, setPending] = useState<ReadonlyMap<string, SessionAction>>(new Map());
  const [error, setError] = useState<string | CloseWarning | null>(null);
  // The controller can refresh before rejecting the action. Check the full
  // snapshot both when the warning arrives and on later session updates.
  useLayoutEffect(() => {
    if (!error || typeof error === "string") return;
    const target = sessions.find(s => s.id === error.id && s.created_at === error.createdAt);
    if (!target || target.sessionState === "archived" || target.sessionState === "closed") {
      setError(null);
    }
  }, [error, sessions]);
  const workspaceIdentity = workspace?.workspaceIdentity ?? workspace?.path;
  useEffect(() => { workspaceGeneration.current += 1; actionInvoker.current = null; menuRef.current = null; setMenu(null); setLocalFilter("all"); setError(null); setPending(new Map()); }, [workspaceIdentity, workspaceEpoch]);
  const listRef = useRef<HTMLUListElement | null>(null);
  const pendingArrow = useRef<{ id: string; timer: number } | null>(null);
  const takePendingArrow = useCallback(() => {
    const pending = pendingArrow.current;
    if (!pending) return undefined;
    pendingArrow.current = null;
    window.clearTimeout(pending.timer);
    return pending.id;
  }, []);
  useLayoutEffect(() => () => { takePendingArrow(); }, [workspaceIdentity, workspaceEpoch, filter, activeSessionId, takePendingArrow]);
  const focusFilterOnEmpty = useRef(false);
  const setListRef = useCallback((element: HTMLUListElement | null) => {
    if (!element) {
      takePendingArrow();
      if (listRef.current === document.activeElement) focusFilterOnEmpty.current = true;
    }
    listRef.current = element;
  }, [takePendingArrow]);
  const itemRefs = useRef<Map<string, HTMLLIElement>>(new Map());
  useLayoutEffect(() => {
    if (focusFilterOnEmpty.current) {
      focusFilterOnEmpty.current = false;
      if (filter === "attention" && !listRef.current && document.activeElement === document.body) filterRef.current?.focus();
    }
    const invoker = actionInvoker.current;
    if (!invoker) return;
    if (!invoker.isConnected) {
      if (document.activeElement === document.body) (listRef.current ?? filterRef.current)?.focus();
      actionInvoker.current = null;
    } else if (document.activeElement !== invoker && document.activeElement !== document.body) {
      actionInvoker.current = null;
    }
  });

  const revealInsets = useRef<{ list: HTMLUListElement; rootMargin: string } | null>(null);
  useEffect(() => {
    if (!activeSessionId) return;
    const el = itemRefs.current.get(activeSessionId);
    const list = listRef.current;
    if (!el || !list) return;
    // Match the short-sidebar media rule in App.css: both the sidebar and
    // list can scroll, so visibility inside the list alone is insufficient.
    const shortSidebar = matchMedia("(max-height: 480px)");
    // Outside list-focused browsing, keep the original reveal (including
    // initial selection and restore) so surrounding shell layout settles.
    if (document.activeElement !== list || shortSidebar.matches) {
      el.scrollIntoView({ block: "nearest" });
      return;
    }
    // The list's fixed CSS scroll insets protect the sticky heading and row margin.
    // Read them once per scrollport, not on every keyboard selection.
    if (revealInsets.current?.list !== list) {
      const top = Number.parseFloat(getComputedStyle(list).scrollPaddingTop) || 0;
      const bottom = Number.parseFloat(getComputedStyle(el).scrollMarginBottom) || 0;
      revealInsets.current = { list, rootMargin: `${-top}px 0px ${-bottom}px 0px` };
    }
    // Let the browser report visibility after layout rather than forcing a
    // synchronous scroll/layout for every already-visible selected row.
    const observer = new IntersectionObserver(([entry]) => {
      observer.disconnect();
      if (entry && (entry.intersectionRatio < 1 || shortSidebar.matches) && el.isConnected && el.dataset.selected === "true") {
        el.scrollIntoView({ block: "nearest" });
      }
    }, { root: list, rootMargin: revealInsets.current.rootMargin, threshold: 1 });
    observer.observe(el);
    return () => { observer.disconnect(); observer.takeRecords(); };
  }, [activeSessionId]);

  const now = useStableRelativeTimeNow(useCallback((currentNow: Date) => {
    let nextRefresh = nextSessionGroupRefreshMs(sessions, currentNow);
    for (const session of sessions) {
      nextRefresh = minDelay(nextRefresh, nextRelativeTimeRefreshMs(lastActivityTimestamp(session), currentNow));
      if (session.sessionState === "active" && !session.favorited && session.autoArchiveWarning) {
        const warningNow = new Date(Math.max(currentNow.getTime(), Date.now()));
        nextRefresh = minDelay(nextRefresh, nextAutoArchiveCountdownRefreshMs(session.autoArchiveWarning.scheduledAt, warningNow));
      }
    }
    return nextRefresh;
  }, [sessions]));

  const filtered = useMemo(() => filterSessionsForList(sessions, filter), [sessions, filter]);
  const grouped = useMemo(() => groupSessionList(filtered, now), [filtered, now]);
  // Label time depends only on the immutable row and clock, not handlers or harnesses.
  const getActivityTime = useMemo(() => {
    const cache = new WeakMap<SessionInfo, { activityTime: string; activityTimestamp: string | undefined }>();
    return (session: SessionInfo) => {
      let activity = cache.get(session);
      if (!activity) {
        const activityTimestamp = lastActivityTimestamp(session);
        activity = { activityTime: relativeTime(activityTimestamp, now), activityTimestamp };
        cache.set(session, activity);
      }
      return activity;
    };
  }, [now]);
  const dismissMenu = useCallback(() => {
    const current = menuRef.current;
    menuRef.current = null;
    setMenu(null);
    if (!current) return false;
    current.invoker?.focus();
    if (document.activeElement === current.invoker) return true;
    (listRef.current ?? filterRef.current)?.focus();
    return false;
  }, []);
  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  const openMenu = useCallback((sessionId: string, x: number, y: number, invoker: HTMLElement | null) => {
    takePendingArrow();
    const session = sessionsRef.current.find((item) => item.id === sessionId);
    if (!session) return;
    setError(null);
    menuRef.current = { session, x, y, invoker };
    setMenu(menuRef.current);
  }, [takePendingArrow]);
  const runAction = async (action: SessionAction | "resume") => {
    const target = menu?.session;
    if (!target?.sessionActionToken || pending.has(target.id) || resumingSessionIds?.has(target.id)) return;
    actionInvoker.current = menu?.invoker ?? null;
    dismissMenu();
    if (action === "resume") { onResumeSession?.(target.id); return; }
    if (action === "delete" && !window.confirm(buildDeleteConfirmationMessage(target))) return;
    const generation = workspaceGeneration.current;
    setPending(current => new Map(current).set(target.id, action));
    try { await onSessionAction?.(target.id, action, target.sessionActionToken); }
    catch (actionError) {
      if (generation !== workspaceGeneration.current) return;
      const message = formatSessionActionError(actionError);
      if (message === "Close is still finishing; refresh and try again"
        && (action === "close" || action === "archive" || action === "delete")) {
        setError({ id: target.id, createdAt: target.created_at, label: target.label, action });
      } else {
        setError(message);
      }
    }
    finally { if (generation === workspaceGeneration.current) setPending(current => removePendingAction(current, target.id)); }
  };

  const refresh = useRef(onAttentionUpdated);
  refresh.current = onAttentionUpdated;
  const dismissPeon = useCallback(async (sessionId: string, attentionUpdatedAt: string) => {
    const invoke = window.orkworks?.sessionAttentionOverride;
    if (!workspaceIdentity || !invoke) return;
    const generation = workspaceGeneration.current;
    setError(null);
    try {
      await invoke({ action: "dismiss_peon", sessionId, workspaceIdentity, attentionUpdatedAt });
    } catch {
      if (generation === workspaceGeneration.current) setError("Could not dismiss the Peon alert. Check the current session status.");
    } finally {
      if (generation === workspaceGeneration.current) refresh.current?.();
    }
  }, [workspaceIdentity]);

  const orderedSessions = useMemo(
    () => grouped.flatMap((g) => g.items),
    [grouped],
  );

  const arrowContext = useRef({ activeSessionId, orderedSessions, onSelectSession, onActivateSession });
  useLayoutEffect(() => {
    arrowContext.current = { activeSessionId, orderedSessions, onSelectSession, onActivateSession };
    const pending = pendingArrow.current;
    if (pending && !orderedSessions.some(session => session.id === pending.id)) takePendingArrow();
  }, [activeSessionId, orderedSessions, onSelectSession, onActivateSession, takePendingArrow]);
  const commitPendingArrow = useCallback(() => {
    const id = takePendingArrow();
    const current = arrowContext.current;
    if (!id || id === current.activeSessionId || !listRef.current || document.activeElement !== listRef.current
      || !current.orderedSessions.some(session => session.id === id)) return;
    // Publish before a following keyboard command or input batch can read the
    // old selection. Only this final destination attaches a terminal.
    flushSync(() => current.onSelectSession(id));
  }, [takePendingArrow]);

  const handleSelect = useCallback((id: string) => {
    takePendingArrow();
    onSelectSession(id);
    listRef.current?.focus();
  }, [onSelectSession, takePendingArrow]);

  // Stream deltas retain immutable unchanged session objects. Reuse their
  // default elements and labels until the clock or other row inputs change.
  const getDefaultRow = useMemo(() => {
    const createRow = (session: SessionInfo) => {
      return {
        session,
        historical: isHistoricalSession(session),
        element: <SessionListRow
          onDismissPeon={actionsEnabled && workspaceIdentity && typeof window !== "undefined" && window.orkworks?.sessionAttentionOverride ? dismissPeon : undefined}
          key={session.id} session={session} selected={false}
          isUnread={false} acknowledged={false} pendingAction={undefined} resuming={false}
          menuOpen={false} harnesses={harnesses} {...getActivityTime(session)}
          archiveCountdown={null} itemRefs={itemRefs.current} onSelect={handleSelect} onOpenMenu={openMenu} />,
      };
    };
    const cache = new WeakMap<SessionInfo, ReturnType<typeof createRow>>();
    return (session: SessionInfo) => {
      let row = cache.get(session);
      if (!row) {
        row = createRow(session);
        cache.set(session, row);
      }
      return row;
    };
  }, [getActivityTime, harnesses, handleSelect, openMenu, actionsEnabled, workspaceIdentity, dismissPeon]);
  const renderedGroups = useMemo(() => grouped.map(group => ({
    key: group.key,
    label: group.label,
    rows: group.items.map(getDefaultRow),
  })), [grouped, getDefaultRow]);

  if (!workspace) {
    return (
      <div className="panel-content">
        <EmptyState
          message="Open a workspace to see sessions."
          action={{ label: VOCAB.openWorkspace, onClick: onOpenWorkspace }}
        />
      </div>
    );
  }

  const handleKeyDown = (e: React.KeyboardEvent<HTMLUListElement>) => {
    if (e.target !== e.currentTarget) return;
    const menuKey = isContextMenuKey(e);
    if (menuKey || e.key === "Enter" || e.key === "Tab") commitPendingArrow();
    if (menuKey) {
      const current = arrowContext.current;
      openSessionMenuAtRow(
        e,
        findActiveSession(current.orderedSessions, current.activeSessionId),
        itemRefs.current,
        listRef.current,
        openMenu,
      );
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (!e.repeat) {
        const current = arrowContext.current;
        current.onActivateSession(findActiveSession(current.orderedSessions, current.activeSessionId)?.id);
      }
      return;
    }
    if (!isArrowNavigationKey(e.key)) return;
    const id = nextArrowSessionId(orderedSessions, pendingArrow.current?.id ?? activeSessionId, e.key);
    if (!id) return;
    e.preventDefault();
    if (pendingArrow.current) {
      pendingArrow.current.id = id;
    } else if (id !== activeSessionId) {
      // Native input can deliver several queued keydowns in one task, with
      // React flushing between them. Count each move but commit only once
      // after the input task yields, without a debounce delay for single keys.
      pendingArrow.current = { id, timer: window.setTimeout(commitPendingArrow, 0) };
    }
  };



  const changeFilter = (next: SessionListFilter) => {
    takePendingArrow();
    (onFilterChange ?? setLocalFilter)(next);
    menuRef.current = null;
    setMenu(null);
  };
  return (
    <div className="panel-content session-list-panel">
      <SessionStatusOverview sessions={sessions} sourceStatus={sourceStatus} attentionSelected={filter === "attention"}
        onToggleAttention={() => changeFilter(filter === "attention" ? "all" : "attention")}>
        <label className="session-state-filter"><span>State</span>
          <select ref={filterRef} aria-label="Session state" title={SESSION_LIST_FILTER_LABELS[filter]} value={filter}
            onChange={event => changeFilter(event.target.value as SessionListFilter)}>
            {Object.entries(SESSION_LIST_FILTER_LABELS).filter(([value]) => !runningOnly || RUNNING_FILTERS.has(value)).map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
      </SessionStatusOverview>
      {error && <p role="alert" className="session-action-error">
        {typeof error === "string" ? error : <>
          “{error.label}” is still closing. The list updates automatically.{" "}
          {error.action !== "close" && <>Once closed, choose {error.action === "archive" ? "Archive" : "Delete"} again.{" "}</>}
          <button type="button" onClick={() => setError(null)}>Dismiss</button>
        </>}
      </p>}
      {pending.size > 0 && <p role="status" className="session-action-progress">Finishing session action…</p>}
      {filtered.length === 0 ? (
        <EmptyState message={emptySessionsMessage(filter, sessions.length > 0, runningOnly)} />
      ) : (
        <ul
          id="sessions-list"
          ref={setListRef}
          className="session-list"
          role="list"
          aria-label="Sessions"
          aria-keyshortcuts="Shift+F10"
          tabIndex={0}
          onKeyDown={handleKeyDown}
          onBlur={() => { takePendingArrow(); }}
        >
          {renderedGroups.map((group) => (
            <Fragment key={group.key}>
              <li className="session-group-header">
                <h3 className="session-group-heading" aria-label={`${group.label}: ${group.rows.length} ${group.rows.length === 1 ? "session" : "sessions"} shown`}>
                  <span className="session-group-heading-label">{group.label}</span>
                  <span className="session-group-count">{group.rows.length} shown</span>
                </h3>
              </li>
              {group.rows.map(({ session: s, historical, element }) => {
                const archiveCountdown = formatSessionArchiveCountdown(s, now);
                const selected = s.id === activeSessionId;
                const isUnread = !historical && unreadIds.has(s.id);
                const acknowledged = !historical && acknowledgedIds.has(s.id);
                const pendingAction = pending.get(s.id);
                const resuming = !!resumingSessionIds?.has(s.id);
                const menuOpen = menu?.session.id === s.id;
                if (!selected && !isUnread && !acknowledged && !pendingAction && !resuming && !menuOpen && archiveCountdown === null) {
                  return element;
                }
                return cloneElement(element, { selected, isUnread, acknowledged, pendingAction, resuming, menuOpen, archiveCountdown });
              })}
            </Fragment>
          ))}
        </ul>
      )}
      {menu && <SessionContextMenu anchor={menu} disabled={!actionsEnabled || !onSessionAction || pending.has(menu.session.id) || resumingSessionIds?.has(menu.session.id) || sessions.find(s => s.id === menu.session.id)?.sessionActionToken !== menu.session.sessionActionToken}
        onDismiss={dismissMenu} onAction={action => { void runAction(action); }} />}
    </div>
  );
}

export default memo(SessionListPanel);
