import type { SessionInfo } from "./api.ts";
import { groupSessionList } from "./sessionGroups.ts";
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

export function sessionJumpLocation(session: SessionInfo) {
  const roots = [session.managedWorktree?.root, session.worktreeBinding?.root];
  const names = roots.map(root => root?.split(/[\\/]/).pop());
  return {
    branch: session.branch,
    worktrees: [...new Set(names.filter((name): name is string => Boolean(name)))],
  };
}

export function jumpCandidates(visible: SessionInfo[], query: string, recentIds: string[]): SessionInfo[] {
  const byId = new Map(visible.map(session => [session.id, session]));
  const ordered = [...recentIds.map(id => byId.get(id)).filter((session): session is SessionInfo => !!session),
    ...visible.filter(session => !recentIds.includes(session.id))];
  const normalizedQuery = query.trim().toLocaleLowerCase();
  if (!normalizedQuery) return ordered;
  const terms = normalizedQuery.split(/\s+/);
  return ordered.filter(session => {
    const { branch, worktrees } = sessionJumpLocation(session);
    const fields = [session.label, branch, ...worktrees].map(value => value?.toLocaleLowerCase());
    return terms.every(term => fields.some(field => field?.includes(term)));
  });
}

export function rememberJumpSelection(recentIds: string[], id: string, visible: SessionInfo[]): string[] {
  const ids = new Set(visible.map(session => session.id));
  if (!ids.has(id)) return recentIds.filter(previous => ids.has(previous));
  return [id, ...recentIds.filter(previous => previous !== id && ids.has(previous))];
}
