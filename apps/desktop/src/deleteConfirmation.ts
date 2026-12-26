import type { ManagedWorktreeInfo, SessionInfo } from "./api";

export interface DeletionTarget {
  label: string;
  favorited?: boolean;
  sessionState?: SessionInfo["sessionState"] | "unknown";
  managedWorktree?: Pick<ManagedWorktreeInfo, "root" | "branch"> & { cleanupStatus: string } | null;
}

export function buildDeleteConfirmationMessage(target: Readonly<DeletionTarget>): string {
  const worktreeNote = target.managedWorktree && target.managedWorktree.cleanupStatus !== "removed"
    ? `If the managed worktree at ${target.managedWorktree.root} is clean, OrkWorks will remove it while preserving branch ${target.managedWorktree.branch}. Any uncommitted changes in that managed worktree will not be deleted and will remain on disk.`
    : "The Git worktree is retained.";
  const favoritePrefix = target.favorited ? "favorited session " : "";
  const favoriteNote = target.favorited ? "This session is marked as a Favorite. " : "";
  const activeNote = target.sessionState === "active" ? "The session will be closed first. " : "";
  return `Permanently delete ${favoritePrefix}“${target.label}”? ${favoriteNote}${activeNote}The session record, events, and saved terminal scrollback cannot be restored. The coding tool's native saved session is retained. ${worktreeNote}`;
}
