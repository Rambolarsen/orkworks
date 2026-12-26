import type {
  PagedMutationError, PagedPendingAction, PagedPendingResume, PagedSessionsSnapshot,
} from "./pagedSessionsController.ts";
import {
  classifyPagedStorageError,
  SESSION_READ_UPGRADE_REQUIRED_REASON,
  type DetailErrorReason, type LiveSummary, type PagedStorageNotice,
  type RecordedFacts, type ResourceAvailability, type SessionDetail, type SessionSummary,
} from "./pagedSessionWire.ts";

export interface PagedSessionRowItem {
  summary: SessionSummary;
  isLive: boolean;
  isSelected: boolean;
  pendingAction?: PagedPendingAction;
  pendingResume?: PagedPendingResume;
  /** Lists never validate native stores; resume status stays unverified until detail/action checks. */
  resumeAvailability: "unverified";
}

export interface PagedSessionsListView {
  activeSummary: {
    totalLiveCount: number;
  };
  liveRows: readonly PagedSessionRowItem[];
  historyRows: readonly PagedSessionRowItem[];
  visibleRows: readonly PagedSessionRowItem[];
  isLoading: boolean;
  isEmpty: boolean;
  isPartial: boolean;
  isReconnecting: boolean;
  canLoadOlder: boolean;
  canRetryHistory: boolean;
  historyNotice: PagedStorageNotice | null;
  mutationError: PagedMutationError | null;
}

export interface ResourceStatusView {
  availability: ResourceAvailability;
  label: string;
  actionable: boolean;
  reason?: string;
}

export interface NativeResumeStatusView {
  availability: ResourceAvailability;
  label: string;
  verified: boolean;
  canAttemptResume: boolean;
  reason?: string;
}

export type PagedSelectedDetailView =
  | { id: string; createdAt?: string; status: "loading" }
  | { id: string; createdAt?: string; status: "not-found" }
  | {
    id: string;
    createdAt?: string;
    status: "unavailable";
    errorReason?: DetailErrorReason;
    notice: PagedStorageNotice;
    canRetry: boolean;
  }
  | {
    id: string;
    createdAt: string;
    status: "ready";
    title: string;
    organization: SessionDetail["organization"];
    actions: SessionDetail["actions"];
    recorded: RecordedFacts;
    currentBranch: string | null;
    branchDrifted: boolean;
    isOffPage: boolean;
    pendingAction?: PagedPendingAction;
    pendingResume?: PagedPendingResume;
    resources: {
      worktree: ResourceStatusView;
      plan: ResourceStatusView;
      replay: ResourceStatusView;
      nativeResume: NativeResumeStatusView;
    };
  };

function selectionMatchesRow(
  selection: PagedSessionsSnapshot["selection"],
  row: { id: string; createdAt: string },
): boolean {
  if (selection?.id !== row.id) return false;
  return selection.createdAt === undefined || selection.createdAt === row.createdAt;
}

function matchingPendingFields(
  snapshot: PagedSessionsSnapshot,
  id: string,
  createdAt: string,
): { pendingAction?: PagedPendingAction; pendingResume?: PagedPendingResume } {
  const pendingAction = snapshot.pendingActions[id];
  const pendingResume = snapshot.pendingResumes[id];
  const hasAction = pendingAction?.createdAt === createdAt;
  const hasResume = pendingResume !== undefined
    && (pendingResume.createdAt === undefined || pendingResume.createdAt === createdAt);
  return {
    ...(hasAction ? { pendingAction } : {}),
    ...(hasResume ? { pendingResume } : {}),
  };
}

function toRowItem(
  summary: SessionSummary,
  isLive: boolean,
  snapshot: PagedSessionsSnapshot,
): PagedSessionRowItem {
  return {
    summary,
    isLive,
    isSelected: selectionMatchesRow(snapshot.selection, summary),
    ...matchingPendingFields(snapshot, summary.id, summary.createdAt),
    resumeAvailability: "unverified",
  };
}

function historyUnavailableHttpStatus(errorReason: PagedSessionsSnapshot["history"]["errorReason"]): number {
  if (errorReason === "history_too_large") return 413;
  if (errorReason === "invalid_history_query") return 400;
  return 503;
}

function protocolNoticeForSnapshot(snapshot: PagedSessionsSnapshot): PagedStorageNotice {
  const protocolError = snapshot.protocolError;
  return classifyPagedStorageError({
    status: protocolError?.kind === "protocol-mismatch" ? 409 : 426,
    reasonCode: protocolError?.reasonCode ?? SESSION_READ_UPGRADE_REQUIRED_REASON,
  });
}

function historyNoticeForSnapshot(snapshot: PagedSessionsSnapshot): PagedStorageNotice | null {
  if (snapshot.source === "protocol-error") {
    return protocolNoticeForSnapshot(snapshot);
  }
  const { status, errorReason } = snapshot.history;
  if (status === "invalid-query") {
    return classifyPagedStorageError({ status: 400, reasonCode: errorReason ?? "invalid_history_query" });
  }
  if (status === "unavailable") {
    return classifyPagedStorageError({
      status: historyUnavailableHttpStatus(errorReason),
      reasonCode: errorReason ?? "history_unavailable",
    });
  }
  if (snapshot.source === "unavailable") {
    return classifyPagedStorageError({ status: 503, reasonCode: "history_unavailable" });
  }
  return null;
}

