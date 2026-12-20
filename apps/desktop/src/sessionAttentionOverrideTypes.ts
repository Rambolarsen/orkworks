export type ManualAttention = "working" | "idle" | "needs_you" | "blocked" | "failed";

export type SessionAttentionOverrideRequest = {
  sessionId: string;
  workspaceIdentity: string;
} & (
  | { action: "dismiss_peon"; attentionUpdatedAt: string; attention?: never }
  | { action: "automatic"; attention?: never }
  | { action: "set"; attention: ManualAttention }
);

export interface SessionAttentionOverrideResult {
  attention: string | null;
  automatic: boolean;
}

export const MANUAL_ATTENTION_OPTIONS: ReadonlyArray<{
  value: ManualAttention;
  label: string;
}> = [
  { value: "working", label: "Working" },
  { value: "idle", label: "Idle" },
  { value: "needs_you", label: "Needs you" },
  { value: "blocked", label: "Blocked" },
  { value: "failed", label: "Failed" },
];

export function isManualAttention(value: string | undefined): value is ManualAttention {
  return (
    value === "working" ||
    value === "idle" ||
    value === "needs_you" ||
    value === "blocked" ||
    value === "failed"
  );
}

export function manualAttentionFromObservedStatus(
  value: string | undefined,
): ManualAttention | null {
  if (value === "waiting_for_input") return "needs_you";
  return isManualAttention(value) ? value : null;
}
