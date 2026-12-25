import { toNamespacedPath } from "node:path";

import type { BackendLifecycleWorkspace } from "./backendLifecycleEvent";

export interface WorkspaceRestoreRequest {
  path: string;
  workspaceIdentity: string;
}

export type WorkspaceRestoreResult =
  | { ok: true; workspace: BackendLifecycleWorkspace }
  | { ok: false; status: number; removeFromHistory: boolean; failureCode?: "destination_conflict"; isBusy?: boolean };

export function workspaceHistoryPath(
  canonicalPath: string | null,
  restoredWorkspace: Pick<BackendLifecycleWorkspace, "path"> | null,
): string | null {
  return canonicalPath ?? restoredWorkspace?.path ?? null;
}

export function sameWorkspaceIdentity(desktopPath: string, sidecarIdentity: string): boolean {
  return toNamespacedPath(desktopPath) === sidecarIdentity;
}

export function buildWorkspaceRestoreRequest(
  displayPath: string,
  workspaceIdentity: string,
): WorkspaceRestoreRequest {
  return { path: displayPath, workspaceIdentity: toNamespacedPath(workspaceIdentity) };
}

/** The workspace is still finishing something, rather than open in another sidecar. */
async function refusedAsBusy(response: Response): Promise<boolean> {
  const body: unknown = await response.json().catch(() => null);
  return (body as { reasonCode?: unknown } | null)?.reasonCode === "workspace_busy";
}

export async function parseWorkspaceRestoreResponse(
  response: Response,
): Promise<WorkspaceRestoreResult> {
  if (!response.ok) {
    if (response.status >= 400 && response.status < 500) {
      const isBusy = response.status === 409 && await refusedAsBusy(response);
      return {
        ok: false,
        status: response.status,
        // Only a genuine missing workspace is safe to remove. Lease and
        // accessibility conflicts must remain available for a later retry.
        removeFromHistory: response.status === 404,
        ...(response.status === 409 ? { failureCode: "destination_conflict" as const } : {}),
        ...(isBusy ? { isBusy } : {}),
      };
    }
    throw new Error(`Workspace restoration failed: ${response.status}`);
  }
  const rawWorkspace = await response.json() as Partial<BackendLifecycleWorkspace>;
  const displayPath = rawWorkspace.path;
  const workspaceIdentity = (rawWorkspace as { workspaceIdentity?: unknown }).workspaceIdentity;
  if (typeof displayPath !== "string" || typeof workspaceIdentity !== "string") {
    throw new Error("Workspace restoration returned an invalid workspace identity.");
  }
  const restoredActiveHarnessRevision = rawWorkspace.activeHarnessRevision;
  if (
    typeof restoredActiveHarnessRevision !== "number" ||
    !Number.isSafeInteger(restoredActiveHarnessRevision) ||
    restoredActiveHarnessRevision < 0
  ) {
    throw new Error("Workspace restoration returned an invalid active harness revision.");
  }
  const sessionReadProtocol = rawWorkspace.sessionReadProtocol ?? 1;
  if (sessionReadProtocol !== 1 && sessionReadProtocol !== 2) {
    throw new Error("Workspace restoration returned an unknown session read protocol.");
  }
  return {
    ok: true,
    workspace: {
      path: displayPath,
      workspaceIdentity,
      repo_root: rawWorkspace.repo_root ?? null,
      branch: rawWorkspace.branch ?? null,
      dirty: rawWorkspace.dirty ?? null,
      lastActiveSessionId: rawWorkspace.lastActiveSessionId ?? null,
      activeHarnessIds: rawWorkspace.activeHarnessIds ?? [],
      activeHarnessRevision: restoredActiveHarnessRevision,
      sessionReadProtocol,
    },
  };
}