export function projectPagedSessionsList(snapshot: PagedSessionsSnapshot): PagedSessionsListView {
  const includeLive = snapshot.query.state === "all" || snapshot.query.state === "active";
  const includeHistory = snapshot.query.state !== "active";

  const liveRows: PagedSessionRowItem[] = includeLive
    ? snapshot.live.map((row: LiveSummary) => toRowItem(row, true, snapshot))
    : [];
  const historyRows: PagedSessionRowItem[] = includeHistory
    ? snapshot.history.rows.map(row => toRowItem(row, false, snapshot))
    : [];
  const visibleRows = [...liveRows, ...historyRows];

  const historyNotice = historyNoticeForSnapshot(snapshot);
  const isLoading = snapshot.source === "connecting" || snapshot.history.status === "loading";
  const isReconnecting = snapshot.source !== "stream" && snapshot.source !== "protocol-error";
  const isPartial = includeHistory && (
    snapshot.history.hasEarlier
    || snapshot.history.hasMore
    || (snapshot.history.status === "unavailable" && visibleRows.length > 0)
    || (snapshot.source === "rest" && snapshot.history.status !== "ready" && visibleRows.length > 0)
  );
  // Never portray loading, invalid-query, or unavailable storage as empty history.
  const isEmpty = !isLoading
    && snapshot.source !== "unavailable"
    && snapshot.source !== "protocol-error"
    && snapshot.history.status === "ready"
    && visibleRows.length === 0;
  const canLoadOlder = includeHistory
    && snapshot.source !== "protocol-error"
    && snapshot.history.status === "ready"
    && snapshot.history.hasMore;
  const canRetryHistory = includeHistory && Boolean(historyNotice?.retryable);

  return {
    activeSummary: { totalLiveCount: snapshot.live.length },
    liveRows,
    historyRows,
    visibleRows,
    isLoading,
    isEmpty,
    isPartial,
    isReconnecting,
    canLoadOlder,
    canRetryHistory,
    historyNotice,
    mutationError: snapshot.lastMutationError,
  };
}

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

function recordedFactsFromDetail(detail: SessionDetail): RecordedFacts {
  if (detail.recorded) return detail.recorded;
  const doc = detail.document;
  const worktreeBinding = doc.worktreeBinding && typeof doc.worktreeBinding === "object"
    ? (doc.worktreeBinding as Record<string, unknown>)
    : null;
  const resume = doc.resume && typeof doc.resume === "object"
    ? (doc.resume as Record<string, unknown>)
    : null;
  const status = typeof doc.status === "string" ? doc.status : "";
  const terminalOutcome = nonEmptyString(doc.terminalOutcome)
    ?? (status === "ended" || status === "killed" || status === "error" ? status : null);
  return {
    repository: nonEmptyString(doc.repoRoot),
    branch: nonEmptyString(doc.branch),
    worktreeRoot: nonEmptyString(worktreeBinding?.root) ?? nonEmptyString(doc.cwd),
    harness: typeof doc.harnessId === "string" ? doc.harnessId : "",
    model: typeof doc.modelId === "string" ? doc.modelId : "",
    summary: typeof doc.summary === "string" ? doc.summary : null,
    outcome: terminalOutcome,
    createdAt: doc.createdAt,
    lastActivityAt: typeof doc.lastActivity === "string" ? doc.lastActivity : "",
    nativeId: nonEmptyString(resume?.harnessSessionId),
  };
}

const RESOURCE_NOUNS: Readonly<Record<"worktree" | "plan" | "replay", string>> = {
  worktree: "Worktree",
  plan: "Plan",
  replay: "Terminal replay",
};

function resourceStatus(
  kind: "worktree" | "plan" | "replay",
  availability: ResourceAvailability,
): ResourceStatusView {
  const noun = RESOURCE_NOUNS[kind];
  switch (availability) {
    case "available":
      return { availability, label: `${noun} available`, actionable: true };
    case "missing":
      return {
        availability,
        label: `${noun} missing`,
        actionable: false,
        reason: `${noun} is no longer present on disk; recorded session history remains intact.`,
      };
    case "unavailable":
      return {
        availability,
        label: `${noun} unavailable`,
        actionable: false,
        reason: `${noun} could not be validated right now; recorded session history remains intact.`,
      };
    case "unsupported":
      return {
        availability,
        label: `${noun} unsupported`,
        actionable: false,
        reason: `${noun} is not supported for this session.`,
      };
    case "not_checked":
      return {
        availability,
        label: `${noun} not checked`,
        actionable: false,
      };
  }
}

