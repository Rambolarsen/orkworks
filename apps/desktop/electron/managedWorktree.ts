import { sidecarSend, errorFromBody, type SidecarFetchImpl } from "./sidecarClient.ts";
import { normalizeContinuationLineage, normalizeImageCreation, normalizeTerminalColor, type ContinuationLineage } from "./sessionImages.ts";

export interface ManagedWorktreeCreation {
  terminalColorMode?: "light" | "dark";
  terminalColorReplyVersion?: 1;
  harnessId?: string;
  model?: string;
  reasoningEffort?: string;
  initialPrompt?: string;
  expectedWorkspacePath: string;
  worktreeMode: "new" | "transfer";
  transfer?: { root: string; branch: string; workspace: string; closedToken: string; backgroundJobsStopped: true };
  baseRef?: string;
  initialImages?: Array<{ name: string; mimeType: string; dataBase64: string }>;
  continuationLineage?: ContinuationLineage;
}

export function normalizeManagedWorktreeCreation(value: unknown): ManagedWorktreeCreation {
  if (!value || typeof value !== "object") {
    throw new Error("Invalid managed worktree session request.");
  }
  const input = value as Record<string, unknown>;
  if (input.transfer !== undefined) {
    const data = input.transfer as Record<string, unknown> | null;
    const lineage = normalizeContinuationLineage(input);
    const { root, branch, workspace, closedToken, backgroundJobsStopped } = data ?? {};
    if (typeof root !== "string" || !root || typeof branch !== "string" || !branch
      || typeof workspace !== "string" || !workspace || workspace !== input.expectedWorkspacePath
      || typeof closedToken !== "string" || !closedToken || backgroundJobsStopped !== true
      || !lineage.continuationLineage || input.harnessId !== "claude-code" || input.worktreeMode
      || input.initialImages || input.baseRef || typeof input.initialPrompt !== "string" || !input.initialPrompt.trim()) {
      throw new Error("Invalid worktree transfer.");
    }
    return {
      ...normalizeTerminalColor(input), ...lineage, worktreeMode: "transfer",
      expectedWorkspacePath: workspace, initialPrompt: input.initialPrompt,
      transfer: { root, branch, workspace, closedToken, backgroundJobsStopped },
    };
  }
  if (input.worktreeMode !== "new") {
    throw new Error("Managed worktree session creation requires worktreeMode='new'.");
  }
  const rawWorkspacePath = typeof input.expectedWorkspacePath === "string" && input.expectedWorkspacePath
    ? input.expectedWorkspacePath
    : typeof input.imageWorkspacePath === "string" && input.imageWorkspacePath
      ? input.imageWorkspacePath
      : "";
  if (!rawWorkspacePath || Buffer.byteLength(rawWorkspacePath) > 32768) {
    throw new Error("Open a workspace before starting a session in a new worktree.");
  }
  if (input.harnessId !== undefined && (typeof input.harnessId !== "string" || !input.harnessId || input.harnessId.length > 256)) {
    throw new Error("Invalid coding tool.");
  }
  if (input.model !== undefined && (typeof input.model !== "string" || input.model.length > 1024)) {
    throw new Error("Invalid model.");
  }
  if (input.reasoningEffort !== undefined && (typeof input.reasoningEffort !== "string" || input.reasoningEffort.length > 64)) {
    throw new Error("Invalid reasoning effort.");
  }
  if (input.initialPrompt !== undefined && (typeof input.initialPrompt !== "string" || Buffer.byteLength(input.initialPrompt) > 65536)) {
    throw new Error("Session prompts allow at most 64 KiB.");
  }
  if (input.baseRef !== undefined && (typeof input.baseRef !== "string" || !input.baseRef.trim() || input.baseRef.length > 1024)) {
    throw new Error("Invalid base branch reference.");
  }

  let initialImages: ManagedWorktreeCreation["initialImages"];
  if (Array.isArray(input.initialImages) && input.initialImages.length > 0) {
    const normalizedImages = normalizeImageCreation({
      ...input,
      imageWorkspacePath: rawWorkspacePath,
    });
    initialImages = normalizedImages.initialImages;
  }

  return {
    ...normalizeTerminalColor(input),
    ...normalizeContinuationLineage(input),
    ...(input.harnessId !== undefined ? { harnessId: input.harnessId } : {}),
    ...(input.model !== undefined ? { model: input.model } : {}),
    ...(input.reasoningEffort !== undefined ? { reasoningEffort: input.reasoningEffort } : {}),
    ...(input.initialPrompt !== undefined ? { initialPrompt: input.initialPrompt } : {}),
    expectedWorkspacePath: rawWorkspacePath,
    worktreeMode: "new",
    ...(input.baseRef !== undefined ? { baseRef: input.baseRef.trim() } : {}),
    ...(initialImages ? { initialImages } : {}),
  };
}

