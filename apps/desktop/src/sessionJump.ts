import type { SessionInfo } from "./api.ts";
import { attentionRowLabel, liveAttentionReason } from "./labels.ts";
import { groupSessionList } from "./sessionGroups.ts";
import { harnessDisplayName, sessionCodingTool } from "./sessionProviderContext.ts";
import { isHistoricalSession } from "./sessionRuntimeState.ts";
import { needsAttention, sessionAttentionStatus } from "./sessionSort.ts";

export type SessionListFilter = "all" | "active" | "closed" | "archived" | "favorites" | "attention" | "dirty_worktrees";

export const SESSION_LIST_FILTER_LABELS: Record<SessionListFilter, string> = {
  all: "All unarchived",
  active: "Active",
  attention: "Needs attention",
  dirty_worktrees: "Dirty worktrees",
  closed: "Closed",
  archived: "Archived",
  favorites: "Favorites",
};

export function filterSessionsForList(sessions: SessionInfo[], filter: SessionListFilter): SessionInfo[] {
  return sessions.filter(session => {
    if (filter === "favorites") return session.favorited === true;
    if (filter === "attention") return !isHistoricalSession(session) && needsAttention(sessionAttentionStatus(session));
    if (filter === "dirty_worktrees") {
      const cleanupStatus = session.managedWorktree?.cleanupStatus;
      return cleanupStatus === "retained_dirty" || cleanupStatus === "removal_failed";
    }
    const state = session.sessionState === undefined ? (session.lifecycle === "dead" ? "closed" : "active") : session.sessionState;
    return filter === "all" ? state !== "archived" : state === filter;
  });
}

export function orderedSessionsForList(sessions: SessionInfo[], filter: SessionListFilter, now = new Date()): SessionInfo[] {
  return groupSessionList(filterSessionsForList(sessions, filter), now).flatMap(group => group.items);
}

export function orderedAllLoadedSessions(sessions: SessionInfo[], now = new Date()): SessionInfo[] {
  return groupSessionList(sessions, now).flatMap(group => group.items);
}

export function sessionJumpLocation(session: SessionInfo) {
  const roots = [session.managedWorktree?.root, session.worktreeBinding?.root];
  const names = roots.map(root => root?.split(/[\\/]/).pop());
  return {
    branch: session.branch,
    worktrees: [...new Set(names.filter((name): name is string => Boolean(name)))],
  };
}

export interface SessionJumpStatusMetadata {
  toolId: string | undefined;
  rawStatus: string;
  codingTool: string | undefined;
  lifecycleBadge: "Archived" | "Closed" | null;
  attentionLabel: string;
  searchableAttention: string | undefined;
  worktreeBadge: "Dirty worktree" | "Worktree cleanup failed" | null;
}

export function sessionJumpStatusMetadata(
  session: SessionInfo,
  harnesses: readonly { id: string; name: string }[] = [],
): SessionJumpStatusMetadata {
  const toolId = sessionCodingTool(session);
  const codingTool = harnessDisplayName(harnesses, toolId);
  const historical = isHistoricalSession(session) || session.sessionState === "closed";
  const lifecycleBadge = session.sessionState === "archived"
    ? "Archived"
    : historical
      ? "Closed"
      : null;
  const rawStatus = historical ? session.terminalOutcome ?? "neutral" : sessionAttentionStatus(session);
  const hasKnownStatus = rawStatus !== "unknown" && rawStatus !== "neutral";
  const attentionLabel = attentionRowLabel(
    rawStatus,
    historical ? undefined : liveAttentionReason(session, rawStatus),
  );
  const searchableAttention = hasKnownStatus && attentionLabel && attentionLabel !== "Unknown"
    ? attentionLabel
    : undefined;
  const cleanupStatus = session.managedWorktree?.cleanupStatus;
  const worktreeBadge = cleanupStatus === "retained_dirty"
    ? "Dirty worktree"
    : cleanupStatus === "removal_failed"
      ? "Worktree cleanup failed"
      : null;
  return { toolId, rawStatus, codingTool, lifecycleBadge, attentionLabel, searchableAttention, worktreeBadge };
}

export function jumpCandidates(
  visible: SessionInfo[],
  query: string,
  recentIds: string[],
  harnesses: readonly { id: string; name: string }[] = [],
): SessionInfo[] {
  const byId = new Map(visible.map(session => [session.id, session]));
  const ordered = [...recentIds.map(id => byId.get(id)).filter((session): session is SessionInfo => !!session),
    ...visible.filter(session => !recentIds.includes(session.id))];
  const normalizedQuery = query.trim().toLocaleLowerCase();
  if (!normalizedQuery) return ordered;
  const terms = normalizedQuery.split(/\s+/);
  return ordered.filter(session => {
    const { branch, worktrees } = sessionJumpLocation(session);
    const { codingTool, lifecycleBadge, searchableAttention, worktreeBadge } = sessionJumpStatusMetadata(session, harnesses);
    const fields = [
      session.label,
      branch,
      ...worktrees,
      codingTool,
      lifecycleBadge,
      searchableAttention,
      worktreeBadge,
    ].map(value => value?.toLocaleLowerCase());
    return terms.every(term => fields.some(field => field?.includes(term)));
  });
}

export function rememberJumpSelection(recentIds: string[], id: string, visible: SessionInfo[]): string[] {
  const ids = new Set(visible.map(session => session.id));
  if (!ids.has(id)) return recentIds.filter(previous => ids.has(previous));
  return [id, ...recentIds.filter(previous => previous !== id && ids.has(previous))];
}
