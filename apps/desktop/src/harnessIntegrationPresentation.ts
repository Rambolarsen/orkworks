import type {
  IntegrationStatus,
  IntegrationStatusResult,
} from "./harnessTypes.ts";
import type { ActiveHarnessIntegrationResult, IntegrationConsumer, IntegrationKey } from "./orkworksWindow";
export type { ActiveHarnessIntegrationResult, ActiveHarnessSaveResult, IntegrationConsumer, IntegrationKey } from "./orkworksWindow";

// TODO(#271): derive this from a backend-declared event-semantics field on
// the integration status instead of duplicating the current integration
// catalog here. Codex's SessionStart remains identity-only, while its
// turn-event bundle reports deterministic attention; OpenCode's plugin also
// reports attention events (idle/permission/busy, issue #104); Antigravity's
// hooks report working/idle turn boundaries (issue #1937).
export function isAttentionSignal(harnessId: string): boolean {
  switch (harnessId) {
    case "aider":
    case "antigravity":
    case "claude-code":
    case "codex":
    case "copilot":
    case "gemini":
    case "opencode":
      return true;
    default:
      return false;
  }
}

export function shouldShowInstalledConfirmation(
  diagnostics: ReadonlyArray<{ code: string }>,
): boolean {
  return !diagnostics.some((diagnostic) => diagnostic.code === "unsupported_tool_version");
}

// Diagnostics that describe a permanent, inherent capability limitation
// rather than something actionable — the backend attaches these
// unconditionally alongside an otherwise-healthy status, so they must not
// force the "needs-you" display state.
const INFORMATIONAL_DIAGNOSTIC_CODES = new Set(["no_native_session_id", "no_deterministic_integration"]);
const NON_ACTIONABLE_DRIFT_DIAGNOSTIC_CODES = new Set([
  ...INFORMATIONAL_DIAGNOSTIC_CODES, "owned_fragment_drifted", "reporter_asset_drifted",
]);

export interface IntegrationDisplayState {
  appearance: "off" | "neutral" | "healthy" | "needs-you" | "error" | "in-progress";
  label: string;
  description: string;
  tooltip: string;
  glyph: "neutral" | "healthy" | "warning" | "trust" | "offline" | "spinner";
}

export interface GroupedIntegrationStatus {
  key: IntegrationKey;
  consumers: IntegrationConsumer[];
  status: IntegrationStatus;
}

function hasOwnedHookDriftReport(status: IntegrationStatus): boolean {
  return status.registration === "drifted"
    && status.ownership === "ork_works"
    && status.diagnostics.length > 0;
}

function firstActionableDiagnostic(status: IntegrationStatus) {
  const ignoredCodes = status.registration === "drifted"
    ? NON_ACTIONABLE_DRIFT_DIAGNOSTIC_CODES
    : INFORMATIONAL_DIAGNOSTIC_CODES;
  return status.diagnostics.find(({ code }) => !ignoredCodes.has(code));
}

export function workspaceHookNotices(groups: readonly GroupedIntegrationStatus[]) {
  return groups.flatMap(({ key, consumers, status }) => {
    if (!status.enabled || !status.toolDetected || consumers.length === 0
      || !shouldShowInstalledConfirmation(status.diagnostics)) return [];
    const names = consumers.map(({ harnessName }) => harnessName).join(", ");
    const hook = `The OrkWorks hook for ${names}`;
    let text: string;
    if (hasOwnedHookDriftReport(status) && !firstActionableDiagnostic(status)) {
      text = `${hook} is outdated. OrkWorks may miss session attention updates.`;
    } else if (status.registration === "absent" && status.confirmation?.relativePaths.length) {
      text = `${hook} is missing.`;
    } else if (status.registration === "installed" && status.activation === "needs_trust") {
      const guidance = key.adapterId === "codex"
        ? "Run /hooks in Codex to trust it."
        : "Approve it inside the coding tool.";
      text = `${hook} needs approval. ${guidance}`;
    } else {
      return [];
    }
    return [{ key: `hook:${key.adapterId}/${key.targetId}`, text }];
  });
}

/** Projects one grouped save outcome onto the row that consumes its adapter. */
export function integrationOperationForHarness(
  results: Record<string, ActiveHarnessIntegrationResult>,
  harnessId: string,
): ActiveHarnessIntegrationResult | undefined {
  return Object.values(results).find((result) => result.consumerHarnessIds.includes(harnessId));
}

interface DeriveIntegrationDisplayStateInput {
  harnessName: string;
  enabled: boolean;
  status: IntegrationStatusResult;
  operation?: ActiveHarnessIntegrationResult | null;
  inProgress?: boolean;
}

