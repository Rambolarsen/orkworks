export { ApiError } from './requestError.ts';
import { acceptAdviceRecommendation, dismissAdviceRecommendation } from './adviceApi.ts';
export { getAdviceRecommendations, getAdviceRecommendation, getAdviceRecommendationInbox } from './adviceApi.ts';
import type {
  HarnessConfig,
  HarnessConfigEntry,
  HarnessEditorMode,
  HarnessListResponse,
  TerminalColorLaunchOptions,
} from "./harnessTypes.ts";
import type { ProviderEffectiveState } from "./providerTypes.ts";
import {
  STARTUP_FAILURE_FALLBACK,
  startupFailureMessage,
  validateStartupFailure,
  type StartupFailure,
} from "./startupDiagnostics.ts";
import { backendFetch } from "./backendAccess.ts";
import { TERMINAL_COLOR_REPLY_VERSION } from "./terminalProtocol.ts";

export type { StartupFailure, StartupFailureCode } from "./startupDiagnostics.ts";

export type { HarnessConfigEntry, HarnessEditorMode, HarnessListResponse } from "./harnessTypes.ts";

export interface CodingToolQuotaWindow {
  bucket: string;
  remainingPercent: number;
  minutes: number | null;
  resetsAt: number | null;
  unlimited?: boolean;
}

export interface CodingToolUsageReading {
  observedAt: string;
  windows: CodingToolQuotaWindow[];
  stale?: boolean;
}

export interface CodingToolUsageResponse {
  codex: CodingToolUsageReading | null;
  antigravity?: CodingToolUsageReading | null;
  copilot?: CodingToolUsageReading | null;
  "claude-code"?: CodingToolUsageReading | null;
}

export async function refreshCodingToolUsage(baseUrl: string, signal?: AbortSignal): Promise<CodingToolUsageResponse> {
  const response = await backendFetch(`${baseUrl}/harnesses/usage/refresh`, { method: "POST", signal });
  if (!response.ok) throw new Error(`Usage refresh failed: ${response.status}`);
  return response.json();
}

export type MemoryState = "live" | "remembered" | "resumable" | "unsupported";
export type ResumeStrategy = "exact" | "latest_cwd" | "latest_repo" | "none";
export type SessionConnectivity = "online" | "offline";
export type TerminalOutcome = "ended" | "killed" | "error";
export type WorkPhase = "ideation" | "implementation" | "review" | "debugging" | "unknown";
export type LifecyclePhase = "creating" | "active" | "ending" | "ended";
export type SessionLifecycle = "creating" | "alive" | "stopping" | "dead";
export type SessionAttention = "unknown" | "working" | "idle" | "needs_you" | "blocked" | "failed" | "capped";
export type AttentionReason = "approval" | "question";
export type PeonSchedulerState = "idle" | "candidate" | "in_flight" | "completed" | "failed" | "blocked";

export interface UsageLimitEvidence {
  pattern: string;
  matchedRow: string;
  source: "line_snapshot" | "raw_scan_buffer";
  observedAt?: string;
}

export interface PeonDiagnostics {
  schedulerState: PeonSchedulerState;
  reason: string | null;
  lastAttemptAt: string | null;
  lastSuccessfulInferenceAt: string | null;
  providerId: string | null;
  providerModel: string | null;
  attemptCount: number | null;
  errorSummary: string | null;
  observationCount: number | null;
}

export interface ResumeMemory {
  state: "available" | "unavailable";
  preferredStrategy: ResumeStrategy;
  harnessSessionId?: string;
  latestFallback: boolean;
  lastSeenAt?: string;
}

export interface ResumeOption {
  strategy: ResumeStrategy;
  label: string;
  available: boolean;
  preferred: boolean;
  reason?: string;
}

export type SessionState = "active" | "closed" | "archived";
export type SessionAction = "close" | "archive" | "restore" | "delete" | "favorite" | "unfavorite";

export type ManagedWorktreeCleanupStatus = "active" | "removed" | "retained_dirty" | "removal_failed";

export interface ManagedWorktreeInfo {
  root: string;
  branch: string;
  baseRef: string;
  cleanupStatus: ManagedWorktreeCleanupStatus;
  cleanupNote?: string | null;
  hookNote?: string | null;
}

export type WorkspaceGitBranchKind = "local" | "remote" | "detached_head";

export interface WorkspaceGitBranchOption {
  name: string;
  fullRef?: string;
  kind: WorkspaceGitBranchKind;
}

export type WorkspaceGitBranchIneligibleReason = "non_git" | "bare" | "unborn";

export interface WorkspaceGitBranchesResponse {
  eligible: boolean;
  reason?: WorkspaceGitBranchIneligibleReason | null;
  defaultRef?: string | null;
  defaultFullRef?: string | null;
  refs: WorkspaceGitBranchOption[];
}

export interface ManagedWorktreeRemoveResult {
  managedWorktree?: ManagedWorktreeInfo | null;
}

