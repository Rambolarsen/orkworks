import type { BackendStatus } from "./backendPollingGate";
import type { BackendLifecycleEvent } from "./orkworksWindow";

export const WORKSPACE_PICKER_DEFAULT_HEADLINE = "Connecting to OrkWorks…";
export const WORKSPACE_PICKER_CONNECTING_SUBTITLE = "Starting local sidecar and restoring workspace…";

export interface WorkspacePickerConnectingCopy {
  headline: string;
  subtitle: string;
}

export function extractWorkspaceFolderName(path: string | null | undefined): string | null {
  if (!path) return null;
  const trimmed = path.trim();
  if (!trimmed) return null;
  const withoutTrailingSeparators = trimmed.replace(/[\\/]+$/, "");
  if (!withoutTrailingSeparators) return trimmed;
  const segment = withoutTrailingSeparators.split(/[\\/]/).pop();
  return segment || withoutTrailingSeparators;
}

export function getWorkspacePickerConnectingCopy(
  pendingWorkspacePath: string | null | undefined,
): WorkspacePickerConnectingCopy {
  const folderName = extractWorkspaceFolderName(pendingWorkspacePath);
  return {
    headline: folderName ? `Opening ${folderName}…` : WORKSPACE_PICKER_DEFAULT_HEADLINE,
    subtitle: WORKSPACE_PICKER_CONNECTING_SUBTITLE,
  };
}

export function shouldShowWorkspacePickerConnecting(
  backendStatus: BackendStatus,
  workspaceSwitchDiagnostic: string | null,
): boolean {
  return backendStatus === "connecting…" && !workspaceSwitchDiagnostic;
}

export function nextPendingWorkspacePath(
  current: string | null,
  eventState: BackendLifecycleEvent["state"],
): string | null {
  switch (eventState) {
    case "opening":
    case "closing":
    case "starting":
    case "retrying":
      return current;
    case "ready":
    case "picker":
    case "unresolved":
    case "failed":
    case "exhausted":
      return null;
  }
}