export async function submitManagedWorktreeSession(
  port: number,
  token: string,
  request: ManagedWorktreeCreation,
  signal?: AbortSignal,
  fetchImpl?: SidecarFetchImpl,
): Promise<unknown> {
  if (request.initialImages?.length) {
    if (!request.harnessId) {
      throw new Error("Select a coding tool before attaching images.");
    }
    const capabilityResponse = await sidecarSend(port, "session-image-context", {
      signal,
      timeoutMs: 15000,
      fetchImpl,
    });
    if (!capabilityResponse.ok) {
      throw new Error("This sidecar does not support image context. Restart or update OrkWorks.");
    }
    const capability = await capabilityResponse.json() as { version?: unknown; supportedHarnesses?: unknown };
    if (
      capability.version !== 1
      || !Array.isArray(capability.supportedHarnesses)
      || !capability.supportedHarnesses.includes(request.harnessId)
    ) {
      throw new Error("Image context is not verified for this coding tool/version/platform.");
    }
    signal?.throwIfAborted();
  }

  const { transfer, continuationLineage, initialPrompt, terminalColorMode, terminalColorReplyVersion } = request;
  const created = await sidecarSend(port, transfer ? "sessions/worktree-transfer" : "sessions", {
    method: "POST",
    jsonBody: transfer ? { transfer, continuationLineage, initialPrompt, terminalColorMode, terminalColorReplyVersion } : request,
    token,
    signal,
    fetchImpl,
  });
  if (!created.ok) {
    const fallback = `Could not start the session in a new worktree (${created.status}).`;
    const text = await created.text().catch(() => "");
    let message = text.trim() || fallback;
    try {
      message = errorFromBody(JSON.parse(text), fallback);
    } catch {
      /* Sidecar BadRequest/Conflict uses plain text. */
    }
    throw new Error(message);
  }
  return created.json();
}

export interface RemoveManagedWorktreeRequest {
  expectedWorkspacePath: string;
  sessionId: string;
  actionToken: string;
}

export function normalizeRemoveManagedWorktree(
  expectedWorkspace: unknown,
  sessionId: unknown,
  actionToken: unknown,
): RemoveManagedWorktreeRequest {
  if (typeof expectedWorkspace !== "string" || !expectedWorkspace || Buffer.byteLength(expectedWorkspace) > 32768) {
    throw new Error("Workspace identity is required to remove a managed worktree.");
  }
  if (typeof sessionId !== "string" || !sessionId || sessionId.length > 256) {
    throw new Error("Invalid session ID.");
  }
  if (typeof actionToken !== "string" || !actionToken || actionToken.length > 1024) {
    throw new Error("Invalid session action token.");
  }
  return {
    expectedWorkspacePath: expectedWorkspace,
    sessionId,
    actionToken,
  };
}

export async function submitRemoveManagedWorktree(
  port: number,
  token: string,
  request: RemoveManagedWorktreeRequest,
  signal?: AbortSignal,
  fetchImpl?: SidecarFetchImpl,
): Promise<unknown> {
  const response = await sidecarSend(
    port,
    `sessions/${encodeURIComponent(request.sessionId)}/managed-worktree/remove`,
    {
      method: "POST",
      jsonBody: { token: request.actionToken },
      token,
      signal,
      fetchImpl,
    },
  );
  if (!response.ok) {
    const fallback = `Could not remove the managed worktree (${response.status}).`;
    const text = await response.text().catch(() => "");
    let message = text.trim() || fallback;
    try {
      message = errorFromBody(JSON.parse(text), fallback);
    } catch {
      /* Sidecar application errors use plain text. */
    }
    throw new Error(message);
  }
  return response.json();
}