export interface PreservedWorktreeNotice {
  preservedWorktreePath: string;
  reason: string;
}

export interface AutoArchiveWarning {
  warnedAt: string;
  scheduledAt: string;
}

export interface SessionInfo {
  nextPromptEnabled?: boolean;
  promptSuggestion?: import("./nextPrompt.ts").PromptSuggestion;
  enrichmentRevision?: string;
  enrichment?: { state: "pending" | "ready" | "stale" | "unavailable"; checkedAt: number | null };
  startupFailure?: StartupFailure;
  sessionState?: SessionState | null;
  sessionActionToken?: string | null;
  sessionStateError?: string;
  favorited?: boolean;
  archivedAt?: string | null;
  autoArchiveWarning?: AutoArchiveWarning | null;
  managedWorktree?: ManagedWorktreeInfo | null;
  id: string;
  label: string;
  harnessId?: string;
  modelProviderId?: string;
  modelId?: string;
  provider?: string;
  providerModel?: string;
  providerState?: ProviderEffectiveState;
  harness?: string;
  model?: string;
  workPhase?: WorkPhase;
  lifecyclePhase?: LifecyclePhase;
  lifecycle?: SessionLifecycle;
  attention?: SessionAttention;
  attentionReason?: AttentionReason;
  status: string;
  connectivity?: SessionConnectivity;
  terminalOutcome?: TerminalOutcome;
  cwd: string;
  created_at: string;
  lastActivityAt?: string;
  lastOutputAt?: string;
  finalObservedStatus?: string | null;
  observedStatus?: string;
  summary?: string;
  nextAction?: string;
  needsUserInput?: boolean;
  detectedQuestion?: string;
  suggestedOptions?: string[];
  blockerDescription?: string;
  failedCommand?: string;
  failedTest?: string;
  capacityHints?: string[];
  atUsageLimit?: boolean;
  capacityCheckPending?: boolean;
  usageLimitResetHint?: string;
  /** True when the displayed Capped state comes from a sibling session of
   *  the same harness, not from this session's own evidence. */
  usageLimitInherited?: boolean;
  /** RFC3339 time of this session's own most recent usage-limit detection,
   *  present only while its own atUsageLimit is true. */
  usageLimitLatchedAt?: string;
  /** Read-only provenance for this session's own usage-limit latch
   *  (issue #465): matched pattern, bounded ANSI-stripped row, scan source,
   *  and output timestamp. Absent for inherited peers. */
  usageLimitEvidence?: UsageLimitEvidence;
  peonLastInference?: string;
  peonDiagnostics?: PeonDiagnostics | null;
  metadataSource?: string;
  metadataConfidence?: number;
  attentionSource?: string;
  attentionConfidence?: number;
  attentionOrigin?: string;
  attentionUpdatedAt?: string;
  workMetadataUpdatedAt?: string;
  summarySource?: string;
  summaryConfidence?: number;
  summaryObservedAt?: string;
  handoverCheckpoint?: {
    text: string;
    kind: "automatic" | "structured";
    headChanged?: boolean;
    reportedBoundary?: "testsPassed" | "commit";
    changedPaths?: string[];
    failures?: string[];
    observedAt: string;
    branch?: string | null;
  };
  repoRoot?: string;
  worktreeBinding?: { root: string; commonDir: string };
  gitContextSource?: "agent" | "harness" | "process" | "launch";
  branch?: string;
  dirty?: boolean;
  changedFiles?: number;
  lineChanges?: { additions: number; deletions: number };
  isWorktree?: boolean;
  conflictWarning?: string;
  recommendation?: string;
  memoryState: MemoryState;
  resumeStrategy: ResumeStrategy;
  resume?: ResumeMemory;
  resumeOptions?: ResumeOption[];
  resumedFrom?: string;
  continuationLineage?: import("./harnessTypes").ContinuationLineage;
  hasOpenablePlan?: boolean;
  planDocuments?: BranchDocuments;
}

export type PlanDocumentKind = "design" | "implementation";
export interface BranchDocumentStep {
  kind: PlanDocumentKind;
  available: boolean;
  title?: string | null;
  fileName?: string | null;
  source?: string | null;
  pinned: boolean;
  selectionId?: string | null;
}
export interface BranchDocuments {
  recoveryId?: string | null;
  branch?: string | null;
  sharedSessions: number;
  steps: BranchDocumentStep[];
  notice?: string | null;
}

export class CreateSessionError extends Error {
  readonly reason?: "workspace-conflict";

  constructor(message: string, reason?: "workspace-conflict") {
    super(message);
    this.reason = reason;
  }
}

