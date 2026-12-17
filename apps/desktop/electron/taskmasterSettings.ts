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

export type TaskmasterFetcher = (url: string, init?: RequestInit) => Promise<Response>;

type TaskmasterResource =
  | "settings"
  | "knowledge"
  | "models"
  | "brain-analysis"
  | "run-brain-analysis"
  | "focus-brain-analysis"
  | "cancel-brain-analysis"
  | "brain-retention-preview"
  | "recommendations"
  | "inbox-to-review"
  | "inbox-in-progress"
  | "inbox-needs-attention"
  | "inbox-history"
  | "recommendation"
  | "dismiss-recommendation"
  | "accept-recommendation";

export type AdviceResource = Exclude<
  TaskmasterResource,
  | "settings"
  | "knowledge"
  | "models"
  | "brain-analysis"
  | "run-brain-analysis"
  | "focus-brain-analysis"
  | "cancel-brain-analysis"
  | "brain-retention-preview"
>;

export type TaskmasterAdviceOptions = {
  payload?: unknown;
  recommendationId?: string;
  fetcher?: TaskmasterFetcher;
  requestSignal?: AbortSignal;
  assertCurrent?: () => void;
};

export type TaskmasterRequestOptions = {
  fetcher?: TaskmasterFetcher;
  assertCurrent?: () => void;
  requestSignal?: AbortSignal;
  advice?: { protocol: 3; recommendationId?: string };
};

const BRAIN_ANALYSIS_RESOURCES = new Set<TaskmasterResource>([
  "brain-analysis",
  "run-brain-analysis",
  "cancel-brain-analysis",
]);
const RECORD_RESOURCES = new Set<TaskmasterResource>([
  "recommendation",
  "dismiss-recommendation",
  "accept-recommendation",
]);
const POST_ONLY_RESOURCES = new Set<TaskmasterResource>([
  "run-brain-analysis",
  "focus-brain-analysis",
  "cancel-brain-analysis",
  "dismiss-recommendation",
  "accept-recommendation",
]);
const FIXED_RESOURCE_PATHS: Partial<Record<TaskmasterResource, string>> = {
  recommendations: "/taskmaster/recommendations",
  settings: "/settings/taskmaster",
  "brain-analysis": "/taskmaster/brain-analysis",
  "run-brain-analysis": "/taskmaster/brain-analysis",
  "focus-brain-analysis": "/taskmaster/brain-analysis/focus",
  "cancel-brain-analysis": "/taskmaster/brain-analysis/cancel",
  "brain-retention-preview": "/taskmaster/brain-retention-preview",
};

export class TaskmasterHttpError extends Error {
  readonly status: number;
  constructor(message: string, status: number) { super(message); this.status = status; }
}

function isAdviceReadResource(resource: TaskmasterResource): boolean {
  return resource.startsWith("inbox-") || resource === "recommendation" || resource === "recommendations";
}

function validateTaskmasterRequest(
  port: number,
  token: string,
  resource: TaskmasterResource,
  payload: unknown,
  advice?: { protocol: 3; recommendationId?: string },
): void {
  if (!Number.isInteger(port) || port < 1 || port > 65535 || !token) {
    throw new Error("Taskmaster backend unavailable");
  }
  if (BRAIN_ANALYSIS_RESOURCES.has(resource) && payload !== undefined) {
    throw new Error("Brain analysis does not accept a request body");
  }
  if (
    RECORD_RESOURCES.has(resource)
    && (typeof advice?.recommendationId !== "string" || !advice.recommendationId || advice.recommendationId.length > 512)
  ) {
    throw new Error("Invalid recommendation ID");
  }
  if (isAdviceReadResource(resource) && payload !== undefined) {
    throw new Error("Advice operation does not accept a request body");
  }
}

function resolveTaskmasterPath(resource: TaskmasterResource, recommendationId?: string): string {
  if (resource.startsWith("inbox-")) {
    return `/taskmaster/recommendation-inbox/${resource.slice(6)}`;
  }
  const fixedPath = FIXED_RESOURCE_PATHS[resource];
  if (fixedPath) {
    return fixedPath;
  }
  if (RECORD_RESOURCES.has(resource)) {
    const encodedId = encodeURIComponent(recommendationId!);
    if (resource === "dismiss-recommendation") return `/taskmaster/recommendations/${encodedId}/dismiss`;
    if (resource === "accept-recommendation") return `/taskmaster/recommendations/${encodedId}/accept`;
    return `/taskmaster/recommendations/${encodedId}`;
  }
  return `/settings/taskmaster/${resource}`;
}

