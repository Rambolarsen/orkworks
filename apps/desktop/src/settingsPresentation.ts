import type { AppearanceSettings, ResolvedTheme } from "./appSettingsTypes.ts";
import type { UpdateStatus } from "./orkworksWindow";
import type { PeonAppliedState } from "./providerTypes.ts";

/**
 * In Electron, nativeTheme.themeSource overrides matchMedia, so when switching
 * to "system" keep the current resolved theme optimistically until main responds.
 */
export function optimisticTheme(mode: AppearanceSettings["mode"], currentResolved: ResolvedTheme): ResolvedTheme {
  if (mode === "light") return "light";
  if (mode === "dark") return "dark";
  return currentResolved;
}

export function peonFeedback(state: {
  readonly applyMatches: boolean;
  readonly dirty: boolean;
  readonly saveStatus: string | null;
}): string {
  if (state.applyMatches) return "Applied; save to persist";
  if (state.dirty) return "Unsaved Peon selection — Apply before Save.";
  return state.saveStatus === "Saved" ? "Saved" : "No unsaved Peon selection changes.";
}

export function toolSelectionFeedback(saveKind: "tool" | "modal" | undefined, dirty: boolean): string {
  if (saveKind === "tool") return "Saving selection and checking integration…";
  if (saveKind === "modal") return "Saving coding tool selection…";
  return dirty ? "Unsaved coding tool selection — Save to persist." : "Coding tool selection saved.";
}

export function appliedPeonLabel(applied: PeonAppliedState | null): string {
  if (!applied?.provider) return "No staged configuration applied.";
  const parts = [applied.provider, applied.model ?? "Codex default"];
  if (applied.reasoningEffort) parts.push(applied.reasoningEffort);
  if (applied.ollamaBaseUrl) parts.push(applied.ollamaBaseUrl);
  return parts.join(" · ");
}

function unavailableMessage(reason: "development" | "unsupported-platform" | "unsupported-version"): string {
  if (reason === "development") return "Updates are unavailable in development builds.";
  if (reason === "unsupported-platform") return "Updates are unavailable on this platform.";
  return "Updates are unavailable for this version.";
}

export function updateStatusText(status: UpdateStatus | null): string {
  if (!status) return "Loading update status...";
  switch (status.state) {
    case "unavailable": return unavailableMessage(status.reason);
    case "never-checked": return "Updates have not been checked yet.";
    case "checking": return "Checking for updates...";
    case "up-to-date": return "OrkWorks is up-to-date.";
    case "available": return "An update is available.";
    case "downloading": return "Downloading update...";
    case "downloaded": return "Update downloaded. Install the signed release manually.";
    case "installing": return "Installing update...";
    case "error": return `Update ${status.operation} failed.`;
  }
}

export function updateChannelLabel(channel: "latest" | "nightly" | null): string {
  if (channel === "latest") return "Stable";
  if (channel === "nightly") return "Nightly";
  return "Unavailable";
}

/** The parsed whole number, or null when the text is not numeric. */
export function parseRetentionDays(raw: string): number | null {
  const parsed = Number.parseInt(raw, 10);
  return Number.isNaN(parsed) ? null : parsed;
}

/** Clamp to the 0–999 day range; non-numeric input means 0 (off). */
export function boundRetentionDays(value: number | null): number {
  return value === null ? 0 : Math.max(0, Math.min(999, value));
}

export function peonApplyError(error: unknown): string {
  if (!(error instanceof Error)) return "Peon Apply failed.";
  // Electron may prefix the sidecar error with the IPC method name.
  if (error.message.endsWith("provider returned invalid Peon inference JSON")) {
    return "Settings unchanged. The model’s reply didn’t match the expected Peon format. Try Apply again or choose another model.";
  }
  return error.message;
}

/** Status text shown when no verification is running. */
export function providerVerifyIdleLabel(state: { readonly verified: boolean; readonly failed: boolean }): string {
  if (state.verified) return state.failed ? "" : "Provider verified.";
  return state.failed ? "Provider not verified." : "Choose a provider to verify it.";
}

/** Elapsed-time suffix for a running verification; long waits add a hint. */
export function verifyElapsedSuffix(seconds: number): string {
  const elapsed = seconds > 0 ? ` ${seconds}s elapsed` : "";
  return `${elapsed}${seconds >= 15 ? " — can take up to a minute" : ""}`;
}