export async function createSession(
  baseUrl: string,
  opts?: import("./harnessTypes").CreateSessionOptions,
): Promise<SessionInfo> {
  if (opts?.transfer || opts?.worktreeMode === "new") return window.orkworks.createManagedWorktreeSession(baseUrl, opts);
  if (opts?.initialImages?.length) return window.orkworks.createSessionWithImages(baseUrl, opts);
  const resp = await backendFetch(`${baseUrl}/sessions`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(opts ?? {}),
  });
  if (!resp.ok) {
    if (resp.status === 409) {
      throw new CreateSessionError("Couldn't start a new session. Check that the intended workspace is open and try again.", "workspace-conflict");
    }
    if (resp.status === 413 && opts?.continuationLineage) {
      throw new CreateSessionError("Handover exceeds the 8 KiB limit. Trim the handover note and try again.");
    }
    if (resp.status === 400 && opts?.reasoningEffort) {
      throw new CreateSessionError("Couldn't start a new session. Try selecting tool default effort.");
    }
    throw new Error(`create session failed: ${resp.status}`);
  }
  return resp.json();
}

export async function getWorkspaceGitBranches(
  baseUrl: string,
): Promise<WorkspaceGitBranchesResponse> {
  const resp = await backendFetch(`${baseUrl}/workspace/git/branches`);
  if (!resp.ok) throw new Error(`list workspace git branches failed: ${resp.status}`);
  const body = await resp.json() as Partial<WorkspaceGitBranchesResponse>;
  return {
    eligible: body.eligible === true,
    reason: body.reason ?? null,
    defaultRef: typeof body.defaultRef === "string" ? body.defaultRef : null,
    defaultFullRef: typeof body.defaultFullRef === "string" ? body.defaultFullRef : null,
    refs: Array.isArray(body.refs)
      ? body.refs.filter(
        (entry): entry is WorkspaceGitBranchOption =>
          !!entry
          && typeof entry === "object"
          && typeof entry.name === "string"
          && (entry.fullRef === undefined || typeof entry.fullRef === "string")
          && (entry.kind === "local" || entry.kind === "remote" || entry.kind === "detached_head"),
      )
      : [],
  };
}

export async function removeManagedWorktree(
  workspaceIdentity: string,
  id: string,
  token: string,
): Promise<ManagedWorktreeRemoveResult> {
  const result = await window.orkworks.removeManagedWorktree(workspaceIdentity, id, token);
  if (result && typeof result === "object") {
    return result as ManagedWorktreeRemoveResult;
  }
  return {};
}

export async function listHarnesses(baseUrl: string): Promise<HarnessListResponse> {
  const resp = await backendFetch(`${baseUrl}/harnesses`);
  if (!resp.ok) throw new Error(`list harnesses failed: ${resp.status}`);
  const body = await resp.json() as {
    documentRevision?: unknown;
    harnesses?: Array<{
      definition?: HarnessConfig;
      origin?: HarnessConfigEntry["origin"];
      storedOverride?: unknown;
      compatibility?: HarnessConfigEntry["compatibility"];
    }>;
  };
  if (!Array.isArray(body?.harnesses)) throw new Error("list harnesses failed: malformed response");
  if (body.documentRevision !== null && typeof body.documentRevision !== "string" && body.documentRevision !== undefined) {
    throw new Error("list harnesses failed: malformed revision");
  }
  const documentRevision = typeof body.documentRevision === "string" ? body.documentRevision : null;
  const harnesses = body.harnesses.map((entry) => mapHarnessEntry(entry, documentRevision, "list harnesses"));
  return {
    documentRevision,
    harnesses,
  };
}

export function negotiateTerminalColorMode(baseUrl: string): Promise<TerminalColorLaunchOptions | undefined> | undefined {
  const getInitialAppearance = typeof window === "undefined" ? undefined : window.orkworks?.getInitialAppearance;
  if (!getInitialAppearance) return;
  return backendFetch(`${baseUrl}/harnesses`, { signal: AbortSignal.timeout(500) }).then(async (response): Promise<TerminalColorLaunchOptions | undefined> => {
    if (response.ok) {
      const capabilities: Pick<HarnessListResponse, "terminalColorHintVersion" | "terminalColorReplyVersion"> = await response.json();
      if (capabilities.terminalColorHintVersion === 1) {
        const mode = getInitialAppearance().resolvedTheme;
        if (mode === "light" || mode === "dark") return {
          terminalColorMode: mode,
          ...(capabilities.terminalColorReplyVersion === TERMINAL_COLOR_REPLY_VERSION
            ? { terminalColorReplyVersion: TERMINAL_COLOR_REPLY_VERSION }
            : {}),
        };
      }
    }
  }).catch(() => undefined);
}

export interface HarnessApiDiagnostic {
  code?: string;
  message?: string;
  path?: string;
  line?: number;
  column?: number;
}

export const HARNESS_ACTIVE_DELETE_FORBIDDEN_CODE = "active_harness_delete_forbidden";
export const HARNESS_REVISION_CONFLICT_CODE = "harness_config_revision_changed";

export class HarnessApiError extends Error {
  readonly status: number;
  readonly code: string | null;
  readonly diagnostics: HarnessApiDiagnostic[];
  readonly documentRevision: string | null;