function resolveResponseLimit(resource: TaskmasterResource): number {
  if (resource === "brain-analysis" || resource === "recommendations" || resource.startsWith("inbox-")) {
    return 8 * 1024 * 1024 + 128 * 1024;
  }
  if (resource === "knowledge") return 2 * 1024 * 1024;
  if (resource === "models" || RECORD_RESOURCES.has(resource)) return 256 * 1024;
  return 64 * 1024;
}

function buildRequestSignal(resource: TaskmasterResource, requestSignal?: AbortSignal): AbortSignal {
  const timeoutSignal = AbortSignal.timeout(resource === "models" ? 45_000 : 15_000);
  return requestSignal ? AbortSignal.any([requestSignal, timeoutSignal]) : timeoutSignal;
}

function extractTaskmasterErrorMessage(error: unknown, status: number): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && !Array.isArray(error)) {
    const message = (error as Record<string, unknown>).message;
    if (typeof message === "string") return message;
  }
  return `Taskmaster request failed (${status})`;
}

function parseTaskmasterResponseBody(
  responseText: string,
  response: Response,
  hasAdvice: boolean,
): Record<string, unknown> {
  let result: unknown;
  try {
    result = JSON.parse(responseText);
  } catch {
    if (hasAdvice && !response.ok) {
      throw new TaskmasterHttpError(`Taskmaster request failed (${response.status})`, response.status);
    }
    throw new Error("Invalid Taskmaster response");
  }
  if (!result || typeof result !== "object" || Array.isArray(result)) {
    throw new Error("Invalid Taskmaster response");
  }
  const value = result as Record<string, unknown>;
  if (!response.ok) {
    throw new TaskmasterHttpError(extractTaskmasterErrorMessage(value.error, response.status), response.status);
  }
  return value;
}

// Electron-owned entry: callers of a narrow new IPC never supply this header.
export async function taskmasterAdviceRequest(
  port: number,
  token: string,
  resource: AdviceResource,
  options: TaskmasterAdviceOptions = {},
): Promise<Record<string, unknown>> {
  const { payload, recommendationId, fetcher = fetch, requestSignal, assertCurrent = () => {} } = options;
  const advice = { protocol: 3 as const, recommendationId };
  const requestOptions: TaskmasterRequestOptions = { fetcher, assertCurrent, requestSignal, advice };
  // Old sidecars ignore unknown headers. Negotiate through a read before any
  // POST so an unsupported server cannot act and only then report failure.
  if (!isAdviceReadResource(resource)) {
    const support = await taskmasterRequest(port, token, "recommendations", undefined, requestOptions);
    if (support.protocolVersion !== 3) throw new Error("Advice protocol upgrade required");
  }
  const value = await taskmasterRequest(port, token, resource, payload, requestOptions);
  if (value.protocolVersion !== 3) throw new Error("Advice protocol upgrade required");
  return value;
}

/** Narrow privileged transport: renderer input never selects a URL or authority. */
export async function taskmasterRequest(
  port: number,
  token: string,
  resource: TaskmasterResource,
  payload?: unknown,
  options: TaskmasterRequestOptions = {},
): Promise<Record<string, unknown>> {
  const { fetcher = fetch, assertCurrent = () => {}, requestSignal, advice } = options;
  assertCurrent();
  validateTaskmasterRequest(port, token, resource, payload, advice);
  const body = payload === undefined ? undefined : JSON.stringify(payload);
  const limit = resource === "knowledge" ? 6 * 1024 * 1024 : 64 * 1024;
  if (body && Buffer.byteLength(body) > limit) throw new Error("Taskmaster request too large");
  const path = resolveTaskmasterPath(resource, advice?.recommendationId);
  const method = POST_ONLY_RESOURCES.has(resource) || body !== undefined ? "POST" : "GET";
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    "x-orkworks-open-plan-token": token,
    ...(advice ? { "X-OrkWorks-Advice-Protocol": "3" } : {}),
  };
  const response = await fetcher(`http://127.0.0.1:${port}${path}`, {
    method,
    headers,
    body,
    signal: buildRequestSignal(resource, requestSignal),
  });
  assertCurrent();
  const responseText = await boundedResponseText(response, resolveResponseLimit(resource), assertCurrent);
  assertCurrent();
  return parseTaskmasterResponseBody(responseText, response, Boolean(advice));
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
