import { useCallback, useState } from "react";
import type { ManagedWorktreeRemoveResult, SessionAction, SessionInfo } from "./api";
import { pushToast } from "./feedback";

function useIdSet() {
  const [ids, setIds] = useState<ReadonlySet<string>>(() => new Set());
  const add = useCallback((id: string) => setIds((current) => new Set(current).add(id)), []);
  const remove = useCallback((id: string) => setIds((current) => {
    if (!current.has(id)) return current;
    const next = new Set(current);
    next.delete(id);
    return next;
  }), []);
  return [ids, add, remove] as const;
}

function errorMessage(error: unknown, fallback: string): string {
  return error instanceof Error ? error.message : fallback;
}

interface SessionDetailActionOptions {
  readonly active: SessionInfo | undefined;
  readonly workspaceIdentity?: string;
  readonly actionsEnabled: boolean;
  readonly onSessionAction?: (id: string, action: SessionAction, token: string) => Promise<void>;
  readonly onRemoveManagedWorktree?: (id: string, token: string) => Promise<ManagedWorktreeRemoveResult | void>;
}

/** Per-session pending state plus the handlers for the detail panel's session and worktree actions. */
export function useSessionDetailActions({
  active, workspaceIdentity, actionsEnabled, onSessionAction, onRemoveManagedWorktree,
}: SessionDetailActionOptions) {
  const [pendingIds, addPending, removePending] = useIdSet();
  const [removingIds, addRemoving, removeRemoving] = useIdSet();

  const runDetailAction = (action: SessionAction) => {
    const token = active?.sessionActionToken;
    if (!active || !token || !onSessionAction || !actionsEnabled || pendingIds.has(active.id)) return;
    const targetId = active.id;
    addPending(targetId);
    void onSessionAction(targetId, action, token)
      .catch((error: unknown) => pushToast("error", errorMessage(error, "Session action failed. Refresh and try again.")))
      .finally(() => removePending(targetId));
  };

  const runRemoveManagedWorktree = () => {
    const token = active?.sessionActionToken;
    if (!active || !token || !onRemoveManagedWorktree || !actionsEnabled || removingIds.has(active.id)) return;
    const targetId = active.id;
    addRemoving(targetId);
    void onRemoveManagedWorktree(targetId, token)
      .then((result) => {
        if (!result) return;
        if (result.managedWorktree?.cleanupStatus === "removed") {
          pushToast("info", "Managed worktree removed. Git branch preserved.");
        } else {
          pushToast("error", result.managedWorktree?.cleanupNote || "Managed worktree could not be removed.");
        }
      })
      .catch((error: unknown) => pushToast("error", errorMessage(error, "Couldn't remove managed worktree.")))
      .finally(() => removeRemoving(targetId));
  };

  const openManagedWorktreeInVsCode = () => {
    if (!workspaceIdentity || !active) return;
    void window.orkworks.openSessionApp(workspaceIdentity, active.id, "vscode")
      .catch((error: unknown) => pushToast("error", errorMessage(error, "Couldn't open worktree in VS Code.")));
  };

  return {
    isActionPending: (id: string) => pendingIds.has(id),
    isRemovingWorktree: (id: string) => removingIds.has(id),
    runDetailAction,
    runRemoveManagedWorktree,
    openManagedWorktreeInVsCode,
  };
}