  constructor(
    message: string,
    details: {
      status: number;
      code?: string | null;
      diagnostics?: HarnessApiDiagnostic[];
      documentRevision?: string | null;
    },
  ) {
    super(message);
    this.name = "HarnessApiError";
    this.status = details.status;
    this.code = details.code ?? null;
    this.diagnostics = details.diagnostics ?? [];
    this.documentRevision = details.documentRevision ?? null;
  }
}

export interface DuplicateHarnessResponse {
  documentRevision: string | null;
  definition: Record<string, unknown>;
  proposedId: string;
  proposedName: string;
}

export interface HarnessMutationResponse {
  documentRevision: string;
  harness: HarnessConfigEntry;
  integrationCleanup?: unknown;
}

export interface HarnessDeleteResponse {
  documentRevision: string;
  integrationCleanup?: unknown;
}

export interface SaveHarnessConfigurationRequest {
  mode: HarnessEditorMode;
  harnessId?: string;
  definition: unknown;
  expectedRevision: string | null;
  duplicateSourceId?: string;
}

export async function duplicateHarness(
  baseUrl: string,
  sourceId: string,
): Promise<DuplicateHarnessResponse> {
  const resp = await backendFetch(`${baseUrl}/harnesses/${encodeURIComponent(sourceId)}/duplicate`, { method: "POST" });
  if (!resp.ok) await throwHarnessApiError(resp, "duplicate harness failed");
  const body = await resp.json() as Partial<DuplicateHarnessResponse>;
  if (
    (typeof body.documentRevision !== "string" && body.documentRevision !== null && body.documentRevision !== undefined)
    || !body.definition || typeof body.definition !== "object"
    || typeof body.proposedId !== "string" || typeof body.proposedName !== "string"
  ) {
    throw new Error("duplicate harness failed: malformed response");
  }
  return {
    documentRevision: body.documentRevision === undefined ? null : body.documentRevision,
    definition: body.definition as Record<string, unknown>,
    proposedId: body.proposedId,
    proposedName: body.proposedName,
  };
}

export async function saveHarnessConfiguration(
  baseUrl: string,
  request: SaveHarnessConfigurationRequest,
): Promise<HarnessMutationResponse> {
  const editable = stripDerivedHarnessFields(request.definition);
  let url = `${baseUrl}/harnesses`;
  let method = "POST";
  let body: Record<string, unknown> = {
    definition: editable,
    expectedRevision: request.expectedRevision,
    ...(request.duplicateSourceId ? { duplicateSourceId: request.duplicateSourceId } : {}),
  };
  if (request.mode !== "create") {
    if (!request.harnessId) throw new Error("Harness ID is required for an update.");
    url = `${baseUrl}/harnesses/${encodeURIComponent(request.harnessId)}`;
    method = "PUT";
    body = request.mode === "custom"
      ? { kind: "CustomReplace", definition: editable, expectedRevision: request.expectedRevision }
      : { kind: "BuiltinPatch", patch: editable, expectedRevision: request.expectedRevision };
  }
  const resp = await backendFetch(url, {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) await throwHarnessApiError(resp, "save harness configuration failed");
  return parseHarnessMutationResponse(await resp.json());
}

export async function removeHarnessProfile(
  baseUrl: string,
  harnessId: string,
  expectedRevision: string | null,
): Promise<HarnessMutationResponse> {
  const resp = await backendFetch(`${baseUrl}/harnesses/${encodeURIComponent(harnessId)}/remove-profile`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ expectedRevision }),
  });
  if (!resp.ok) await throwHarnessApiError(resp, "remove harness profile failed");
  return parseHarnessMutationResponse(await resp.json());
}

export async function deleteHarness(
  baseUrl: string,
  harnessId: string,
  expectedRevision: string | null,
): Promise<HarnessDeleteResponse> {
  const resp = await backendFetch(`${baseUrl}/harnesses/${encodeURIComponent(harnessId)}`, {
    method: "DELETE",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ expectedRevision }),
  });
  if (!resp.ok) await throwHarnessApiError(resp, "delete harness failed");
  const body = await resp.json() as Partial<HarnessDeleteResponse>;
  if (typeof body.documentRevision !== "string") throw new Error("delete harness failed: malformed response");
  return body as HarnessDeleteResponse;
}

export function stripDerivedHarnessFields(value: unknown): unknown {
  if (!value || typeof value !== "object" || Array.isArray(value)) return value;
  const editable = { ...(value as Record<string, unknown>) };
  for (const field of ["integration", "sessionSignals", "compatibilityProfile", "compatibilityProfiles", "profile", "compatibility", "origin", "storedOverride", "documentRevision"]) {
    delete editable[field];
  }
  return editable;
}

