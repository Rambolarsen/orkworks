async function boundedResponseText(response: Response, limit: number, assertCurrent: () => void): Promise<string> {
  if (!response.body) return "";
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  let complete = false;
  try {
    while (true) {
      assertCurrent();
      const { done, value } = await reader.read();
      assertCurrent();
      if (done) { complete = true; break; }
      if (value.byteLength > limit - size) throw new Error("Taskmaster response too large");
      size += value.byteLength;
      chunks.push(value);
    }
    return Buffer.concat(chunks, size).toString("utf8");
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

type TaskmasterResource = "settings" | "knowledge" | "models" | "brain-analysis" | "run-brain-analysis" | "cancel-brain-analysis" | "brain-retention-preview" | "recommendations" | "inbox-to-review" | "inbox-in-progress" | "inbox-needs-attention" | "inbox-history" | "recommendation" | "dismiss-recommendation" | "accept-recommendation";
type AdviceResource = Exclude<TaskmasterResource, "settings" | "knowledge" | "models" | "brain-analysis" | "run-brain-analysis" | "cancel-brain-analysis" | "brain-retention-preview">;

export class TaskmasterHttpError extends Error {
  readonly status: number;
  constructor(message: string, status: number) { super(message); this.status = status; }
}

// Electron-owned entry: callers of a narrow new IPC never supply this header.
export async function taskmasterAdviceRequest(
  port: number, token: string, resource: AdviceResource, payload?: unknown, recommendationId?: string,
  fetcher: (url: string, init?: RequestInit) => Promise<Response> = fetch, requestSignal?: AbortSignal,
  assertCurrent: () => void = () => {},
): Promise<Record<string, unknown>> {
  const advice = {protocol:3 as const,recommendationId};
  // Old sidecars ignore unknown headers. Negotiate through a read before any
  // POST so an unsupported server cannot act and only then report failure.
  if (!resource.startsWith("inbox-") && !["recommendations", "recommendation"].includes(resource)) {
    const support = await taskmasterRequest(port, token, "recommendations", undefined, fetcher, assertCurrent, requestSignal, advice);
    if (support.protocolVersion !== 3) throw Error("Advice protocol upgrade required");
  }
  const value = await taskmasterRequest(port, token, resource, payload, fetcher, assertCurrent, requestSignal, advice);
  if (value.protocolVersion !== 3) throw Error("Advice protocol upgrade required");
  return value;
}

/** Narrow privileged transport: renderer input never selects a URL or authority. */
export async function taskmasterRequest(
  port: number, token: string, resource: TaskmasterResource, payload?: unknown,
  fetcher: (url: string, init?: RequestInit) => Promise<Response> = fetch,
  assertCurrent: () => void = () => {},
  requestSignal?: AbortSignal,
  advice?: { protocol: 3; recommendationId?: string },
): Promise<Record<string, unknown>> {
  assertCurrent();
  if (!Number.isInteger(port) || port < 1 || port > 65535 || !token) throw new Error("Taskmaster backend unavailable");
  if ((resource === "brain-analysis" || resource === "run-brain-analysis" || resource === "cancel-brain-analysis") && payload !== undefined) throw new Error("Brain analysis does not accept a request body");
  const recordResource = resource === "recommendation" || resource === "dismiss-recommendation" || resource === "accept-recommendation";
  if (recordResource && (typeof advice?.recommendationId !== "string" || !advice.recommendationId || advice.recommendationId.length > 512)) throw Error("Invalid recommendation ID");
  if ((resource.startsWith("inbox-") || resource === "recommendation" || resource === "recommendations") && payload !== undefined) throw Error("Advice operation does not accept a request body");
  const body = payload === undefined ? undefined : JSON.stringify(payload);
  const limit = resource === "knowledge" ? 6 * 1024 * 1024 : 64 * 1024;
  if (body && Buffer.byteLength(body) > limit) throw new Error("Taskmaster request too large");
  const path = resource.startsWith("inbox-") ? `/taskmaster/recommendation-inbox/${resource.slice(6)}`
    : resource === "recommendations" ? "/taskmaster/recommendations"
    : resource === "recommendation" ? `/taskmaster/recommendations/${encodeURIComponent(advice!.recommendationId!)}`
    : resource === "dismiss-recommendation" ? `/taskmaster/recommendations/${encodeURIComponent(advice!.recommendationId!)}/dismiss`
    : resource === "accept-recommendation" ? `/taskmaster/recommendations/${encodeURIComponent(advice!.recommendationId!)}/accept`
    : resource === "settings" ? "/settings/taskmaster"
    : resource === "brain-analysis" || resource === "run-brain-analysis" ? "/taskmaster/brain-analysis"
    : resource === "cancel-brain-analysis" ? "/taskmaster/brain-analysis/cancel"
    : resource === "brain-retention-preview" ? "/taskmaster/brain-retention-preview"
    : `/settings/taskmaster/${resource}`;
  const response = await fetcher(`http://127.0.0.1:${port}${path}`, {
    method: resource === "run-brain-analysis" || resource === "cancel-brain-analysis" || resource === "dismiss-recommendation" || resource === "accept-recommendation" || body !== undefined ? "POST" : "GET",
    headers: { "Content-Type": "application/json", "x-orkworks-open-plan-token": token, ...(advice ? { "X-OrkWorks-Advice-Protocol": "3" } : {}) },
    body, signal: requestSignal ? AbortSignal.any([requestSignal, AbortSignal.timeout(resource === "models" ? 45_000 : 15_000)]) : AbortSignal.timeout(resource === "models" ? 45_000 : 15_000),
  });
  assertCurrent();
  const responseLimit = resource === "brain-analysis" || resource === "recommendations" || resource.startsWith("inbox-") ? 8 * 1024 * 1024 + 128 * 1024
    : resource === "knowledge" ? 2 * 1024 * 1024
    : resource === "models" || recordResource ? 256 * 1024 : 64 * 1024;
  const responseText = await boundedResponseText(response, responseLimit, assertCurrent);
  assertCurrent();
  let result: unknown;
  try { result = JSON.parse(responseText); }
  catch {
    if (advice && !response.ok) throw new TaskmasterHttpError(`Taskmaster request failed (${response.status})`, response.status);
    throw new Error("Invalid Taskmaster response");
  }
  if (!result || typeof result !== "object" || Array.isArray(result)) throw new Error("Invalid Taskmaster response");
  const value = result as Record<string, unknown>;
  const error = value.error;
  const message = typeof error === "string" ? error
    : error && typeof error === "object" && !Array.isArray(error) && typeof (error as Record<string, unknown>).message === "string"
      ? (error as Record<string, string>).message
      : `Taskmaster request failed (${response.status})`;
  if (!response.ok) throw new TaskmasterHttpError(message, response.status);
  return value;
}


// Keep identity and presentation separate; manual IDs never pass through this parser.
export function parseTaskmasterModels(value: Record<string, unknown>): { id: string; displayName: string }[] {
  if (value.modelOptions !== undefined) {
    if (!Array.isArray(value.modelOptions) || value.modelOptions.some((model) =>
      !model || typeof model !== "object" || typeof model.id !== "string" || typeof model.displayName !== "string")) {
      throw new Error("Invalid Taskmaster model response");
    }
    return value.modelOptions.map((model) => ({ id: model.id as string, displayName: model.displayName as string }));
  }
  // Older sidecars expose only IDs.
  if (!Array.isArray(value.models) || value.models.some((model) => typeof model !== "string")) {
    throw new Error("Invalid Taskmaster model response");
  }
  return value.models.map((id: string) => ({ id, displayName: id }));
}
