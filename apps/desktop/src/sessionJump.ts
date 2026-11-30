import type { SessionInfo } from "./api.ts";
import { groupSessionList } from "./sessionGroups.ts";

export type SessionListFilter = "all" | "active" | "closed" | "archived" | "favorites";

export function filterSessionsForList(sessions: SessionInfo[], filter: SessionListFilter): SessionInfo[] {
  return sessions.filter(session => {
    if (filter === "favorites") return session.favorited === true;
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
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return ordered;
  return ordered.filter(session => {
    const { branch, worktrees } = sessionJumpLocation(session);
    return [session.label, branch, ...worktrees].some(value => value?.toLocaleLowerCase().includes(needle));
  });
}

export function rememberJumpSelection(recentIds: string[], id: string, visible: SessionInfo[]): string[] {
  const ids = new Set(visible.map(session => session.id));
  if (!ids.has(id)) return recentIds.filter(previous => ids.has(previous));
  return [id, ...recentIds.filter(previous => previous !== id && ids.has(previous))];
}