async function throwHarnessApiError(resp: Response, fallback: string): Promise<never> {
  const body = await resp.json().catch(() => null) as {
    error?: unknown;
    diagnostics?: unknown;
    documentRevision?: unknown;
  } | null;
  const diagnostics = Array.isArray(body?.diagnostics)
    ? body.diagnostics.filter((diagnostic): diagnostic is HarnessApiDiagnostic => !!diagnostic && typeof diagnostic === "object")
    : [];
  const firstCode = typeof diagnostics[0]?.code === "string" ? diagnostics[0].code : null;
  const message = typeof body?.error === "string" ? body.error : fallback;
  throw new HarnessApiError(message, {
    status: resp.status,
    code: firstCode ?? (resp.status === 409 ? HARNESS_REVISION_CONFLICT_CODE : null),
    diagnostics,
    documentRevision: typeof body?.documentRevision === "string" ? body.documentRevision : null,
  });
}

function parseHarnessMutationResponse(value: unknown): HarnessMutationResponse {
  if (!value || typeof value !== "object") throw new Error("harness mutation failed: malformed response");
  const body = value as Partial<HarnessMutationResponse>;
  if (typeof body.documentRevision !== "string" || !body.harness || typeof body.harness !== "object") {
    throw new Error("harness mutation failed: malformed response");
  }
  return {
    ...body,
    documentRevision: body.documentRevision,
    harness: mapHarnessEntry(body.harness, body.documentRevision, "harness mutation"),
  } as HarnessMutationResponse;
}

function mapHarnessEntry(
  value: unknown,
  documentRevision: string | null,
  context: string,
): HarnessConfigEntry {
  if (!value || typeof value !== "object") throw new Error(`${context} failed: malformed response`);
  const entry = value as {
    definition?: HarnessConfig;
    origin?: HarnessConfigEntry["origin"];
    storedOverride?: unknown;
    compatibility?: HarnessConfigEntry["compatibility"];
  };
  if (!entry.definition || !entry.origin || !entry.compatibility) {
    throw new Error(`${context} failed: malformed response`);
  }
  return {
    ...entry.definition,
    origin: entry.origin,
    profile: entry.compatibility.profile,
    compatibility: entry.compatibility,
    documentRevision,
    ...(entry.storedOverride === undefined ? {} : { storedOverride: entry.storedOverride }),
    sessionSignals: entry.compatibility.sessionSignals ?? entry.definition.sessionSignals,
    integration: entry.compatibility.integration ?? entry.definition.integration,
  };
}

/** The session lists this app can read: JSON workspaces speak 1, SQLite ones 2. */
const sessionReadHeaders = { "x-orkworks-session-read-protocol": "1,2" };

/**
 * Every session of a JSON workspace. A SQLite one lists its running sessions, and
 * the past session named by `selected` if it is still saved.
 */
export async function listSessions(
  baseUrl: string,
  selected?: string,
): Promise<SessionInfo[]> {
  const query = selected === undefined ? "" : `?selected=${encodeURIComponent(selected)}`;
  const resp = await backendFetch(`${baseUrl}/sessions${query}`, { headers: sessionReadHeaders });
  if (!resp.ok) throw new Error(`list sessions failed: ${resp.status}`);
  return resp.json();
}

const deletionUnconfirmed = "Session deletion could not be confirmed. Check the session and remaining local data before taking further action.";

export async function sessionAction(
  baseUrl: string,
  id: string,
  action: SessionAction,
  token: string,
): Promise<PreservedWorktreeNotice | void> {
  let resp: Response;
  try {
    resp = await backendFetch(`${baseUrl}/sessions/${encodeURIComponent(id)}/state`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action, token }),
    });
  } catch (error) {
    // The sidecar may have committed a removal before the connection failed.
    if (action === "delete") throw new Error(deletionUnconfirmed);
    throw error;
  }
  if (!resp.ok) {
    const fallback = action === "delete"
      ? deletionUnconfirmed
      : `Session action failed (${resp.status}); refresh and try again.`;
    const text = (await resp.text().catch(() => "")).trim();
    let message = text || fallback;
    try {
      const body = JSON.parse(text);
      message = typeof body?.error === "string" ? body.error : fallback;
    } catch { /* The sidecar's application errors use plain text. */ }
    throw new Error(message);
  }
  if (action === "delete" && resp.status !== 204) {
    const text = (await resp.text().catch(() => "")).trim();
    if (!text) return;
    let body: Partial<PreservedWorktreeNotice> | null = null;
    try {
      body = JSON.parse(text) as Partial<PreservedWorktreeNotice>;
    } catch {
      return;
    }
    if (body && typeof body.preservedWorktreePath === "string" && typeof body.reason === "string") {
      return {
        preservedWorktreePath: body.preservedWorktreePath,
        reason: body.reason,
      };
    }
  }
}

export interface WorkspaceInfo {
  path: string;
  workspaceIdentity: string;
  repo_root: string | null;
  branch: string | null;
  dirty: boolean | null;
  lastActiveSessionId?: string | null;
  activeHarnessIds: string[];
  activeHarnessRevision: number;
  /** 2 when the workspace keeps its sessions in SQLite and serves them as pages. */
  sessionReadProtocol: 1 | 2;
}