function nativeResumeStatus(availability: ResourceAvailability): NativeResumeStatusView {
  switch (availability) {
    case "available":
      return {
        availability,
        label: "Resume available",
        verified: true,
        canAttemptResume: true,
      };
    case "not_checked":
      return {
        availability,
        label: "Resume not yet verified",
        verified: false,
        canAttemptResume: true,
        reason: "The coding tool's saved conversation will be verified if you choose to resume.",
      };
    case "missing":
      return {
        availability,
        label: "Saved conversation missing",
        verified: false,
        canAttemptResume: false,
        reason: "No saved native conversation was found for this session; history remains readable.",
      };
    case "unavailable":
      return {
        availability,
        label: "Resume unavailable",
        verified: false,
        canAttemptResume: false,
        reason: "This session cannot be resumed right now (running, archived, or coding tool store unavailable).",
      };
    case "unsupported":
      return {
        availability,
        label: "Resume unsupported",
        verified: false,
        canAttemptResume: false,
        reason: "This coding tool does not support exact session resume.",
      };
  }
}

function detailUnavailableHttpStatus(errorReason: DetailErrorReason | undefined): number {
  if (errorReason === "session_detail_too_large") return 413;
  if (errorReason === "invalid_session_id") return 400;
  return 503;
}

function unavailableDetailView(
  selection: Extract<NonNullable<PagedSessionsSnapshot["selection"]>, { status: "unavailable" }>,
  snapshot: PagedSessionsSnapshot,
): PagedSelectedDetailView {
  const notice = snapshot.source === "protocol-error"
    ? protocolNoticeForSnapshot(snapshot)
    : classifyPagedStorageError({
      status: detailUnavailableHttpStatus(selection.errorReason),
      reasonCode: selection.errorReason ?? "session_detail_unavailable",
    });
  return {
    id: selection.id,
    ...(selection.createdAt !== undefined ? { createdAt: selection.createdAt } : {}),
    status: "unavailable",
    ...(selection.errorReason ? { errorReason: selection.errorReason } : {}),
    notice,
    canRetry: notice.retryable,
  };
}

export function projectSelectedSessionDetail(snapshot: PagedSessionsSnapshot): PagedSelectedDetailView | null {
  const selection = snapshot.selection;
  if (!selection) return null;
  if (selection.status === "loading" || selection.status === "not-found") {
    return {
      id: selection.id,
      ...(selection.createdAt !== undefined ? { createdAt: selection.createdAt } : {}),
      status: selection.status,
    };
  }
  if (selection.status === "unavailable") {
    return unavailableDetailView(selection, snapshot);
  }

  const { detail } = selection;
  const recorded = recordedFactsFromDetail(detail);
  const currentBranch = detail.availability.currentBranch ?? null;
  const branchDrifted = recorded.branch !== null && currentBranch !== null && recorded.branch !== currentBranch;
  const loadedInLive = snapshot.live.some(row => row.id === selection.id && row.createdAt === selection.createdAt);
  const loadedInHistory = snapshot.history.rows.some(
    row => row.id === selection.id && row.createdAt === selection.createdAt,
  );

  return {
    id: selection.id,
    createdAt: selection.createdAt,
    status: "ready",
    title: typeof detail.document.label === "string" && detail.document.label.trim() ? detail.document.label : selection.id,
    organization: detail.organization,
    actions: detail.actions,
    recorded,
    currentBranch,
    branchDrifted,
    isOffPage: !loadedInLive && !loadedInHistory,
    ...matchingPendingFields(snapshot, selection.id, selection.createdAt),
    resources: {
      worktree: resourceStatus("worktree", detail.availability.worktree),
      plan: resourceStatus("plan", detail.availability.plan),
      replay: resourceStatus("replay", detail.availability.replay),
      nativeResume: nativeResumeStatus(detail.availability.nativeResume),
    },
  };
}

export function resolveKeyboardNavigationTarget(
  rows: readonly PagedSessionRowItem[],
  currentSelection: { id: string; createdAt?: string } | string | null,
  direction: "next" | "prev" | "first" | "last",
): { id: string; createdAt: string } | null {
  if (!rows.length) return null;
  if (direction === "first") {
    return { id: rows[0].summary.id, createdAt: rows[0].summary.createdAt };
  }
  if (direction === "last") {
    const last = rows.at(-1)!.summary;
    return { id: last.id, createdAt: last.createdAt };
  }
  const targetId = typeof currentSelection === "string" ? currentSelection : currentSelection?.id ?? null;
  const targetCreatedAt = typeof currentSelection === "object" && currentSelection !== null
    ? currentSelection.createdAt
    : undefined;
  const index = targetId === null
    ? -1
    : rows.findIndex(row =>
      row.summary.id === targetId
      && (targetCreatedAt === undefined || row.summary.createdAt === targetCreatedAt));
  if (index === -1) {
    const fallback = direction === "next" ? rows[0].summary : rows.at(-1)!.summary;
    return { id: fallback.id, createdAt: fallback.createdAt };
  }
  const targetIndex = direction === "next"
    ? Math.min(rows.length - 1, index + 1)
    : Math.max(0, index - 1);
  const target = rows[targetIndex].summary;
  return { id: target.id, createdAt: target.createdAt };
}
