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

const ALLOWED_MANUAL_ATTENTIONS = new Set<string>([
  "working",
  "idle",
  "needs_you",
  "blocked",
  "failed",
]);

export function validateSessionAttentionOverrideRequest(
  input: unknown,
): asserts input is SessionAttentionOverrideRequest {
  if (!input || typeof input !== "object") {
    throw new Error("Invalid status override request.");
  }
  const value = input as Record<string, unknown>;
  const control = /[\u0000-\u001f\u007f-\u009f]/;
  if (
    typeof value.sessionId !== "string" ||
    !/^[a-zA-Z0-9_-]{1,256}$/.test(value.sessionId) ||
    typeof value.workspaceIdentity !== "string" ||
    !value.workspaceIdentity ||
    value.workspaceIdentity.length > 4096 ||
    control.test(value.workspaceIdentity)
  ) {
    throw new Error("Invalid status override request.");
  }
  if (value.action === "dismiss_peon" && value.attention === undefined &&
      typeof value.attentionUpdatedAt === "string" && value.attentionUpdatedAt.length <= 64 &&
      !control.test(value.attentionUpdatedAt) && Number.isFinite(Date.parse(value.attentionUpdatedAt))) {
    return;
  }
  if (value.attentionUpdatedAt !== undefined) throw new Error("Invalid status override request.");
  if (value.action === "automatic" && value.attention === undefined) {
    return;
  }
  if (
    value.action === "set" &&
    typeof value.attention === "string" &&
    ALLOWED_MANUAL_ATTENTIONS.has(value.attention)
  ) {
    return;
  }
  throw new Error("Invalid status override request.");
}

export async function requestSessionAttentionOverride(
  baseUrl: string,
  input: unknown,
  token: string,
  fetchImpl: typeof fetch,
  signal: AbortSignal,
): Promise<SessionAttentionOverrideResult> {
  validateSessionAttentionOverrideRequest(input);
  const response = await fetchImpl(
    `${baseUrl}/sessions/${encodeURIComponent(input.sessionId)}/attention-override`,
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "x-orkworks-open-plan-token": token,
      },
      body: JSON.stringify({
        workspaceIdentity: input.workspaceIdentity,
        action: input.action,
        ...(input.action === "dismiss_peon" ? { attentionUpdatedAt: input.attentionUpdatedAt } : {}),
        ...(input.action === "set" ? { attention: input.attention } : {}),
      }),
      signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
    },
  );
  if (!response.ok) {
    throw new Error((await response.text()).trim() || "Could not update session status.");
  }
  const result: unknown = await response.json();
  if (
    !result ||
    typeof result !== "object" ||
    !((result as SessionAttentionOverrideResult).attention === null ||
      typeof (result as SessionAttentionOverrideResult).attention === "string") ||
    typeof (result as SessionAttentionOverrideResult).automatic !== "boolean"
  ) {
    throw new Error("Invalid session status override response.");
  }
  return result as SessionAttentionOverrideResult;
}