export async function setWorkspace(
  baseUrl: string,
  path: string,
): Promise<WorkspaceInfo> {
  const resp = await backendFetch(`${baseUrl}/workspace`, {
    method: "POST",
    headers: { "Content-Type": "application/json", ...sessionReadHeaders },
    body: JSON.stringify({ path }),
  });
  if (!resp.ok) throw new Error(`set workspace failed: ${resp.status}`);
  return resp.json();
}

export async function setActiveWorkspaceSession(
  baseUrl: string,
  sessionId: string,
): Promise<void> {
  const resp = await backendFetch(`${baseUrl}/workspace/active-session`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ sessionId }),
  });
  if (!resp.ok) throw new Error(`set active session failed: ${resp.status}`);
}

export async function resumeSession(
  baseUrl: string,
  id: string,
  strategy?: ResumeStrategy,
  terminalColor?: TerminalColorLaunchOptions,
): Promise<SessionInfo> {
  const resp = await backendFetch(`${baseUrl}/sessions/${id}/resume`, {
    method: "POST",
    ...(strategy || terminalColor
      ? { headers: { "Content-Type": "application/json" }, body: JSON.stringify({ strategy, ...terminalColor }) }
      : {}),
  });
  if (!resp.ok) {
    const body = await readResponseTextBounded(resp, 1024);
    let parsed: unknown;
    try { parsed = JSON.parse(body); } catch { parsed = undefined; }
    const startupError = parsed && typeof parsed === "object" &&
      (parsed as Record<string, unknown>).error === "session_startup_failed";
    const truncatedJsonObject = parsed === undefined && /^\s*[\[{]/.test(body);
    if (startupError || truncatedJsonObject) {
      const failure = validateStartupFailure(
        parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>).startupFailure : undefined,
      );
      const message = startupFailureMessage(failure) ?? STARTUP_FAILURE_FALLBACK;
      throw new ResumeSessionError(message, failure);
    }
    throw new Error(body.trim().slice(0, 512) || `Couldn't resume session (${resp.status}).`);
  }
  return resp.json();
}

export class ResumeSessionError extends Error {
  readonly startupFailure?: StartupFailure;

  constructor(message: string, startupFailure?: StartupFailure) {
    super(message);
    this.name = "ResumeSessionError";
    this.startupFailure = startupFailure;
  }
}

async function readResponseTextBounded(response: Response, limit: number): Promise<string> {
  if (!response.body) return "";
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let text = "";
  let bytes = 0;
  try {
    while (bytes < limit) {
      const { done, value } = await reader.read();
      if (done) break;
      const chunk = value.subarray(0, limit - bytes);
      bytes += chunk.byteLength;
      text += decoder.decode(chunk, { stream: bytes < limit });
      if (chunk.byteLength < value.byteLength) break;
    }
    text += decoder.decode();
  } finally {
    await reader.cancel().catch(() => {});
  }
  return text;
}

export async function applyDebugAttention(
  id: string,
  attention: SessionAttention,
  message?: string,
): Promise<void> {
  await window.orkworks.applyDebugAttention(id, attention, message);
}

export type TerminalOutputRecord = string | { text: string; delimiter: string };

export async function getTerminalOutput(
  baseUrl: string,
  id: string,
  options?: { signal?: AbortSignal },
): Promise<{ lines: TerminalOutputRecord[]; cols?: number; rows?: number }> {
  const resp = await backendFetch(
    `${baseUrl}/sessions/${id}/terminal-output`,
    options?.signal ? { signal: options.signal } : undefined,
  );
  if (!resp.ok) throw new Error(`get terminal output failed: ${resp.status}`);
  const data = await resp.json();
  return { lines: data.lines ?? [], cols: data.cols, rows: data.rows };
}

export interface SummaryLogEntry {
  timestamp: string;
  summary: string;
  source: string;
  confidence: number | null;
  recommendationId?: string;
}

export async function getSummaryLog(
  baseUrl: string,
  id: string,
  options?: { signal?: AbortSignal },
): Promise<SummaryLogEntry[]> {
  const resp = await backendFetch(
    `${baseUrl}/sessions/${id}/summary-log`,
    options?.signal ? { signal: options.signal } : undefined,
  );
  if (!resp.ok) throw new Error(`get summary log failed: ${resp.status}`);
  const data = await resp.json();
  return data.entries ?? [];
}

export interface WorkflowObservationEntry {
  id: string;
  sequence: number;
  observedAt: string;
  kind: string;
  description: string;
  evidence: string;
  problemArea?: string;
  reportedImpact: string;
  source: string;
  confidence: number;
}

export async function getSessionWorkflowObservations(
  baseUrl: string,
  id: string,
  options?: { signal?: AbortSignal },
): Promise<WorkflowObservationEntry[]> {
  const resp = await backendFetch(
    `${baseUrl}/sessions/${id}/workflow-observations`,
    options?.signal ? { signal: options.signal } : undefined,
  );
  if (!resp.ok) throw new Error(`get workflow observations failed: ${resp.status}`);
  const data = await resp.json();
  return data.observations ?? [];
}

export interface ProviderRuntimeEntry {
  id: string;
  inferenceOnly?: boolean;
  label: string;
  origin: "builtin" | "override" | "custom" | "standalone";
  harnessId?: string;
  enabled: boolean;
  fallbackOrder: number;
  effectiveState: ProviderEffectiveState;
  runtime: {
    lastErrorSummary: string | null;
    resetHint: string | null;
  };
}

export interface ProviderRuntimeResponse {
  appliedRevision: number | null;
  providers: ProviderRuntimeEntry[];
}

export async function getProviders(baseUrl: string): Promise<ProviderRuntimeResponse> {
  const resp = await backendFetch(`${baseUrl}/providers`);
  if (!resp.ok) throw new Error(`get providers failed: ${resp.status}`);
  return resp.json();
}

export type Impact = "low" | "medium" | "high";
export type RecommendationConfidence = "low" | "medium" | "high";
export type RecommendationStatus =
  | "proposed" | "accepted" | "executing" | "completed"
  | "dismissed" | "rolled_up" | "superseded" | "expired" | "failed";
export type TargetSurface = "instructions" | "skill" | "test" | "tooling" | "documentation";
export type ObservationKind =
  | "repetition" | "obstacle" | "missing_context" | "assumption"
  | "correction" | "workaround" | "verification_gap";
export type PacketAttribution = "unambiguous" | "inconclusive";
export type PacketReadiness =
  | "verification_needed" | "review_ready" | "findings_need_fix" | "ready_for_user_review";
export type CompletionVerificationResult = "passed" | "failed" | "not_run";
export type CompletionReviewOutcome = "no_findings" | "findings";
export type CompletionActionRole = "review" | "verification" | "fix" | "user_review";
export type CompletionEvidenceIssueKind = "missing" | "conflict";

export interface CompletionEvidenceProvenance {
  sourceSessionId: string;
  workspaceId: string;
  workspaceSnapshotId: string;
  observedAt: string;
}

export interface CompletionChangeSubject {
  workspaceId: string;
  scope: string;
  snapshotId: string;
  attribution: PacketAttribution;
  changedPaths: string[];
}

export interface CompletionVerification {
  command: string;
  result: CompletionVerificationResult;
  applicableRevision: string;
  observedAt: string;
}

export interface CompletionReview {
  reviewerSessionId: string;
  reviewerIdentity: string;
  independent: boolean;
  outcome: CompletionReviewOutcome;
  applicableRevision: string;
  observedAt: string;
}

export interface CompletionEvidenceIssue {
  kind: CompletionEvidenceIssueKind;
  detail: string;
}

export interface CompletionAction {
  prompt: string;
  model: string | null;
  scope: string;
  role: CompletionActionRole;
}

export interface CompletionApproval {
  approvedAt: string;
  approver: string;
  revision: number;
  evidenceFingerprint: string;
  actionFingerprint: string;
  idempotencyKey: string;
}

export interface CompletionPacketLineage {
  packetId: string;
  revision: number;
  evidenceFingerprint: string;
  supersededAt: string;
}

export interface CompletionPacket {
  schemaVersion: number;
  evidenceVersion: number;
  packetId: string;
  sourceSessionId: string;
  observedAt: string;
  provenance: CompletionEvidenceProvenance;
  subject: CompletionChangeSubject;
  verification: CompletionVerification | null;
  review: CompletionReview | null;
  missingEvidence: CompletionEvidenceIssue[];
  conflictingEvidence: CompletionEvidenceIssue[];
  action: CompletionAction;
  readiness: PacketReadiness;
  revision: number;
  evidenceFingerprint: string;
  approval: CompletionApproval | null;
  supersedesPacketId: string | null;
  lineage: CompletionPacketLineage[];
  completionIdempotencyKey: string | null;
}

export interface WorkflowObservationEvidence {
  observationId: string;
  sequence: number;
  sessionId: string;
  kind: ObservationKind;
  description: string;
  evidence: string;
  problemArea?: string | null;
  reportedImpact: Impact;
  source: "agent" | "peon";
  confidence: number;
  observedAt: string;
}

export interface DismissalWatermark {
  dismissedAt: string;
  dismissedThroughSequence: number;
  observationIds: string[];
  qualifyingCount: number;
  highestImpact: Impact;
  affectedSessionIds: string[];
  /** Audit lineage only; never set by the ordinary user dismiss route. */
  reason?: string | null;
}

export interface RecommendationAuditEntry {
  id: string;
  title: string;
  criteria: Array<"under_eligible" | "noise" | "duplicate" | "stale">;
}

export interface RecommendationAudit {
  entries: RecommendationAuditEntry[];
  scanned: number;
  healthy: number;
  staleAfterDays: number;
}

export interface WorkflowImprovement {
  proposedImprovement: string;
  targetSurface: TargetSurface;
  observationIds: string[];
  recurrenceCount: number;
  affectedSessionIds: string[];
  impact: Impact;
  expectedBenefit: string;
  supersedesRecommendationId: string | null;
  dismissalWatermark: DismissalWatermark | null;
}

export interface RepositoryEvidence {
  path: string;
  sha256: string;
  excerpt: string;
  observedAt: string;
}

export interface KnowledgeEvidence {
  pageId: string;
  title: string;
  status: string;
  bundleVersion: string;
  sha256: string;
  excerpt: string;
}

export interface ReadinessReference {
  snapshotId: string;
  rubricDigest: string;
  conceptIds: string[];
}
export interface AssessmentProvenance {
  id: string;
  inputFingerprint: string;
  contextLevel: string;
  excludedPaths: string[];
  accessRedacted?: boolean;
  readinessReference?: ReadinessReference;
  improvementReference?: { version: 1 | 2 | 3; intent: "implementation" | "investigation" };
}
export interface BrainAnalysisRecommendationMeta {
  snapshotId: string;
  gitHead?: string | null;
  conceptIds?: string[];
  evidencePaths?: string[];
  verificationHint?: string | null;
}

export interface WorkflowRecommendation {
  protocolVersion?: 3;
  verificationStatus?: "unverified";
  assessment?: AssessmentProvenance;
  brainAnalysis?: BrainAnalysisRecommendationMeta | null;
  repositoryEvidence?: RepositoryEvidence[];
  knowledgeEvidence?: KnowledgeEvidence[];
  id: string;
  workspaceId: string;
  chainId: string;
  chainDepth: number;
  type: "improve_workflow" | "cleanup";
  status: RecommendationStatus;
  priority: Impact;
  title: string;
  summary: string;
  reason: string[];
  evidence: WorkflowObservationEvidence[];
  sourceSessionIds: string[];
  targetSessionId: string | null;
  suggestedHarnessId: string | null;
  suggestedModel: string | null;
  suggestedWorkingDirectory: string | null;
  suggestedPrompt: string | null;
  confidence: RecommendationConfidence;
  requiresApproval: boolean;
  dedupeKey: string;
  createdAt: string;
  updatedAt: string;
  expiresAt: string | null;
  workflowImprovement: WorkflowImprovement;
  completionPacket?: CompletionPacket | null;
  audit?: RecommendationAudit | null;
  rollupMemberIds: string[];
  rollupMemberDedupeKeys: string[];
  rollupGeneration: number | null;
  rolledUpBy: string | null;
  proposedChange?: ProposedChange | null;
}

export interface ChangeTarget {
  path: string;
  action: "edit" | "create";
  instruction: string;
  sensitive: boolean;
}

export interface ProposedChange {
  summary: string;
  targets: ChangeTarget[];
  verification: string;
}

export interface ObservationDiagnostic {
  code: string;
  message: string;
  sessionId: string | null;
}

export interface RecommendationListResponse {
  recommendations: WorkflowRecommendation[];
  diagnostics: ObservationDiagnostic[];
}

export type RecommendationInboxView = "to-review" | "in-progress" | "needs-attention" | "history";
export interface RecommendationInboxTotals {
  toReview: number;
  inProgress: number;
  needsAttention: number;
  history: number;
}
export interface RecommendationInboxResponse extends RecommendationListResponse {
  workspaceId: string;
  view: RecommendationInboxView;
  totals: RecommendationInboxTotals;
  historyWindow: { limit: 50; hasOlder: boolean } | null;
}

export async function dismissTaskmasterRecommendation(
  id: string,
  reason: string | undefined,
  expectedWorkspacePath: string,
): Promise<void> {
  return dismissAdviceRecommendation(expectedWorkspacePath, id, reason);
}

export interface AcceptRecommendationOptions {
  sessionId?: string;
  prompt?: string;
  packetRevision?: number;
  evidenceFingerprint?: string;
  idempotencyKey?: string;
}

export type RecommendationActionResult = Pick<WorkflowRecommendation, "id" | "status" | "targetSessionId">;

export async function acceptTaskmasterRecommendation(
  id: string,
  opts: AcceptRecommendationOptions,
  expectedWorkspacePath: string,
): Promise<RecommendationActionResult> {
  return await acceptAdviceRecommendation(expectedWorkspacePath, id, opts) as unknown as WorkflowRecommendation;
}

export interface CleanupAcceptResult {
  recommendation: WorkflowRecommendation;
  skipped: Array<{ id: string; status: string }>;
}

export async function acceptCleanupRecommendation(
  id: string,
  expectedWorkspacePath: string,
): Promise<CleanupAcceptResult> {
  return await acceptAdviceRecommendation(expectedWorkspacePath, id, {}) as unknown as CleanupAcceptResult;
}