function displayState(
  appearance: IntegrationDisplayState["appearance"],
  label: IntegrationDisplayState["label"],
  description: string,
  tooltip: string,
  glyph: IntegrationDisplayState["glyph"],
): IntegrationDisplayState {
  return { appearance, label, description, tooltip, glyph };
}

function unsupportedState(harnessName: string, enabled: boolean): IntegrationDisplayState {
  if (!enabled) {
    return displayState(
      "off",
      "off",
      "Disabled. No OrkWorks integration remains.",
      `${harnessName} is disabled and no OrkWorks-owned integration remains in this workspace.`,
      "neutral",
    );
  }
  return displayState(
    "neutral",
    "no hook support",
    "Enabled. No OrkWorks hook support for this coding tool.",
    `${harnessName} is enabled, but this coding tool has no OrkWorks hook capability.`,
    "neutral",
  );
}

export function deriveIntegrationDisplayState({
  harnessName,
  enabled,
  status,
  operation,
  inProgress = false,
}: DeriveIntegrationDisplayStateInput): IntegrationDisplayState {
  if (inProgress) {
    return displayState(
      "in-progress",
      "updating",
      "Integration operation in progress.",
      `OrkWorks is updating the ${harnessName} integration.`,
      "spinner",
    );
  }

  if (operation?.outcome === "failed") {
    const message = operation.message ?? "The last integration operation needs attention.";
    const retryHint = enabled
      ? "Toggle this coding tool off, then on again to retry."
      : "Save your coding tool changes to retry.";
    const full = `${message} ${retryHint}`;
    return displayState("needs-you", "action required", full, full, "warning");
  }

  if (!status.ok) {
    return displayState(
      "error",
      "status unavailable",
      "Integration status unavailable.",
      `${harnessName} integration status is unavailable. Retry status check.`,
      "offline",
    );
  }

  const current = status.status;
  const diagnostic = firstActionableDiagnostic(current);
  if (diagnostic) {
    return displayState(
      "needs-you",
      "action required",
      diagnostic.message,
      `${harnessName}: ${diagnostic.message}`,
      diagnostic.code === "needs_trust" ? "trust" : "warning",
    );
  }

  if (enabled && hasOwnedHookDriftReport(current)) {
    const description = "Enabled, but the installed OrkWorks hook is out of date.";
    return displayState(
      "needs-you",
      "outdated hook",
      description,
      `${harnessName} is enabled, but its installed OrkWorks hook differs from the current version. Toggle off, then on to update it.`,
      "neutral",
    );
  }

  if (!enabled) {
    if ((current.activeConsumerCount ?? 0) > 0) {
      const message = `${harnessName} is disabled; the shared integration is still in use by another coding tool.`;
      return displayState("off", "off", message, message, "neutral");
    }
    if (current.ownership === "ork_works" && current.registration !== "absent") {
      const message = `${harnessName} is disabled, but OrkWorks-owned integration cleanup is still needed. Save your coding tool changes to retry cleanup.`;
      return displayState("needs-you", "cleanup needed", message, message, "warning");
    }
    return unsupportedState(harnessName, false);
  }

  if (current.activation === "needs_trust") {
    return displayState(
      "needs-you",
      "approval needed",
      "Enabled, but the coding tool still needs to approve the hook.",
      `${harnessName} is enabled, but you still need to approve the hook inside the coding tool.`,
      "trust",
    );
  }

  if (current.ownership === "ambiguous") {
    return displayState(
      "needs-you",
      "ownership unclear",
      "Enabled, but OrkWorks cannot safely change the existing integration.",
      `${harnessName} has an ambiguous workspace-local integration. Reconcile it outside OrkWorks, then retry.`,
      "warning",
    );
  }

  if (current.registration === "absent") {
    return displayState(
      "needs-you",
      "install needed",
      "Enabled, but the integration needs installation. Toggle off, then on to install.",
      `${harnessName} is enabled, but its OrkWorks integration needs installation. Toggle it off, then on again to install.`,
      "warning",
    );
  }

  if (current.registration === "drifted" || current.registration === "error") {
    return displayState(
      "needs-you",
      "repair needed",
      "Enabled, but the integration needs repair. Toggle off, then on to repair.",
      `${harnessName} is enabled, but its OrkWorks integration needs repair. Toggle it off, then on again to repair.`,
      "warning",
    );
  }

  if (current.registration === "unsupported") {
    return unsupportedState(harnessName, true);
  }

  if (current.coverage === "limited") {
    const summary = current.confirmation?.coverageSummary ?? "limited coverage";
    return displayState(
      "healthy",
      "limited coverage",
      "Installed with limited OrkWorks coverage.",
      `${harnessName} integration is installed with ${summary}.`,
      "healthy",
    );
  }

  return displayState(
    "healthy",
    "healthy",
    "Installed and healthy.",
    `${harnessName} integration is installed and healthy.`,
    "healthy",
  );
}
